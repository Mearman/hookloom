//! What a failing handler or an unusable registry may write into a harness transcript.

#![cfg(feature = "native")]

use hookloom_core::Harness;
use hookloom_core::dispatch::combine::{Outcome, combine};
use hookloom_core::dispatch::result::{BLOCKING_CODE, HookResult};
use hookloom_core::dispatch::run::dispatch_with;
use hookloom_core::paths::EnvMap;
use hookloom_core::registry::schema::OnFailure;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Upper bound on a reported diagnostic, leaving room for the harness envelope around the kept text.
const REPORT_LIMIT: usize = 5_000;

fn noisy() -> String {
    format!("FIRST LINE\n{}\nLAST LINE\n", "é€".repeat(20_000))
}

fn failed(code: i32, stderr: &str) -> HookResult {
    HookResult {
        code,
        stdout: String::new(),
        stderr: stderr.to_owned(),
        failed: false,
        timed_out: false,
    }
}

fn report(harness: Harness, event: &str, result: HookResult, policy: Option<OnFailure>) -> String {
    let response = combine(
        harness,
        event,
        &[Outcome {
            result,
            on_failure: policy,
            background: false,
            restricted: false,
        }],
    );
    format!("{}{}", response.stdout, response.stderr)
}

fn assert_bounded(text: &str, what: &str) {
    assert!(text.len() < REPORT_LIMIT, "{what}: {} bytes", text.len());
    assert!(text.contains("FIRST LINE"), "{what}: head lost");
    assert!(text.contains("LAST LINE"), "{what}: tail lost");
    assert!(text.contains("omitted"), "{what}: omission unmarked");
}

#[test]
fn a_failing_handler_reports_a_bounded_head_and_tail() {
    let cases = [
        (Harness::Claude, "PreToolUse", None),
        (Harness::Claude, "PreToolUse", Some(OnFailure::Continue)),
        (Harness::Claude, "PreToolUse", Some(OnFailure::Block)),
        (Harness::Codex, "PermissionRequest", Some(OnFailure::Block)),
        (Harness::Antigravity, "PreToolUse", Some(OnFailure::Block)),
        (Harness::Antigravity, "PostToolUse", None),
    ];
    for (harness, event, policy) in cases {
        let text = report(harness, event, failed(1, &noisy()), policy);
        assert_bounded(&text, &format!("{harness} {event} {policy:?}"));
    }
}

#[test]
fn short_failures_and_deliberate_blocks_are_reported_whole() {
    let short = report(Harness::Claude, "PreToolUse", failed(1, "broken\n"), None);
    assert_eq!(short, "broken\n");
    let reason = noisy();
    let block = report(
        Harness::Claude,
        "PreToolUse",
        failed(BLOCKING_CODE, &reason),
        None,
    );
    assert_eq!(block, reason);
}

struct Registry {
    directory: PathBuf,
    env: EnvMap,
}

impl Registry {
    fn new(label: &str, content: &str) -> Result<Self, std::io::Error> {
        let directory = std::env::temp_dir().join(format!(
            "hookloom-diagnostics-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory)?;
        let file = directory.join("registry.json");
        fs::write(&file, content)?;
        let mut env = EnvMap::new();
        for (key, path) in [
            ("HOME", directory.clone()),
            ("HOOKLOOM_CACHE_DIR", directory.join("cache")),
            ("HOOKLOOM_REGISTRY", file),
        ] {
            env.insert(key.to_owned(), path.to_string_lossy().into_owned());
        }
        Ok(Self { directory, env })
    }

    /// Returns the error text reported for one event, or `None` when the event answers silently.
    fn event(&self, payload: Value) -> Option<String> {
        dispatch_with(Harness::Claude, &payload.to_string(), &self.env, None, None)
            .map(|response| assert_eq!((response.code, response.stdout), (0, String::new())))
            .err()
            .map(|error| error.to_string())
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn payload(session: &str) -> Value {
    json!({ "hook_event_name": "PreToolUse", "session_id": session, "tool_name": "Bash" })
}

#[test]
fn a_registry_error_is_reported_once_per_session() -> TestResult {
    let registry = Registry::new("once", "{")?;
    assert!(registry.event(payload("one")).is_some(), "first event");
    assert!(registry.event(payload("one")).is_none(), "second event");
    let mut subagent = payload("one");
    subagent["agent_id"] = json!("child");
    assert!(registry.event(subagent).is_none(), "subagent event");
    assert!(registry.event(payload("two")).is_some(), "other session");

    fs::write(registry.directory.join("registry.json"), "[")?;
    assert!(registry.event(payload("one")).is_some(), "changed error");
    assert!(
        registry.event(payload("one")).is_none(),
        "changed, repeated"
    );

    fs::remove_file(registry.directory.join("registry.json"))?;
    assert!(registry.event(payload("one")).is_some(), "missing file");
    assert!(
        registry.event(payload("one")).is_none(),
        "missing, repeated"
    );
    Ok(())
}

#[test]
fn a_registry_error_without_a_session_is_always_reported() -> TestResult {
    let registry = Registry::new("sessionless", "{")?;
    let sessionless = json!({ "hook_event_name": "PreToolUse" });
    assert!(registry.event(sessionless.clone()).is_some());
    assert!(registry.event(sessionless).is_some());
    Ok(())
}
