//! Pure-Rust CLI, migration engine, hook dispatcher, sync worker, and built-in example suite for `hookloom`.

#![forbid(unsafe_code)]

pub mod commands;
pub mod examples;
pub mod migrate;

use agent_session::Engine;
use commands::{
    ImportOptions, Io, SetupOptions, import_hooks, manage_examples, rollback_import, setup, status,
    validate,
};
use hookloom_core::dispatch::bounded::head_and_tail;
use hookloom_core::dispatch::payload::parse_payload;
use hookloom_core::dispatch::sync::{SyncWorkerPayload, run_sync_worker};
use hookloom_core::error::HookloomError;
use hookloom_core::events::Harness;
use hookloom_core::paths::current_env;
use std::path::PathBuf;

/// Crate/binary semantic version compiled from `Cargo.toml`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage_text() -> String {
    format!(
        "hookloom {VERSION}: one hook registry for Claude Code, Codex and Antigravity

Examples:
  hookloom setup                    install into every harness found
  hookloom import                   report what would move, changing nothing
  hookloom status --harness codex   check one harness

Usage:
  hookloom setup [--harness claude|codex|antigravity]... [--source <marketplace>]
      Install the plugin, create the registry and record where hookloom is.
  hookloom status [--harness claude|codex|antigravity]...
      Report installation, Codex approval and the registry, and run a test hook.
  hookloom validate [<registry file>]
      Check that every harness can run a registry.
  hookloom import [--harness claude|codex|antigravity]... [--apply --acknowledge-restart [--acknowledge-codex-review]]
      Move your own hooks into the registry. Without --apply, only report.
  hookloom rollback [<migration>]
      Undo a migration, by default the latest.
  hookloom examples [list | add <name>... | remove <name>...]
      Add or remove the example hooks that ship with hookloom. None runs until added.
  hookloom dispatch <claude|codex|antigravity>
      Dispatch one stdin hook event payload through the registry.

The registry is read from HOOKLOOM_REGISTRY, or hookloom/registry.json in your configuration directory."
    )
}

fn parse_harness(name: &str) -> Result<Harness, HookloomError> {
    Harness::parse(name)
        .ok_or_else(|| HookloomError::InvalidPayload(format!("unknown harness {name}")))
}

#[derive(Default)]
struct ParsedArgs {
    harnesses: Vec<Harness>,
    source: Option<String>,
    apply: bool,
    acknowledge_restart: bool,
    acknowledge_codex_review: bool,
    help: bool,
    version: bool,
    positionals: Vec<String>,
}

fn take_value(
    flag: &str,
    inline: Option<&str>,
    args: &[String],
    idx: &mut usize,
) -> Result<String, HookloomError> {
    if let Some(val) = inline {
        return Ok(val.to_owned());
    }
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| HookloomError::InvalidPayload(format!("missing value for {flag}")))
}

fn parse_args(args: &[String]) -> Result<ParsedArgs, HookloomError> {
    let mut parsed = ParsedArgs::default();
    let mut idx = 0usize;
    let mut end_of_flags = false;
    while idx < args.len() {
        let arg = &args[idx];
        if end_of_flags || !arg.starts_with('-') || arg == "-" {
            parsed.positionals.push(arg.clone());
            idx += 1;
            continue;
        }
        if arg == "--" {
            end_of_flags = true;
            idx += 1;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            parsed.help = true;
            idx += 1;
            continue;
        }
        if arg == "--version" {
            parsed.version = true;
            idx += 1;
            continue;
        }
        if arg == "--apply" {
            parsed.apply = true;
            idx += 1;
            continue;
        }
        if arg == "--acknowledge-restart" {
            parsed.acknowledge_restart = true;
            idx += 1;
            continue;
        }
        if arg == "--acknowledge-codex-review" {
            parsed.acknowledge_codex_review = true;
            idx += 1;
            continue;
        }
        if arg == "--harness" {
            let val = take_value("--harness", None, args, &mut idx)?;
            parsed.harnesses.push(parse_harness(&val)?);
            idx += 1;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--harness=") {
            parsed.harnesses.push(parse_harness(val)?);
            idx += 1;
            continue;
        }
        if arg == "--source" {
            let val = take_value("--source", None, args, &mut idx)?;
            parsed.source = Some(val);
            idx += 1;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--source=") {
            parsed.source = Some(val.to_owned());
            idx += 1;
            continue;
        }
        return Err(HookloomError::InvalidPayload(format!(
            "unknown option {arg}"
        )));
    }
    Ok(parsed)
}

/// Runs the CLI entrypoint against explicit `args`, injectable `io`, and raw stdin payload string,
/// returning a process exit status and captured stderr (if any).
pub fn run_cli(
    args: &[String],
    io: &mut Io,
    stdin_text: &str,
) -> Result<(i32, String, String), HookloomError> {
    let parsed = parse_args(args)?;
    if parsed.version {
        io.say(VERSION);
        return Ok((0, String::new(), String::new()));
    }
    let Some(command) = parsed.positionals.first().map(String::as_str) else {
        io.say(usage_text());
        return Ok((i32::from(!parsed.help), String::new(), String::new()));
    };
    if parsed.help {
        io.say(usage_text());
        return Ok((0, String::new(), String::new()));
    }

    let arg1 = parsed.positionals.get(1).map(String::as_str);
    match command {
        "setup" => {
            let code = setup(
                io,
                &SetupOptions {
                    harnesses: parsed.harnesses,
                    source: parsed.source,
                    package_root: None,
                },
            )?;
            Ok((code, String::new(), String::new()))
        }
        "status" => {
            let code = status(io, &parsed.harnesses)?;
            Ok((code, String::new(), String::new()))
        }
        "validate" => {
            let path = arg1.map(PathBuf::from);
            let code = validate(io, path.as_deref());
            Ok((code, String::new(), String::new()))
        }
        "import" => {
            let code = import_hooks(
                io,
                &ImportOptions {
                    harnesses: parsed.harnesses,
                    apply: parsed.apply,
                    acknowledge_restart: parsed.acknowledge_restart,
                    acknowledge_codex_review: parsed.acknowledge_codex_review,
                },
            )?;
            Ok((code, String::new(), String::new()))
        }
        "rollback" => {
            let code = rollback_import(io, arg1)?;
            Ok((code, String::new(), String::new()))
        }
        "examples" => {
            let names: Vec<String> = parsed.positionals.iter().skip(2).cloned().collect();
            let code = manage_examples(io, arg1, &names)?;
            Ok((code, String::new(), String::new()))
        }
        "dispatch" => {
            let harness_name = arg1.ok_or_else(|| {
                HookloomError::InvalidPayload(
                    "expected one of claude, codex, antigravity as the argument".to_owned(),
                )
            })?;
            let harness = parse_harness(harness_name)?;
            // Reported here rather than by `main`, which prints other commands' errors whole.
            match hookloom_core::dispatch(harness, stdin_text, &io.env) {
                Ok(resp) => Ok((resp.code, resp.stdout, resp.stderr)),
                Err(error) => Ok((
                    1,
                    String::new(),
                    head_and_tail(&format!("hookloom: {error}\n")),
                )),
            }
        }
        "_sync-worker" => {
            let payload: SyncWorkerPayload = serde_json::from_str(stdin_text).map_err(|err| {
                HookloomError::InvalidPayload(format!("invalid _sync-worker payload: {err}"))
            })?;
            let engine = Engine::builder().state_root(&payload.state_root).build();
            let _report = run_sync_worker(&payload, &engine)?;
            Ok((0, String::new(), String::new()))
        }
        "_example" => {
            let name = arg1.ok_or_else(|| {
                HookloomError::InvalidPayload("expected example name after _example".to_owned())
            })?;
            let harness_name = parsed
                .positionals
                .get(2)
                .map(String::as_str)
                .ok_or_else(|| {
                    HookloomError::InvalidPayload(
                        "expected one of claude, codex, antigravity after example name".to_owned(),
                    )
                })?;
            let harness = parse_harness(harness_name)?;
            let payload = parse_payload(stdin_text)?;
            let env = if io.env.is_empty() {
                current_env()
            } else {
                io.env.clone()
            };
            match examples::dispatch_example(name, harness, &payload, &env)? {
                Some(val) => {
                    let encoded = serde_json::to_string(&val).map_err(|err| {
                        HookloomError::InvalidPayload(format!("failed serializing answer: {err}"))
                    })?;
                    Ok((0, format!("{encoded}\n"), String::new()))
                }
                None => Ok((0, String::new(), String::new())),
            }
        }
        other => Err(HookloomError::InvalidPayload(format!(
            "unknown command {other}; hookloom --help lists the commands"
        ))),
    }
}
