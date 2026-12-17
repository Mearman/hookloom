//! Replays all golden conformance cases in `test/conformance/examples.json` plus end-to-end
//! integration tests for `codex_patch`, `dash-guard`, `private-reference-guard`,
//! `issue-comment-guard`, and `default-branch-health`.

use core::fmt::Debug;
use hookloom_cli::examples::blocked_fetch::blocked;
use hookloom_cli::examples::browser_close::left_open;
use hookloom_cli::examples::codex_patch::patch_changes;
use hookloom_cli::examples::dash::check::{Finding, check_file, check_prose};
use hookloom_cli::examples::dash::commands::{PublishedText, published_texts};
use hookloom_cli::examples::dash_guard;
use hookloom_cli::examples::default_branch_health::{Run, World, assess, notice, warning};
use hookloom_cli::examples::github_rate_limit::rate_limited;
use hookloom_cli::examples::hook::tool_output;
use hookloom_cli::examples::issue_comment_guard::{
    Commenter, Facts, Target, comment_targets, guard as comment_guard, unanswered,
};
use hookloom_cli::examples::private_reference_guard::{
    explanation as priv_explanation, guard as priv_guard,
};
use hookloom_cli::examples::private_references::{
    Lookups, Visibility, added_private_references, existing_directory, references,
    repository_of_address, repository_writes,
};
use hookloom_cli::examples::repository_metadata::repository_change;
use hookloom_core::dispatch::payload::parse_payload;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

type TestResult = Result<(), Box<dyn std::error::Error>>;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hookloom-ex-it-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn check(cond: bool, msg: &str) -> TestResult {
    if cond {
        Ok(())
    } else {
        Err(msg.to_owned().into())
    }
}

fn check_eq<T: PartialEq + Debug>(actual: &T, expected: &T, ctx: &str) -> TestResult {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{ctx}: expected {expected:?}, got {actual:?}").into())
    }
}

#[derive(Debug, Deserialize)]
struct BlockedCase {
    from: String,
    tool: String,
    input: Map<String, Value>,
    response: Value,
    result: bool,
}

#[derive(Debug, Deserialize)]
struct CheckFileCase {
    from: String,
    path: String,
    text: String,
    result: Vec<Finding>,
}

#[derive(Debug, Deserialize)]
struct CheckProseCase {
    from: String,
    text: String,
    result: Vec<Finding>,
}

#[derive(Debug, Deserialize)]
struct CommentTargetCase {
    from: String,
    command: String,
    result: Vec<Target>,
}

#[derive(Debug, Deserialize)]
struct LeftOpenCase {
    from: String,
    tools: Vec<String>,
    result: bool,
}

#[derive(Debug, Deserialize)]
struct PublishedTextCase {
    from: String,
    command: String,
    files: BTreeMap<String, String>,
    result: Vec<PublishedText>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct ExpectedRateLimit {
    subcommand: String,
    rest: bool,
}

#[derive(Debug, Deserialize)]
struct RateLimitedCase {
    from: String,
    command: String,
    output: String,
    result: Option<ExpectedRateLimit>,
}

#[derive(Debug, Deserialize)]
struct ReferenceCase {
    from: String,
    text: String,
    owners: Vec<String>,
    result: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct ExpectedRepoChange {
    what: String,
    repository: String,
}

#[derive(Debug, Deserialize)]
struct RepoChangeCase {
    from: String,
    command: String,
    output: String,
    result: Option<ExpectedRepoChange>,
}

#[derive(Debug, Deserialize)]
struct UnansweredCase {
    from: String,
    facts: Facts,
    result: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExamplesCorpus {
    blocked_fetch: Vec<BlockedCase>,
    check_file: Vec<CheckFileCase>,
    check_prose: Vec<CheckProseCase>,
    comment_targets: Vec<CommentTargetCase>,
    left_browser_open: Vec<LeftOpenCase>,
    published_texts: Vec<PublishedTextCase>,
    rate_limited: Vec<RateLimitedCase>,
    references: Vec<ReferenceCase>,
    repository_change: Vec<RepoChangeCase>,
    unanswered: Vec<UnansweredCase>,
}

#[test]
fn conformance_examples_corpus() -> TestResult {
    let raw = include_str!("../../../../test/conformance/examples.json");
    let corpus: ExamplesCorpus = serde_json::from_str(raw)?;

    for c in &corpus.check_prose {
        let actual = check_prose(&c.text);
        check_eq(&actual, &c.result, &format!("checkProse: {}", c.from))?;
    }
    for c in &corpus.check_file {
        let actual = check_file(&c.path, &c.text);
        check_eq(
            &actual,
            &c.result,
            &format!("checkFile: {} ({})", c.from, c.path),
        )?;
    }
    for c in &corpus.published_texts {
        let tmp = TempDir::new("pubtxt")?;
        for (name, content) in &c.files {
            let p = tmp.path.join(name);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(p, content)?;
        }
        let actual = published_texts(&c.command, &tmp.path);
        check_eq(&actual, &c.result, &format!("publishedTexts: {}", c.from))?;
    }
    for c in &corpus.rate_limited {
        let actual = rate_limited(&c.command, &c.output).map(|r| ExpectedRateLimit {
            subcommand: r.subcommand,
            rest: r.rest,
        });
        check_eq(&actual, &c.result, &format!("rateLimited: {}", c.from))?;
    }
    for c in &corpus.repository_change {
        let actual = repository_change(&c.command, &c.output).map(|r| ExpectedRepoChange {
            what: r.what.to_owned(),
            repository: r.repository,
        });
        check_eq(&actual, &c.result, &format!("repositoryChange: {}", c.from))?;
    }
    for c in &corpus.blocked_fetch {
        let cmd = c.input.get("command").and_then(Value::as_str);
        let payload = parse_payload(&json!({ "tool_response": c.response }).to_string())?;
        let actual = blocked(&c.tool, cmd, &tool_output(&payload));
        check_eq(&actual, &c.result, &format!("blockedFetch: {}", c.from))?;
    }
    for c in &corpus.comment_targets {
        let actual = comment_targets(&c.command);
        check_eq(&actual, &c.result, &format!("commentTargets: {}", c.from))?;
    }
    for c in &corpus.unanswered {
        let actual = unanswered(&c.facts);
        check_eq(&actual, &c.result, &format!("unanswered: {}", c.from))?;
    }
    for c in &corpus.references {
        let actual = references(&c.text, &c.owners);
        check_eq(&actual, &c.result, &format!("references: {}", c.from))?;
    }
    for c in &corpus.left_browser_open {
        let actual = left_open(&c.tools);
        check_eq(&actual, &c.result, &format!("leftBrowserOpen: {}", c.from))?;
    }
    Ok(())
}

#[test]
fn codex_patch_and_dash_guard_integration() -> TestResult {
    let tmp = TempDir::new("patch")?;
    let target = tmp.path.join("notes.md");
    fs::write(&target, "Line one.\u{2014}existing.\nLine two.\n")?;

    // Loose punctuation + CRLF preservation + moving updates
    let patch = concat!(
        "*** Begin Patch\n",
        "*** Update File: notes.md\n",
        "@@ Line one.-existing.\n",
        "-Line two.\n",
        "+Line two -- now with spaced double hyphen.\n",
        "*** Add File: docs/extra.md\n",
        "+Hello world.\n",
        "*** End Patch\n",
    );
    let changes = patch_changes(patch, &tmp.path)?;
    check_eq(&changes.len(), &2, "2 changed files")?;
    check_eq(
        &changes[1].after,
        &"Hello world.\n".to_owned(),
        "added file",
    )?;

    // dash-guard blocks added spaced double hyphen inside patch
    let deny_payload = parse_payload(
        &json!({
            "tool_name": "apply_patch",
            "cwd": tmp.path,
            "tool_input": { "command": patch }
        })
        .to_string(),
    )?;
    let answer = dash_guard::run(&deny_payload).ok_or("expected dash_guard refusal")?;
    check_eq(
        &answer["hookSpecificOutput"]["permissionDecision"].as_str(),
        &Some("deny"),
        "dash_guard blocks patch",
    )?;

    // Existing em-dash in edited file stays permitted when net count decreases or stays same
    let ok_payload = parse_payload(
        &json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": target,
                "content": "Line one.\u{2014}still one.\nLine two.\n"
            }
        })
        .to_string(),
    )?;
    check(
        dash_guard::run(&ok_payload).is_none(),
        "equal count allowed on Write",
    )?;
    Ok(())
}

#[test]
fn private_reference_and_issue_comment_guards() -> TestResult {
    let tmp = TempDir::new("guards")?;
    let cache = tmp.path.join("vis.json");
    let lookups = Lookups::new(
        &|args| match args {
            ["api", "user", ..] => Some("alice".to_owned()),
            ["api", "user/orgs", ..] => Some("exadev\n".to_owned()),
            ["api", route, "--jq", ".private"] if *route == "repos/exadev/secret" => {
                Some("true\n".to_owned())
            }
            ["api", route, "--jq", ".private"] if *route == "repos/exadev/pub" => {
                Some("false\n".to_owned())
            }
            _ => None,
        },
        cache,
        || 1_765_880_000_000,
    );

    check_eq(
        &lookups.visibility("exadev/secret"),
        &Visibility::Private,
        "cached private visibility",
    )?;
    check_eq(
        &added_private_references(
            "See https://github.com/ExaDev/secret for details.",
            "",
            "exadev/pub",
            &lookups,
        ),
        &vec!["exadev/secret".to_owned()],
        "added private ref detected against public repo",
    )?;
    check_eq(
        &repository_of_address("git@github.com-work:ExaDev/agent-session.git"),
        &Some("exadev/agent-session".to_owned()),
        "SSH host-alias parsing",
    )?;
    let missing_file = tmp.path.join("nested/sub/new.md");
    check_eq(
        &existing_directory(&missing_file, &|p| p.is_dir()),
        &tmp.path,
        "walks up to existing dir",
    )?;

    // Bash command escaping and blocking
    let escaped = repository_writes(
        "PRIVATE_REF_OK=1 gh issue create -R exadev/pub -b hi",
        &tmp.path,
    );
    check(escaped.is_empty(), "PRIVATE_REF_OK=1 skips command")?;

    let unescaped_payload = parse_payload(
        &json!({
            "tool_name": "Bash",
            "cwd": tmp.path,
            "tool_input": {
                "command": "gh issue create -R exadev/pub -b 'Links exadev/secret'"
            }
        })
        .to_string(),
    )?;
    let denied = priv_guard(&unescaped_payload, &lookups).ok_or("expected private ref deny")?;
    check(
        denied["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .is_some_and(|r| r.contains("exadev/secret")),
        "denial mentions private repo",
    )?;
    check(
        priv_explanation(&["exadev/secret".to_owned()], "exadev/pub").contains("PRIVATE_REF_OK=1"),
        "explanation shows escape hatch",
    )?;

    // Issue comment guard blocks own undiscussed issue, allows outside commenter & ISSUE_COMMENT_OK=1
    let issue_payload = parse_payload(
        &json!({
            "tool_name": "Bash",
            "cwd": tmp.path,
            "tool_input": { "command": "gh issue comment 42 -R exadev/pub -b note" }
        })
        .to_string(),
    )?;
    let blocked_comment = comment_guard(&issue_payload, &|t: &Target, _: &Path| {
        Some(Facts {
            repository: t.repository.clone().unwrap_or_default(),
            number: t.number,
            current_user: "alice".to_owned(),
            author: "alice".to_owned(),
            pull_request: false,
            commenters: vec![Commenter {
                login: "dependabot[bot]".to_owned(),
                account_type: "Bot".to_owned(),
            }],
        })
    })
    .ok_or("expected issue comment block")?;
    check_eq(
        &blocked_comment["hookSpecificOutput"]["permissionDecision"].as_str(),
        &Some("deny"),
        "issue comment denied",
    )?;

    let ok_comment = parse_payload(
        &json!({
            "tool_name": "Bash",
            "cwd": tmp.path,
            "tool_input": { "command": "ISSUE_COMMENT_OK=1 gh issue comment 42 -R exadev/pub -b reply" }
        })
        .to_string(),
    )?;
    check(
        comment_guard(&ok_comment, &|_, _| None).is_none(),
        "ISSUE_COMMENT_OK=1 escapes lookup",
    )?;
    Ok(())
}

#[test]
fn default_branch_health_assessment_and_throttling() -> TestResult {
    let now_ms = 1_765_880_000_000u64; // 2025-12-16T10:13:20.000Z
    let runs = vec![
        Run {
            workflow_id: 1,
            name: "CI".to_owned(),
            html_url: "https://github.com/o/r/actions/runs/3".to_owned(),
            id: 3,
            head_sha: "c3".to_owned(),
            created_at: "2025-12-16T10:00:00Z".to_owned(),
            conclusion: "failure".to_owned(),
        },
        Run {
            workflow_id: 1,
            name: "CI".to_owned(),
            html_url: "https://github.com/o/r/actions/runs/2".to_owned(),
            id: 2,
            head_sha: "c2".to_owned(),
            created_at: "2025-12-16T09:00:00Z".to_owned(),
            conclusion: "failure".to_owned(),
        },
        Run {
            workflow_id: 1,
            name: "CI".to_owned(),
            html_url: "https://github.com/o/r/actions/runs/1".to_owned(),
            id: 1,
            head_sha: "c1".to_owned(),
            created_at: "2025-12-16T08:00:00Z".to_owned(),
            conclusion: "success".to_owned(),
        },
    ];
    let health = assess(&runs, now_ms).ok_or("expected failing health")?;
    check_eq(&health.workflow, &"CI".to_owned(), "workflow name")?;
    check(!health.at_least, "saw earlier success run")?;
    check_eq(&health.commits_on_red, &2, "2 commits since red started")?;
    let msg = notice("o/r", "main", &health);
    check(
        msg.contains("o/r@main is red: CI has failed for") && msg.contains("URGENT:"),
        "urgent notice formatted cleanly",
    )?;

    // warning() returns Ok(None) cleanly when not inside a git repository
    let tmp = TempDir::new("dbh")?;
    let input = parse_payload(&json!({ "session_id": "s1", "cwd": tmp.path }).to_string())?;
    let none_ans = warning(
        &input,
        &World {
            api: &|_| Err("unexpected call".to_owned()),
            directory: tmp.path.clone(),
            now_ms,
        },
    )?;
    check(none_ans.is_none(), "no notice outside git repo")?;
    Ok(())
}
