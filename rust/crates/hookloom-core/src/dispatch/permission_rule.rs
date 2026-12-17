//! Evaluates handler `if` permission rules against tool invocations.

use crate::dispatch::payload::{Payload, string_field, tool_input};
use crate::dispatch::shell::split_command;
use fluent_uri::Uri;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Parsed permission rule (`Tool` or `Tool(specifier)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRule {
    /// Target tool name or wildcard pattern.
    pub tool: String,
    /// Optional parenthesized specifier (`None` for bare `Tool` or `Tool(*)`).
    pub specifier: Option<String>,
}

/// Anchor directories used when evaluating path-based permission rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directories {
    /// Working directory of the session.
    pub cwd: String,
    /// User home directory.
    pub home: String,
    /// User settings directory (for `/`-anchored rules).
    pub settings: String,
}

static PARSE_RULE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?s)^([^()\s]+)(?:\((.*)\))?$").ok());
static PARAMETER_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(.*)$").ok());
static WINDOWS_DRIVE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z]):").ok());

fn is_command_tool(tool: &str) -> bool {
    matches!(tool, "Bash" | "Monitor" | "PowerShell")
}

fn covered_file_tools(tool: &str) -> Option<&'static [&'static str]> {
    match tool {
        "Edit" => Some(&["Edit", "Write", "NotebookEdit", "MultiEdit"]),
        "Read" => Some(&["Read"]),
        _ => None,
    }
}

fn is_path_rule_never_matched(tool: &str) -> bool {
    matches!(
        tool,
        "Write" | "NotebookEdit" | "MultiEdit" | "Glob" | "Grep"
    )
}

/// Parses a rule string such as `Bash(git *)` or `Read`.
#[must_use]
pub fn parse_permission_rule(rule: &str) -> Option<PermissionRule> {
    let caps = PARSE_RULE_RE.as_ref()?.captures(rule)?;
    let tool = caps.get(1)?.as_str().to_owned();
    let specifier = caps
        .get(2)
        .map(|m| m.as_str())
        .filter(|s| *s != "*")
        .map(str::to_owned);
    Some(PermissionRule { tool, specifier })
}

/// Returns a human explanation why `rule` cannot be evaluated, or `None` when supported.
#[must_use]
pub fn permission_rule_problem(rule: &str) -> Option<String> {
    let Some(parsed) = parse_permission_rule(rule) else {
        let quoted = serde_json::to_string(rule).unwrap_or_else(|_| format!("{rule:?}"));
        return Some(format!("{quoted} is not a permission rule"));
    };
    let specifier = parsed.specifier.as_ref()?;
    if is_command_tool(&parsed.tool) || covered_file_tools(&parsed.tool).is_some() {
        return None;
    }
    if is_path_rule_never_matched(&parsed.tool) {
        return Some(format!(
            "Claude Code never matches a {}(...) path rule; write an Edit or Read rule",
            parsed.tool
        ));
    }
    if parsed.tool.starts_with("mcp__") {
        return Some("Claude Code skips an MCP rule that has parentheses".to_owned());
    }
    if !PARAMETER_RE
        .as_ref()
        .is_some_and(|re| re.is_match(specifier))
    {
        return Some(format!(
            "cannot evaluate the specifier of a {} rule",
            parsed.tool
        ));
    }
    None
}

fn escaped_regex_literal(text: &str) -> String {
    regex::escape(text)
}

fn wildcard(pattern: &str, text: &str) -> bool {
    let body = pattern
        .split('*')
        .map(escaped_regex_literal)
        .collect::<Vec<_>>()
        .join(".*");
    Regex::new(&format!("(?s)^{body}$")).is_ok_and(|re| re.is_match(text))
}

fn command_matches(specifier: &str, command: &str) -> bool {
    let pattern_owned;
    let pattern = if let Some(prefix) = specifier.strip_suffix(":*") {
        pattern_owned = format!("{prefix} *");
        pattern_owned.as_str()
    } else {
        specifier
    };
    let bare = pattern
        .strip_suffix(" *")
        .filter(|prefix| !prefix.contains('*'));
    bare == Some(command) || wildcard(pattern, command)
}

fn command_rule_matches(specifier: &str, command: &str) -> bool {
    let Some(split) = split_command(command) else {
        return true;
    };
    let stripped = specifier
        .strip_suffix(" *")
        .or_else(|| specifier.strip_suffix(":*"))
        .unwrap_or(specifier);
    let names_more_than_program = stripped.contains(' ');
    if split.expands && names_more_than_program {
        return true;
    }
    split
        .commands
        .iter()
        .any(|simple| command_matches(specifier, simple))
}

fn glob_regex_source(pattern: &str) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("**/") {
            out.push_str("(?:[^/]*/)*");
            rest = after;
        } else if let Some(after) = rest.strip_prefix("**") {
            out.push_str(".*");
            rest = after;
        } else if let Some(after) = rest.strip_prefix('*') {
            out.push_str("[^/]*");
            rest = after;
        } else if let Some(after) = rest.strip_prefix('?') {
            out.push_str("[^/]");
            rest = after;
        } else if let Some(c) = rest.chars().next() {
            let mut buf = [0u8; 4];
            out.push_str(&regex::escape(c.encode_utf8(&mut buf)));
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

fn posix_path(path: &str) -> String {
    let forward = path.replace('\\', "/");
    if let Some(re) = WINDOWS_DRIVE_RE.as_ref()
        && let Some(caps) = re.captures(&forward)
        && let Some(m) = caps.get(1)
    {
        let drive = m.as_str().to_ascii_lowercase();
        return format!("/{drive}{}", &forward[2..]);
    }
    forward
}

fn posix_resolve(base: &str, rel: &str) -> String {
    let combined = if rel.starts_with('/') {
        rel.to_owned()
    } else if base.ends_with('/') {
        format!("{base}{rel}")
    } else {
        format!("{base}/{rel}")
    };
    let mut stack: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            s => stack.push(s),
        }
    }
    if stack.is_empty() {
        "/".to_owned()
    } else {
        format!("/{}", stack.join("/"))
    }
}

fn path_matches(specifier: &str, path: &str, directories: &Directories) -> bool {
    let cwd_posix = posix_path(&directories.cwd);
    let target = posix_resolve(&cwd_posix, &posix_path(path));
    let mut anchor = cwd_posix;
    let mut pattern = specifier;
    if let Some(after) = specifier.strip_prefix("//") {
        anchor.clear();
        pattern = after;
    } else if let Some(after) = specifier.strip_prefix("~/") {
        anchor = posix_path(&directories.home);
        pattern = after;
    } else if let Some(after) = specifier.strip_prefix('/') {
        anchor = posix_path(&directories.settings);
        pattern = after;
    } else if let Some(after) = specifier.strip_prefix("./") {
        pattern = after;
    }
    let any_depth = if !specifier.starts_with("./")
        && !specifier.starts_with('/')
        && !specifier.starts_with("~/")
        && !pattern.contains('/')
    {
        "(?:[^/]*/)*"
    } else {
        ""
    };
    let prefix = regex::escape(anchor.strip_suffix('/').unwrap_or(&anchor));
    let trimmed_pat = pattern.strip_suffix('/').unwrap_or(pattern);
    let source = format!(
        "(?s)^{prefix}/{any_depth}{}(?:/.*)?$",
        glob_regex_source(trimmed_pat)
    );
    Regex::new(&source).is_ok_and(|re| re.is_match(&target))
}

fn parameter_matches(specifier: &str, payload: &Payload, tool: &str) -> bool {
    let Some(caps) = PARAMETER_RE.as_ref().and_then(|re| re.captures(specifier)) else {
        return false;
    };
    let (Some(name), Some(expected)) = (
        caps.get(1).map(|m| m.as_str()),
        caps.get(2).map(|m| m.as_str().trim()),
    ) else {
        return false;
    };
    let input = tool_input(payload);
    if tool == "WebFetch" && name == "domain" {
        let Some(url) = input.get("url").and_then(Value::as_str) else {
            return false;
        };
        let Ok(uri) = Uri::parse(url) else {
            return false;
        };
        let Some(host) = uri.authority().map(|a| a.host()) else {
            return false;
        };
        return !host.is_empty() && wildcard(expected, host);
    }
    match input.get(name) {
        Some(Value::String(s)) => wildcard(expected, s),
        Some(Value::Number(n)) => wildcard(expected, &n.to_string()),
        Some(Value::Bool(b)) => wildcard(expected, if *b { "true" } else { "false" }),
        _ => false,
    }
}

/// Evaluates whether a tool call payload satisfies `rule`.
#[must_use]
pub fn permission_rule_matches(
    rule: &PermissionRule,
    payload: &Payload,
    directories: &Directories,
) -> bool {
    let Some(tool) = string_field(payload, "tool_name") else {
        return false;
    };
    let covered = covered_file_tools(&rule.tool);
    let named = if rule.tool.contains('*') {
        wildcard(&rule.tool, tool)
    } else {
        tool == rule.tool
    };
    let Some(ref specifier) = rule.specifier else {
        return named;
    };
    let input = tool_input(payload);
    if is_command_tool(&rule.tool) {
        let Some(command) = input.get("command").and_then(Value::as_str) else {
            return false;
        };
        return named && command_rule_matches(specifier, command);
    }
    if let Some(allowed_tools) = covered {
        let path = input
            .get("file_path")
            .or_else(|| input.get("notebook_path"))
            .and_then(Value::as_str);
        return allowed_tools.contains(&tool)
            && path.is_some_and(|p| path_matches(specifier, p, directories));
    }
    named && parameter_matches(specifier, payload, tool)
}
