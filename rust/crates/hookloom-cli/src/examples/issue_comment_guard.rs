//! Refuses posting a new comment on an undiscussed GitHub issue authored by the signed-in user.

use crate::commands::programs::{find_program, run_program};
use crate::examples::hook::{Answer, deny, shell_command};
use hookloom_core::dispatch::payload::{Payload, string_field};
use hookloom_core::dispatch::shell::split_command;
use hookloom_core::paths::current_env;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const ESCAPE: &str = "ISSUE_COMMENT_OK";
const LOOKUP_TIMEOUT_MS: u64 = 20_000;
const COMMENT_VALUE_FLAGS: &[&str] = &["-R", "--repo", "-b", "--body", "-F", "--body-file"];
const API_VALUE_FLAGS: &[&str] = &[
    "-X",
    "--method",
    "-H",
    "--header",
    "-f",
    "--raw-field",
    "-F",
    "--field",
    "--input",
    "-q",
    "--jq",
    "-t",
    "--template",
    "--hostname",
    "--cache",
    "-p",
    "--preview",
];
const API_BODY_FLAGS: &[&str] = &["-f", "--raw-field", "-F", "--field", "--input"];

static ISSUE_URL_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"github\.com/([^/\s]+/[^/\s]+)/(?:issues|pull)/(\d+)").ok());
static COMMENTS_ENDPOINT_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^/?repos/([^/]+)/([^/]+)/issues/(\d+)/comments/?$").ok());

/// GitHub issue or pull request number plus optional `owner/name` repository qualifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Optional `owner/name` repository slug (`None` implies working directory remote).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    /// Numeric issue identifier.
    pub number: u64,
}

/// Metadata retrieved for one issue comment target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Facts {
    /// Target `owner/name` repository slug.
    pub repository: String,
    /// Issue number.
    pub number: u64,
    /// Authenticated GitHub login (`gh api user`).
    pub current_user: String,
    /// Issue author login.
    pub author: String,
    /// `true` when the target is a pull request rather than a plain issue.
    pub pull_request: bool,
    /// Prior commenters on the issue.
    pub commenters: Vec<Commenter>,
}

/// One existing commenter on an issue thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commenter {
    /// GitHub account login.
    pub login: String,
    /// GitHub account type (`"User"`, `"Bot"`, etc.).
    #[serde(rename = "type")]
    pub account_type: String,
}

fn comment_target(words: &[String]) -> Option<Target> {
    if words.iter().any(|w| w == "--edit-last") {
        return None;
    }
    let mut repository: Option<String> = None;
    let mut named: Option<&str> = None;
    let mut index = 0usize;
    while index < words.len() {
        let word = words[index].as_str();
        if COMMENT_VALUE_FLAGS.contains(&word) {
            if word == "-R" || word == "--repo" {
                repository = words.get(index + 1).cloned();
            }
            index += 2;
            continue;
        }
        if let Some(val) = word.strip_prefix("--repo=") {
            repository = Some(val.to_owned());
        } else if !word.starts_with('-') && named.is_none() {
            named = Some(word);
        }
        index += 1;
    }
    let named = named?;
    if !named.is_empty() && named.chars().all(|c| c.is_ascii_digit()) {
        let number = named.parse::<u64>().ok()?;
        return Some(Target { repository, number });
    }
    let caps = ISSUE_URL_RE.as_ref()?.captures(named)?;
    let repo = caps.get(1)?.as_str().to_owned();
    let number = caps.get(2)?.as_str().parse::<u64>().ok()?;
    Some(Target {
        repository: Some(repo),
        number,
    })
}

fn api_target(words: &[String]) -> Option<Target> {
    let mut endpoint: Option<&str> = None;
    let mut method: Option<String> = None;
    let mut index = 0usize;
    while index < words.len() {
        let word = words[index].as_str();
        if word == "-X" || word == "--method" {
            method = words.get(index + 1).cloned();
        } else if let Some(val) = word.strip_prefix("--method=") {
            method = Some(val.to_owned());
        }
        if API_VALUE_FLAGS.contains(&word) {
            index += 2;
            continue;
        }
        if !word.starts_with('-') && endpoint.is_none() {
            endpoint = Some(word);
        }
        index += 1;
    }
    let effective_method = method.map(|m| m.to_ascii_uppercase()).unwrap_or_else(|| {
        if words.iter().any(|w| API_BODY_FLAGS.contains(&w.as_str())) {
            "POST".to_owned()
        } else {
            "GET".to_owned()
        }
    });
    if effective_method != "POST" {
        return None;
    }
    let caps = COMMENTS_ENDPOINT_RE
        .as_ref()?
        .captures(endpoint.unwrap_or(""))?;
    let owner = caps.get(1)?.as_str();
    let name = caps.get(2)?.as_str();
    let number = caps.get(3)?.as_str().parse::<u64>().ok()?;
    let repository = if owner.contains('{') || name.contains('{') {
        None
    } else {
        Some(format!("{owner}/{name}"))
    };
    Some(Target { repository, number })
}

/// Extracts GitHub issues targeted by `gh issue comment` or POST `/issues/<n>/comments` in `command`.
#[must_use]
pub fn comment_targets(command: &str) -> Vec<Target> {
    let Some(split) = split_command(command) else {
        return Vec::new();
    };
    let prefix = format!("{ESCAPE}=");
    let mut targets = Vec::new();
    for (position, words) in split.words.iter().enumerate() {
        let opted_out = split.prefixes.get(position).is_some_and(|prefs| {
            prefs.iter().any(|word| {
                word.strip_prefix(&prefix)
                    .is_some_and(|val| !val.is_empty() && val != "0")
            })
        });
        if opted_out {
            continue;
        }
        let program = words.first().map(String::as_str);
        let group = words.get(1).map(String::as_str);
        let action = words.get(2).map(String::as_str);
        if program != Some("gh") {
            continue;
        }
        if group == Some("issue") && action == Some("comment") {
            if let Some(t) = comment_target(&words[3..]) {
                targets.push(t);
            }
        } else if group == Some("api")
            && let Some(t) = api_target(&words[2..])
        {
            targets.push(t);
        }
    }
    targets
}

/// Returns `true` when `facts` describes the user's own open issue with no non-bot outside discussion.
#[must_use]
pub fn unanswered(facts: &Facts) -> bool {
    !facts.pull_request
        && facts.author == facts.current_user
        && !facts
            .commenters
            .iter()
            .any(|c| c.login != facts.current_user && c.account_type != "Bot")
}

/// Queries `gh` inside `cwd` for authorship and comment discussion state on `target`.
#[must_use]
pub fn look_up_gh(target: &Target, cwd: &Path) -> Option<Facts> {
    let env = current_env();
    let program = find_program("gh", &env)?;
    let _ = LOOKUP_TIMEOUT_MS;
    let run_gh_cwd = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new(&program)
            .args(args)
            .current_dir(cwd)
            .envs(&env)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let _ = &run_program;

    let repository = match &target.repository {
        Some(r) => r.clone(),
        None => run_gh_cwd(&[
            "repo",
            "view",
            "--json",
            "nameWithOwner",
            "-q",
            ".nameWithOwner",
        ])?,
    };
    let route = format!("repos/{repository}/issues/{}", target.number);
    let issue_json = run_gh_cwd(&[
        "api",
        &route,
        "--jq",
        "{login: .user.login, pr: (.pull_request != null)}",
    ])?;
    let found: Value = serde_json::from_str(&issue_json).ok()?;
    let author = found.get("login")?.as_str()?.to_owned();
    let pull_request = found.get("pr")?.as_bool()?;

    let comments_route = format!("{route}/comments");
    let comments_raw = run_gh_cwd(&[
        "api",
        "--paginate",
        &comments_route,
        "--jq",
        ".[] | {login: .user.login, type: .user.type}",
    ])?;
    let mut commenters = Vec::new();
    for line in comments_raw.lines().filter(|l| !l.trim().is_empty()) {
        commenters.push(serde_json::from_str::<Commenter>(line).ok()?);
    }
    let current_user = run_gh_cwd(&["api", "user", "--jq", ".login"])?;
    Some(Facts {
        repository,
        number: target.number,
        current_user,
        author,
        pull_request,
        commenters,
    })
}

fn refusal(denied: &[Facts]) -> String {
    let named: Vec<String> = denied
        .iter()
        .map(|f| format!("{}#{}", f.repository, f.number))
        .collect();
    let where_arg = denied
        .first()
        .map_or_else(String::new, |f| format!("{} -R {}", f.number, f.repository));
    format!(
        "It comments on {}, an issue you wrote that nobody else has commented on, so there is no discussion thread yet. A decision or requirement for such an issue belongs in its body, not in a comment. Fetch the body (`gh issue view {where_arg} --json body -q .body`), add the content as a section, and save it with `gh issue edit {where_arg} --body-file <file>`. If this is a reply, a status note or a closing note the body cannot carry, run it again with `{ESCAPE}=1` in front.",
        named.join(", ")
    )
}

/// Evaluates `issue-comment-guard` using caller-supplied metadata lookup function `lookup`.
#[must_use]
pub fn guard(input: &Payload, lookup: &dyn Fn(&Target, &Path) -> Option<Facts>) -> Answer {
    let command = shell_command(input)?;
    let cwd = string_field(input, "cwd")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let denied: Vec<Facts> = comment_targets(command)
        .into_iter()
        .filter_map(|target| {
            let facts = lookup(&target, &cwd)?;
            unanswered(&facts).then_some(facts)
        })
        .collect();
    if denied.is_empty() {
        None
    } else {
        deny(&refusal(&denied))
    }
}

/// Evaluates `issue-comment-guard` against live GitHub API state via `gh`.
#[must_use]
pub fn run(input: &Payload) -> Answer {
    guard(input, &look_up_gh)
}
