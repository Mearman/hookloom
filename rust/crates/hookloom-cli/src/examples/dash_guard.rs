//! Refuses edits or shell commands introducing an em-dash or spaced double hyphen.

use crate::examples::codex_patch::patch_changes;
use crate::examples::dash::check::{Finding, check_file, check_prose, describe_findings};
use crate::examples::dash::commands::published_texts;
use crate::examples::hook::{Answer, deny, shell_command};
use hookloom_core::dispatch::payload::{Payload, string_field, tool_input};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const ADVICE: &str = "Rewrite the affected sentences as plain prose (a full stop, comma, colon or parentheses) and retry.";

/// Described file change evaluated before and after an edit or patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDelta {
    /// Target path used to select syntax rules.
    pub path: String,
    /// Previous text.
    pub before: String,
    /// New text.
    pub after: String,
}

fn notebook_extension(language: &str) -> &'static str {
    match language.to_ascii_lowercase().as_str() {
        "python" => ".py",
        "r" => ".r",
        "julia" => ".jl",
        "javascript" => ".js",
        "typescript" => ".ts",
        "bash" => ".sh",
        _ => ".py",
    }
}

fn existing_file(path: &str) -> Option<String> {
    let p = Path::new(path);
    if p.is_file() {
        fs::read_to_string(p).ok()
    } else {
        None
    }
}

/// Returns findings introduced by `change` relative to `change.before`.
#[must_use]
pub fn added_findings(change: &FileDelta) -> Vec<Finding> {
    let now = check_file(&change.path, &change.after);
    let then = check_file(&change.path, &change.before);
    if now.len() <= then.len() {
        return Vec::new();
    }
    let mut remaining: HashMap<(&str, &str), isize> = HashMap::new();
    for f in &then {
        *remaining
            .entry((f.text.as_str(), f.what.as_str()))
            .or_insert(0) += 1;
    }
    let added: Vec<Finding> = now
        .iter()
        .filter(|f| {
            let entry = remaining
                .entry((f.text.as_str(), f.what.as_str()))
                .or_insert(0);
            let left = *entry;
            *entry = left - 1;
            left <= 0
        })
        .cloned()
        .collect();
    if added.is_empty() { now } else { added }
}

fn notebook_change(input: &serde_json::Map<String, serde_json::Value>, path: &str) -> FileDelta {
    let after = input
        .get("new_source")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_owned();
    let mut cell_type = input
        .get("cell_type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_owned();
    let mut before = String::new();
    let mut language = "python".to_owned();

    if let Some(raw) = existing_file(path)
        && let Ok(notebook) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(nb_obj) = notebook.as_object()
    {
        if let Some(lang) = nb_obj
            .get("metadata")
            .and_then(serde_json::Value::as_object)
            .and_then(|m| m.get("language_info"))
            .and_then(serde_json::Value::as_object)
            .and_then(|l| l.get("name"))
            .and_then(serde_json::Value::as_str)
        {
            language = lang.to_owned();
        }
        let edit_mode = input
            .get("edit_mode")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("replace");
        let cell_id = input.get("cell_id");
        if edit_mode == "replace"
            && let Some(cells) = nb_obj.get("cells").and_then(serde_json::Value::as_array)
            && let Some(cell) = cells.iter().find_map(|c| {
                c.as_object()
                    .filter(|obj| cell_id.is_some() && obj.get("id") == cell_id)
            })
        {
            match cell.get("source") {
                Some(serde_json::Value::Array(parts)) => {
                    before = parts
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .collect::<String>();
                }
                Some(serde_json::Value::String(s)) => {
                    before = s.clone();
                }
                _ => {}
            }
            if cell_type.is_empty()
                && let Some(ct) = cell.get("cell_type").and_then(serde_json::Value::as_str)
            {
                cell_type = ct.to_owned();
            }
        }
    }

    let extension = if cell_type == "markdown" {
        ".md"
    } else {
        notebook_extension(&language)
    };
    FileDelta {
        path: format!("cell{extension}"),
        before,
        after,
    }
}

fn file_change(
    tool: &str,
    input: &serde_json::Map<String, serde_json::Value>,
) -> Option<FileDelta> {
    let field_str = |name: &str| {
        input
            .get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let path_key = if tool == "NotebookEdit" {
        "notebook_path"
    } else {
        "file_path"
    };
    let path = field_str(path_key);
    if path.is_empty() {
        return None;
    }
    if tool == "Write" {
        return Some(FileDelta {
            before: existing_file(&path).unwrap_or_default(),
            after: field_str("content"),
            path,
        });
    }
    if tool == "NotebookEdit" {
        if input.get("edit_mode").and_then(serde_json::Value::as_str) == Some("delete") {
            return None;
        }
        return Some(notebook_change(input, &path));
    }
    if tool != "Edit" {
        return None;
    }
    let old = field_str("old_string");
    let replacement = field_str("new_string");
    let Some(content) = existing_file(&path).filter(|c| c.contains(&old)) else {
        return Some(FileDelta {
            path,
            before: old,
            after: replacement,
        });
    };
    let replace_all = input
        .get("replace_all")
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    let after = if replace_all {
        content.replace(&old, &replacement)
    } else {
        content.replacen(&old, &replacement, 1)
    };
    Some(FileDelta {
        path,
        before: content,
        after,
    })
}

fn refusal(what: &str, details: &str) -> Answer {
    deny(&format!(
        "{what} an em-dash or a spaced double hyphen used as a dash, both of which are banned in written output. {ADVICE}{details}"
    ))
}

fn judge_patch(input: &Payload, command: &str) -> Answer {
    let cwd = string_field(input, "cwd")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let changes = match patch_changes(command, &cwd) {
        Ok(c) => c,
        Err(err) => {
            return deny(&format!(
                "Cannot inspect the patch for prohibited prose: {err}"
            ));
        }
    };
    let findings: Vec<Finding> = changes
        .into_iter()
        .flat_map(|fc| {
            added_findings(&FileDelta {
                path: fc.path,
                before: fc.before,
                after: fc.after,
            })
        })
        .collect();
    if findings.is_empty() {
        None
    } else {
        refusal(
            "This change adds",
            &format!(" Lines involved:\n{}", describe_findings(&findings)),
        )
    }
}

/// Evaluates `dash-guard` against a `PreToolUse` payload.
#[must_use]
pub fn run(input: &Payload) -> Answer {
    let tool = string_field(input, "tool_name").unwrap_or("");
    let command = shell_command(input).unwrap_or("");
    if tool == "apply_patch" {
        return judge_patch(input, command);
    }
    if tool == "Bash" {
        let cwd = string_field(input, "cwd")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let flagged: Vec<String> = published_texts(command, &cwd)
            .into_iter()
            .filter_map(|pt| {
                let findings = check_prose(&pt.text);
                if findings.is_empty() {
                    None
                } else {
                    Some(format!("{}:\n{}", pt.source, describe_findings(&findings)))
                }
            })
            .collect();
        if flagged.is_empty() {
            return None;
        }
        return refusal(
            "This command publishes text containing",
            &format!("\n{}", flagged.join("\n")),
        );
    }

    let change = file_change(tool, tool_input(input));
    let added = change.as_ref().map_or_else(Vec::new, added_findings);
    if added.is_empty() {
        None
    } else {
        refusal(
            "This change adds",
            &format!(" Lines involved:\n{}", describe_findings(&added)),
        )
    }
}
