//! Identifies private GitHub repositories named in text bound for a public GitHub repository.

use crate::commands::programs::{find_program, run_program};
use hookloom_core::dispatch::payload::{Payload, string_field, tool_input};
use hookloom_core::dispatch::shell::split_command;
use hookloom_core::dispatch::state::{digest, now_millis, read_record, write_record};
use hookloom_core::paths::{EnvMap, current_env};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Environment variable escape hatch permitting an intentional private repository reference.
pub const ESCAPE: &str = "PRIVATE_REF_OK";

const LOOKUP_TIMEOUT_MS: u64 = 20_000;

/// Cache TTL (`1 hour` in milliseconds) for `gh` owner and visibility lookups.
pub const CACHE_MILLISECONDS: u64 = 3_600_000;

static URL_REFERENCE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"github\.com[/:]([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)").ok());
static NUMBERED_REFERENCE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)#\d+").ok());
static SSH_ADDRESS_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^git@(?:ssh\.)?github\.com[A-Za-z0-9_.-]*:(.+)$").ok());
static ENDPOINT_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^/?repos/([^/{}$]+)/([^/{}$]+)(?:/|$)").ok());

const WRITING_SUBCOMMANDS: &[&str] = &[
    "issue create",
    "issue edit",
    "issue comment",
    "issue close",
    "pr create",
    "pr edit",
    "pr comment",
    "pr review",
    "pr close",
    "pr merge",
    "release create",
    "release edit",
];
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
const BODY_FILE_FLAGS: &[&str] = &["-F", "--body-file", "--file"];

/// GitHub repository visibility resolved via `gh api`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// Repository is explicitly private.
    Private,
    /// Repository is explicitly public.
    Public,
    /// Lookup failed or lacked permission; never blocks.
    Unknown,
}

/// Extracted mutating command target (`owner/repo`) and body-file text read from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    /// Target `owner/repo`.
    pub target: String,
    /// Concatenated contents of files supplied via `-F` / `--body-file` / `--file`.
    pub files: String,
}

/// Executes `gh` CLI arguments under the current environment with a 20-second timeout.
#[must_use]
pub fn run_gh(args: &[&str]) -> Option<String> {
    let env = current_env();
    let program = find_program("gh", &env)?;
    let finished = run_program(&program, args, &env, Some(LOOKUP_TIMEOUT_MS)).ok()?;
    (finished.code == 0).then_some(finished.stdout)
}

/// Signed-in GitHub owners and per-repository visibility cache backed by `gh`.
pub struct Lookups<'a> {
    runner: &'a dyn Fn(&[&str]) -> Option<String>,
    file: PathBuf,
    now: fn() -> u64,
}

impl<'a> Lookups<'a> {
    /// Creates a new lookup cache writing JSON entries to `file`.
    #[must_use]
    pub fn new(
        runner: &'a dyn Fn(&[&str]) -> Option<String>,
        file: PathBuf,
        now: fn() -> u64,
    ) -> Self {
        Self { runner, file, now }
    }

    /// Creates a production lookup cache backed by [`run_gh`] and wall-clock time.
    #[must_use]
    pub fn with_gh(file: PathBuf) -> Self {
        Self::new(&run_gh, file, now_millis)
    }

    /// Signed-in login plus accessible organization logins in lowercase, or empty if unavailable.
    #[must_use]
    pub fn owners(&self) -> Vec<String> {
        if let Some(Value::Array(known)) = self.recall("owners") {
            return known
                .iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .collect();
        }
        let Some(login) = (self.runner)(&["api", "user", "--jq", ".login"]) else {
            return Vec::new();
        };
        let orgs = (self.runner)(&["api", "user/orgs", "--paginate", "--jq", ".[].login"])
            .unwrap_or_default();
        let mut unique = BTreeSet::new();
        for name in std::iter::once(login.as_str()).chain(orgs.lines()) {
            let clean = name.trim().to_ascii_lowercase();
            if !clean.is_empty() {
                unique.insert(clean);
            }
        }
        let owners: Vec<String> = unique.into_iter().collect();
        self.remember(
            "owners",
            Value::Array(owners.iter().map(|s| json!(s)).collect()),
        );
        owners
    }

    /// Resolves `repository` visibility via cached or live `gh api repos/<owner>/<repo>` lookup.
    #[must_use]
    pub fn visibility(&self, repository: &str) -> Visibility {
        let key = format!("repository:{repository}");
        if let Some(Value::String(known)) = self.recall(&key) {
            if known == "private" {
                return Visibility::Private;
            }
            if known == "public" {
                return Visibility::Public;
            }
        }
        let route = format!("repos/{repository}");
        let Some(answer) = (self.runner)(&["api", &route, "--jq", ".private"]) else {
            return Visibility::Unknown;
        };
        let vis = match answer.trim() {
            "true" => Visibility::Private,
            "false" => Visibility::Public,
            _ => return Visibility::Unknown,
        };
        let label = match vis {
            Visibility::Private => "private",
            Visibility::Public => "public",
            Visibility::Unknown => return vis,
        };
        self.remember(&key, Value::String(label.to_owned()));
        vis
    }

    fn load(&self) -> Map<String, Value> {
        read_record(&self.file).unwrap_or_default()
    }

    fn recall(&self, key: &str) -> Option<Value> {
        let map = self.load();
        let entry = map.get(key)?.as_object()?;
        let at = entry.get("at")?.as_u64()?;
        let elapsed = (self.now)().saturating_sub(at);
        if elapsed < CACHE_MILLISECONDS {
            entry.get("value").cloned()
        } else {
            None
        }
    }

    fn remember(&self, key: &str, value: Value) {
        let mut map = self.load();
        map.insert(
            key.to_owned(),
            json!({
                "at": (self.now)(),
                "value": value,
            }),
        );
        write_record(&self.file, &map);
    }
}

fn slug(owner: &str, name: &str) -> String {
    let trimmed = name
        .trim_end_matches('.')
        .strip_suffix(".git")
        .unwrap_or(name.trim_end_matches('.'))
        .trim_end_matches('.');
    format!("{owner}/{trimmed}").to_ascii_lowercase()
}

fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for ch in text.chars() {
        if matches!(
            ch,
            '.' | '*' | '+' | '?' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn preceded_by_ref_delimiter(text: &str, start: usize) -> bool {
    let Some(prev) = text[..start].chars().next_back() else {
        return true;
    };
    !(prev.is_ascii_alphanumeric() || matches!(prev, '_' | '/' | '.' | ':' | '@' | '-'))
}

/// Extracts GitHub repository slugs (`owner/name`) mentioned in `text`, in order of first sight.
#[must_use]
pub fn references(text: &str, owners: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    let mut push_repo = |owner: &str, name: &str| {
        let repo = slug(owner, name);
        if !repo.ends_with('/') && seen.insert(repo.clone()) {
            found.push(repo);
        }
    };

    if let Some(url_re) = URL_REFERENCE_RE.as_ref() {
        for caps in url_re.captures_iter(text) {
            let owner = caps.get(1).map_or("", |m| m.as_str());
            let name = caps.get(2).map_or("", |m| m.as_str());
            push_repo(owner, name);
        }
    }
    if let Some(num_re) = NUMBERED_REFERENCE_RE.as_ref() {
        for caps in num_re.captures_iter(text) {
            if let (Some(whole), Some(owner), Some(name)) = (caps.get(0), caps.get(1), caps.get(2))
                && preceded_by_ref_delimiter(text, whole.start())
            {
                push_repo(owner.as_str(), name.as_str());
            }
        }
    }
    if !owners.is_empty() {
        let escaped: Vec<String> = owners.iter().map(|o| regex_escape(o)).collect();
        let pat = format!(r"(?i)({})/([A-Za-z0-9_.-]*[A-Za-z0-9_])", escaped.join("|"));
        if let Ok(own_re) = Regex::new(&pat) {
            for caps in own_re.captures_iter(text) {
                if let (Some(whole), Some(owner), Some(name)) =
                    (caps.get(0), caps.get(1), caps.get(2))
                    && preceded_by_ref_delimiter(text, whole.start())
                {
                    push_repo(owner.as_str(), name.as_str());
                }
            }
        }
    }
    found
}

/// Returns newly added private repositories referenced against public `target`.
#[must_use]
pub fn added_private_references(
    added: &str,
    previous: &str,
    target: &str,
    lookups: &Lookups<'_>,
) -> Vec<String> {
    let owners = lookups.owners();
    let already: HashSet<String> = references(previous, &owners).into_iter().collect();
    let candidate: Vec<String> = references(added, &owners)
        .into_iter()
        .filter(|repo| !already.contains(repo))
        .collect();
    if candidate.is_empty()
        || lookups.visibility(&target.to_ascii_lowercase()) != Visibility::Public
    {
        return Vec::new();
    }
    candidate
        .into_iter()
        .filter(|repo| lookups.visibility(repo) == Visibility::Private)
        .collect()
}

/// Parses `owner/name` from a GitHub HTTPS/SSH URL or SCP remote address.
#[must_use]
pub fn repository_of_address(address: &str) -> Option<String> {
    let path_str = if let Some(caps) = SSH_ADDRESS_RE.as_ref().and_then(|re| re.captures(address)) {
        caps.get(1)?.as_str().to_owned()
    } else if let Ok(uri) = fluent_uri::Uri::parse(address) {
        let host = uri.authority()?.host();
        if !host.ends_with("github.com") {
            return None;
        }
        uri.path().as_str().to_owned()
    } else {
        return None;
    };

    let mut parts = path_str.split('/').filter(|p| !p.is_empty());
    let owner = parts.next()?;
    let name = parts.next()?;
    Some(slug(owner, name))
}

/// Reads `git remote get-url origin` inside `directory` and returns its GitHub `owner/name`.
#[must_use]
pub fn origin_repository(directory: &Path) -> Option<String> {
    let env = current_env();
    let program = find_program("git", &env)?;
    let dir_str = directory.to_string_lossy();
    let finished = run_program(
        &program,
        &["-C", &dir_str, "remote", "get-url", "origin"],
        &env,
        Some(LOOKUP_TIMEOUT_MS),
    )
    .ok()?;
    if finished.code != 0 {
        return None;
    }
    repository_of_address(finished.stdout.trim())
}

fn flag_value(words: &[String], flags: &[&str]) -> Option<String> {
    let index = words.iter().position(|word| {
        flags.contains(&word.as_str())
            || (word.starts_with("--")
                && word
                    .split_once('=')
                    .is_some_and(|(name, _)| flags.contains(&name)))
    })?;
    let word = words.get(index)?;
    match word.split_once('=') {
        Some((_, rhs)) => Some(rhs.to_owned()),
        None => words.get(index + 1).cloned(),
    }
}

fn api_target(words: &[String]) -> Option<String> {
    let mut endpoint: Option<&str> = None;
    let mut index = 0usize;
    while index < words.len() {
        let word = words[index].as_str();
        if API_VALUE_FLAGS.contains(&word) {
            index += 2;
            continue;
        }
        if !word.starts_with('-') && endpoint.is_none() {
            endpoint = Some(word);
        }
        index += 1;
    }
    let method = flag_value(words, &["-X", "--method"])
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| {
            if words.iter().any(|w| API_BODY_FLAGS.contains(&w.as_str())) {
                "POST".to_owned()
            } else {
                "GET".to_owned()
            }
        });
    if method == "GET" {
        return None;
    }
    let caps = ENDPOINT_RE.as_ref()?.captures(endpoint.unwrap_or(""))?;
    let owner = caps.get(1)?.as_str();
    let name = caps.get(2)?.as_str();
    Some(slug(owner, name))
}

fn file_text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn write_of(words: &[String], cwd: &Path) -> Option<String> {
    let program = words.first()?.as_str();
    let rest = &words[1..];
    if program == "git" {
        let commit_idx = rest.iter().position(|w| w == "commit")?;
        let dir = flag_value(&rest[..commit_idx], &["-C"]).unwrap_or_else(|| ".".to_owned());
        return origin_repository(&cwd.join(dir));
    }
    if program != "gh" {
        return None;
    }
    if rest.first().map(String::as_str) == Some("api") {
        return api_target(&rest[1..]);
    }
    let action = rest.get(..2)?.join(" ");
    if !WRITING_SUBCOMMANDS.contains(&action.as_str()) {
        return None;
    }
    match flag_value(rest, &["-R", "--repo"]) {
        Some(named) if named.contains('/') => Some(named.to_ascii_lowercase()),
        _ => origin_repository(cwd),
    }
}

/// Returns repository write operations parsed from compound shell `command` under `cwd`.
#[must_use]
pub fn repository_writes(command: &str, cwd: &Path) -> Vec<Write> {
    let Some(split) = split_command(command) else {
        return Vec::new();
    };
    let prefix = format!("{ESCAPE}=");
    let mut out = Vec::new();
    for (position, words) in split.words.iter().enumerate() {
        let opted_out = split.prefixes.get(position).is_some_and(|prefs| {
            prefs.iter().any(|word| {
                word.strip_prefix(&prefix)
                    .is_some_and(|val| !val.is_empty() && val != "0")
            })
        });
        let target = if opted_out {
            None
        } else {
            write_of(words, cwd)
        };
        let Some(target) = target else {
            continue;
        };
        let mut files = Vec::new();
        for (idx, word) in words.iter().enumerate() {
            if BODY_FILE_FLAGS.contains(&word.as_str()) {
                let arg = words.get(idx + 1).map(String::as_str).unwrap_or("");
                files.push(file_text(&cwd.join(arg)));
            }
        }
        out.push(Write {
            target,
            files: files.join("\n"),
        });
    }
    out
}

/// Returns nearest existing directory enclosing `path`.
#[must_use]
pub fn existing_directory(path: &Path, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let Some(parent) = path.parent() else {
        return path.to_path_buf();
    };
    if exists(parent) || parent == path {
        parent.to_path_buf()
    } else {
        existing_directory(parent, exists)
    }
}

/// Evaluates cache file location under `env` (`$CACHE/hookloom/examples/repository-visibility.json`).
#[must_use]
pub fn visibility_cache_path(env: &EnvMap) -> PathBuf {
    hookloom_core::paths::cache_directory(env)
        .join("examples")
        .join("repository-visibility.json")
}

/// Helper computing digest for state tests.
#[must_use]
pub fn visibility_key(repo: &str) -> String {
    digest(&Value::String(repo.to_owned()))
}

#[allow(dead_code)]
fn _unused_payload_imports(_: &Payload, _: &Value) {
    let _ = (string_field, tool_input);
}
