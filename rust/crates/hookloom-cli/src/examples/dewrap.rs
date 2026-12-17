//! PostToolUse hook joining newly wrapped Markdown and comment prose in edited files.

pub mod comments;
pub mod docstrings;
pub mod file;
pub mod lines;
pub mod markdown;
pub mod verbatim;

use crate::examples::dewrap::file::{Edit, rejoin_file};
use crate::examples::hook::{Answer, shell_command};
use hookloom_core::dispatch::payload::{Payload, string_field, tool_input};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

static PATCH_HEADER_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\*\*\* (Add File|Update File|Delete File|Move to): (.*)$").ok());

fn added_regions(patch: &str) -> BTreeMap<String, Vec<String>> {
    let mut regions: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name: Option<String> = None;
    let mut added: Vec<String> = Vec::new();
    let flush = |name: &Option<String>,
                 added: &mut Vec<String>,
                 regions: &mut BTreeMap<String, Vec<String>>| {
        if let Some(target) = name
            && !added.is_empty()
        {
            regions
                .entry(target.clone())
                .or_default()
                .push(added.join("\n"));
        }
        added.clear();
    };

    let raw_lines: Vec<&str> = patch
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let slice = if raw_lines.len() >= 2 {
        &raw_lines[1..raw_lines.len() - 1]
    } else {
        &[]
    };
    for &line in slice {
        if let Some(caps) = PATCH_HEADER_RE.as_ref().and_then(|re| re.captures(line)) {
            flush(&name, &mut added, &mut regions);
            let kind = caps.get(1).map_or("", |m| m.as_str());
            let target = caps.get(2).map_or("", |m| m.as_str());
            name = if kind == "Delete File" {
                None
            } else {
                Some(target.to_owned())
            };
        } else if let Some(rest) = line.strip_prefix('+')
            && name.is_some()
        {
            added.push(rest.to_owned());
        } else {
            flush(&name, &mut added, &mut regions);
        }
    }
    flush(&name, &mut added, &mut regions);
    regions
}

fn after_patch(input: &Payload, patch: &str) -> Vec<String> {
    let Some(response) = input.get("tool_response").and_then(Value::as_str) else {
        return vec![
            "dewrap: cannot determine whether the patch succeeded; inspect its added prose manually"
                .to_owned(),
        ];
    };
    if !response.starts_with("Success") && !response.starts_with("Exit code: 0\n") {
        return Vec::new();
    }
    let cwd = string_field(input, "cwd")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut out = Vec::new();
    for (name, regions) in added_regions(patch) {
        let path = cwd.join(&name);
        if !path.is_file() {
            out.push(format!(
                "dewrap: {name} is unavailable after the patch; inspect its added prose manually"
            ));
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let content = raw.replace("\r\n", "\n");
        let counts: HashMap<&str, usize> = regions
            .iter()
            .filter(|r| !r.is_empty())
            .map(|r| (r.as_str(), content.matches(r.as_str()).count()))
            .collect();
        let present: Vec<&String> = regions.iter().filter(|r| !r.is_empty()).collect();
        let unique: Vec<String> = present
            .iter()
            .filter(|r| counts.get(r.as_str()).copied() == Some(1))
            .map(|r| (*r).clone())
            .collect();
        if present
            .iter()
            .any(|r| counts.get(r.as_str()).copied().unwrap_or(0) > 1)
        {
            out.push(format!(
                "dewrap: could not identify the edited occurrence in {name}; inspect the added prose manually"
            ));
        }
        if present
            .iter()
            .any(|r| counts.get(r.as_str()).copied().unwrap_or(0) == 0)
        {
            out.push(format!(
                "dewrap: could not find an added region in {name}; inspect the added prose manually"
            ));
        }
        if !unique.is_empty()
            && let Some(done) = rejoin_file(
                &path,
                &Edit::Regions {
                    regions: unique,
                    everywhere: false,
                },
            )
        {
            out.push(done);
        }
    }
    out
}

fn edit_of(tool: &str, input: &serde_json::Map<String, Value>) -> Edit {
    let added = |val: Option<&Value>| -> Vec<String> {
        match val.and_then(Value::as_str) {
            Some(s) if !s.is_empty() => vec![s.to_owned()],
            _ => Vec::new(),
        }
    };
    let everywhere = input.get("replace_all").and_then(Value::as_bool) == Some(true);
    if tool == "Edit" {
        return Edit::Regions {
            regions: added(input.get("new_string")),
            everywhere,
        };
    }
    if tool != "MultiEdit" {
        return Edit::Whole;
    }
    let regions = input
        .get("edits")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .flat_map(|item| added(item.as_object().and_then(|o| o.get("new_string"))))
                .collect()
        })
        .unwrap_or_default();
    Edit::Regions {
        regions,
        everywhere,
    }
}

fn report(messages: &[String]) -> Answer {
    if messages.is_empty() {
        None
    } else {
        Some(json!({ "systemMessage": messages.join("\n") }))
    }
}

/// Evaluates `dewrap` against a `PostToolUse` payload.
#[must_use]
pub fn run(input: &Payload) -> Answer {
    let tool = string_field(input, "tool_name").unwrap_or("");
    if tool == "apply_patch" {
        let messages = after_patch(input, shell_command(input).unwrap_or(""));
        return report(&messages);
    }
    let ti = tool_input(input);
    let path_str = ti.get("file_path").and_then(Value::as_str)?;
    let cwd = string_field(input, "cwd")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let path = if Path::new(path_str).is_absolute() {
        PathBuf::from(path_str)
    } else {
        cwd.join(path_str)
    };
    let msg = rejoin_file(&path, &edit_of(tool, ti));
    match msg {
        Some(m) => report(&[m]),
        None => None,
    }
}
