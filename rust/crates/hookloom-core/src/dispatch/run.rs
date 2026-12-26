//! Top-level lifecycle hook event dispatcher orchestrating selection, caching, execution, repeat suppression, and combination.

use crate::dispatch::cache::{CacheContext, cached};
use crate::dispatch::combine::{Outcome, Response, combine};
use crate::dispatch::execute::{Execution, execute};
use crate::dispatch::payload::{Payload, event_name, parse_payload, string_field};
use crate::dispatch::permission_rule::Directories;
use crate::dispatch::placeholders::with_placeholders;
use crate::dispatch::repeat::{
    RepeatContext, drop_stalled_stop, note_prompt, registry_error_already_reported, suppress_repeat,
};
use crate::dispatch::result::HookResult;
use crate::dispatch::select::{Occurrence, Selection, select_handlers};
use crate::error::HookloomError;
use crate::events::{Harness, event_contract};
use crate::paths::{EnvMap, cache_directory, claude_directory, home_dir, registry_path};
use crate::registry::load::load_registry;
use crate::registry::schema::{Handler, Registry};
use agent_session::Engine;
use std::path::Path;
use std::thread;

struct RunOneCtx<'a> {
    harness: Harness,
    event: &'a str,
    registry: &'a Registry,
    cache_dir: &'a Path,
    raw: &'a str,
    base_payload: &'a Payload,
    env: &'a EnvMap,
    package_root: Option<&'a Path>,
}

fn run_one(ctx: &RunOneCtx<'_>, selection: &Selection) -> Outcome {
    let input_owned;
    let input = if &selection.input == ctx.base_payload {
        ctx.raw
    } else {
        input_owned = serde_json::to_string(&selection.input).unwrap_or_else(|_| "{}".to_owned());
        &input_owned
    };
    let timeout_seconds = selection
        .handler
        .common()
        .timeout
        .or_else(|| event_contract(ctx.harness, ctx.event).map(|c| c.default_timeout_seconds))
        .unwrap_or(0.0);

    let mut merged_env = ctx.registry.env.clone();
    if let Some(genv) = selection.group.env() {
        for (k, v) in genv {
            merged_env.insert(k.clone(), v.clone());
        }
    }
    if let Some(ref henv) = selection.handler.common().env {
        for (k, v) in henv {
            merged_env.insert(k.clone(), v.clone());
        }
    }

    let handler_with_vars = with_placeholders(&selection.handler, ctx.env, ctx.package_root);
    let cache_ctx = CacheContext {
        directory: ctx.cache_dir,
        harness: ctx.harness,
        event: ctx.event,
        payload: &selection.input,
        env: ctx.env,
    };
    let result: HookResult = cached(&selection.handler, &cache_ctx, || {
        execute(
            &handler_with_vars,
            &Execution {
                harness: ctx.harness,
                input,
                env: &merged_env,
                base_env: ctx.env,
                timeout_seconds,
            },
        )
    });

    let repeat_dir = ctx.cache_dir.join("repeat");
    let repeat_ctx = RepeatContext {
        directory: &repeat_dir,
        state_root: ctx.cache_dir,
        harness: ctx.harness,
        event: ctx.event,
        payload: &selection.input,
    };
    let suppressed = suppress_repeat(&selection.handler, &repeat_ctx, result);
    let (background, on_failure) = match &selection.handler {
        Handler::Command(cmd) => (
            cmd.async_mode == Some(true) || cmd.async_rewake == Some(true),
            cmd.common.on_failure,
        ),
        Handler::Http(http) => (false, http.common.on_failure),
    };
    Outcome {
        result: suppressed,
        on_failure,
        background,
        restricted: selection.restricted,
    }
}

/// Dispatches one hook event with explicit `Engine` and optional `package_root` override.
/// Matches `src/dispatch/run.ts`: when `HOOKLOOM_REGISTRY` is unset and no default registry file
/// exists, every event answers silently (`code: 0, stdout: "", stderr: ""`); when `HOOKLOOM_REGISTRY`
/// is explicitly set, a missing file fails cleanly with an I/O error. A registry that cannot be loaded
/// fails once per session for each distinct error; later events of that session answer silently.
pub fn dispatch_with(
    harness: Harness,
    raw: &str,
    env: &EnvMap,
    engine: Option<&Engine>,
    package_root: Option<&Path>,
) -> Result<Response, HookloomError> {
    let payload = parse_payload(raw)?;
    let event = event_name(harness, &payload)
        .ok_or_else(|| {
            let key = if harness == Harness::Antigravity {
                "hookEventName"
            } else {
                "hook_event_name"
            };
            HookloomError::InvalidPayload(format!("hook input has no {key}"))
        })?
        .to_owned();

    let reg_path = registry_path(env);
    if !env.contains_key("HOOKLOOM_REGISTRY") && !reg_path.exists() {
        return Ok(Response {
            code: 0,
            stdout: String::new(),
            stderr: String::new(),
        });
    }

    let cache_dir = cache_directory(env);
    let registry = match load_registry(&reg_path, &cache_dir) {
        Ok(registry) => registry,
        Err(error) => {
            let memory_dir = cache_dir.join("repeat");
            let repeated = registry_error_already_reported(
                &memory_dir,
                &cache_dir,
                harness,
                &payload,
                &error.to_string(),
            );
            return if repeated {
                Ok(Response {
                    code: 0,
                    stdout: String::new(),
                    stderr: String::new(),
                })
            } else {
                Err(error)
            };
        }
    };

    let cwd = string_field(&payload, "cwd")
        .map(str::to_owned)
        .unwrap_or_else(|| {
            std::env::current_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| ".".to_owned())
        });
    let directories = Directories {
        cwd,
        home: home_dir(env).to_string_lossy().into_owned(),
        settings: claude_directory(env).to_string_lossy().into_owned(),
    };
    let occurrence = Occurrence {
        harness,
        event: &event,
        payload: &payload,
        directories: &directories,
    };
    let selected = select_handlers(&registry, &occurrence)?;

    let run_ctx = RunOneCtx {
        harness,
        event: event.as_str(),
        registry: &registry,
        cache_dir: cache_dir.as_path(),
        raw,
        base_payload: &payload,
        env,
        package_root,
    };
    let outcomes: Vec<Outcome> = thread::scope(|scope| {
        let handles: Vec<_> = selected
            .iter()
            .map(|sel| {
                let ctx_ref = &run_ctx;
                scope.spawn(move || run_one(ctx_ref, sel))
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join().unwrap_or_else(|_| Outcome {
                    result: HookResult {
                        code: 1,
                        stdout: String::new(),
                        stderr: "handler worker thread panicked\n".to_owned(),
                        failed: true,
                        timed_out: false,
                    },
                    on_failure: None,
                    background: false,
                    restricted: false,
                })
            })
            .collect()
    });

    let memory_dir = cache_dir.join("repeat");
    note_prompt(&memory_dir, &cache_dir, harness, &event, &payload);
    let response = combine(harness, &event, &outcomes);

    Ok(if harness == Harness::Antigravity {
        response
    } else {
        drop_stalled_stop(
            &memory_dir,
            &cache_dir,
            harness,
            &event,
            &payload,
            response,
            engine,
        )
    })
}

/// Top-level synchronous hook dispatch entry point matching `src/dispatch/run.ts::dispatch`.
pub fn dispatch(harness: Harness, raw: &str, env: &EnvMap) -> Result<Response, HookloomError> {
    let engine = Engine::new();
    dispatch_with(harness, raw, env, Some(&engine), None)
}
