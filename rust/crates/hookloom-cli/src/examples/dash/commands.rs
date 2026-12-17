//! Extracts commit, tag, and note messages plus GitHub titles/bodies a shell command would publish.

use hookloom_core::dispatch::shell::split_command;
use hookloom_core::paths::{current_env, expand_tilde, home_dir};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

/// Text block extracted from a shell command or referenced body file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishedText {
    /// Human-readable origin label (`"git commit message"`, `"gh pr --body"`, `"heredoc"`, etc.).
    pub source: String,
    /// Extracted payload text.
    pub text: String,
}

const MESSAGE_SUBCOMMANDS: &[&str] = &["commit", "merge", "tag", "notes"];
const GIT_OPTIONS_WITH_VALUE: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--exec-path",
    "--config-env",
];
const GH_TEXT_GROUPS: &[&str] = &["issue", "pr", "release", "discussion", "gist"];
const GH_API_TEXT_FIELDS: &[&str] = &["body", "title", "message", "description", "notes", "name"];
const PREFIXES: &[&str] = &["env", "exec", "sudo"];

static PUBLISHER_ON_LINE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?:^|[;&|(`]|\$\()\s*(?:(?:env|command|exec|time|nohup|sudo)\s+)*(?:git|gh)\b")
        .ok()
});
static HEREDOC_TARGET_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:>>?|\btee(?:\s+-a)?)\s*(\S+)").ok());
static ENV_ASSIGN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*=").ok());

fn gh_text_option_kind(name: &str) -> Option<&'static str> {
    match name {
        "-b" | "--body" | "-t" | "--title" | "-n" | "--notes" | "-d" | "--desc" => Some("text"),
        "-F" | "--body-file" | "--notes-file" => Some("file"),
        _ => None,
    }
}

struct Heredoc {
    opener: String,
    body: String,
}

/// Scans `opener` for `(?<!<)<<(-?)\s*(["']?)([A-Za-z_][A-Za-z0-9_]*)\2`.
fn find_heredoc_markers(opener: &str) -> Vec<(bool, String)> {
    let bytes = opener.as_bytes();
    let mut found = Vec::new();
    let mut i = 0usize;
    while i + 2 <= bytes.len() {
        if bytes[i] == b'<' && bytes.get(i + 1) == Some(&b'<') && (i == 0 || bytes[i - 1] != b'<') {
            let mut pos = i + 2;
            let dash = bytes.get(pos) == Some(&b'-');
            if dash {
                pos += 1;
            }
            while pos < bytes.len() {
                if let Some(ch) = opener[pos..].chars().next()
                    && ch.is_whitespace()
                {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            let quote = match bytes.get(pos) {
                Some(q @ (b'"' | b'\'')) => {
                    pos += 1;
                    Some(*q)
                }
                _ => None,
            };
            let ident_start = pos;
            if let Some(&first) = bytes.get(pos)
                && (first.is_ascii_alphabetic() || first == b'_')
            {
                pos += 1;
                while pos < bytes.len()
                    && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_')
                {
                    pos += 1;
                }
                let delim = opener[ident_start..pos].to_owned();
                if let Some(q) = quote {
                    if bytes.get(pos) == Some(&q) {
                        pos += 1;
                        found.push((dash, delim));
                        i = pos;
                        continue;
                    }
                } else {
                    found.push((dash, delim));
                    i = pos;
                    continue;
                }
            }
        }
        i += opener[i..].chars().next().map_or(1, char::len_utf8);
    }
    found
}

fn heredocs(command: &str) -> Vec<Heredoc> {
    let lines: Vec<&str> = command.split('\n').collect();
    let mut found = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        let opener = lines[index];
        index += 1;
        for (dash, delimiter) in find_heredoc_markers(opener) {
            let mut body = Vec::new();
            while index < lines.len() {
                let raw = lines[index];
                let candidate = if dash {
                    raw.trim_start_matches('\t').trim()
                } else {
                    raw.trim()
                };
                if candidate == delimiter {
                    break;
                }
                body.push(raw);
                index += 1;
            }
            index += 1;
            found.push(Heredoc {
                opener: opener.to_owned(),
                body: body.join("\n"),
            });
        }
    }
    found
}

fn file_text(path: &str, cwd: &Path) -> Option<String> {
    let env = current_env();
    let home = home_dir(&env);
    let expanded = if path == "~" {
        home
    } else {
        expand_tilde(path, &home)
    };
    let resolved = if expanded.is_absolute() {
        expanded
    } else {
        cwd.join(expanded)
    };
    fs::read_to_string(resolved).ok()
}

struct ParsedOption {
    name: String,
    value: String,
    next: usize,
}

fn parse_option(
    words: &[String],
    position: usize,
    wanted: &dyn Fn(&str) -> bool,
) -> Option<ParsedOption> {
    let word = words.get(position)?.as_str();
    let separate = |name: &str| -> Option<ParsedOption> {
        let value = words.get(position + 1)?.clone();
        Some(ParsedOption {
            name: name.to_owned(),
            value,
            next: position + 2,
        })
    };

    if word.starts_with("--") {
        if let Some((name, rest)) = word.split_once('=') {
            if !wanted(name) {
                return None;
            }
            return Some(ParsedOption {
                name: name.to_owned(),
                value: rest.to_owned(),
                next: position + 1,
            });
        }
        if !wanted(word) {
            return None;
        }
        return separate(word);
    }

    let bytes = word.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'-' || !bytes[1].is_ascii_alphabetic() {
        return None;
    }
    let flags_end = 1 + bytes[1..]
        .iter()
        .take_while(|b| b.is_ascii_alphabetic())
        .count();
    let flags = &word[1..flags_end];
    let (idx, ch) = flags.char_indices().find(|(_, ch)| {
        let candidate = format!("-{ch}");
        wanted(&candidate)
    })?;
    let name = format!("-{ch}");
    let attached_start = idx + name.len();
    let attached = &word[attached_start..];
    if attached.is_empty() {
        separate(&name)
    } else {
        Some(ParsedOption {
            name,
            value: attached.to_owned(),
            next: position + 1,
        })
    }
}

fn collect_options(
    words: &[String],
    start: usize,
    wanted: &dyn Fn(&str) -> bool,
) -> Vec<ParsedOption> {
    let mut found = Vec::new();
    let mut position = start;
    while position < words.len() && words[position] != "--" {
        if let Some(matched) = parse_option(words, position, wanted) {
            position = matched.next;
            found.push(matched);
        } else {
            position += 1;
        }
    }
    found
}

fn from_file(source: String, path: &str, cwd: &Path) -> Vec<PublishedText> {
    if path == "-" {
        return Vec::new();
    }
    file_text(path, cwd)
        .map(|text| vec![PublishedText { source, text }])
        .unwrap_or_default()
}

fn git_texts(words: &[String], cwd: &Path) -> Option<Vec<PublishedText>> {
    let mut index = 0usize;
    while words.get(index).is_some_and(|w| w.starts_with('-')) {
        let step = if GIT_OPTIONS_WITH_VALUE.contains(&words[index].as_str()) {
            2
        } else {
            1
        };
        index += step;
    }
    let subcommand = words.get(index)?.as_str();
    if !MESSAGE_SUBCOMMANDS.contains(&subcommand) {
        return None;
    }
    let opts = collect_options(words, index + 1, &|name| {
        matches!(name, "-m" | "--message" | "-F" | "--file")
    });
    let mut out = Vec::new();
    for opt in opts {
        if opt.name == "-F" || opt.name == "--file" {
            out.extend(from_file(
                format!("git {subcommand} {} {}", opt.name, opt.value),
                &opt.value,
                cwd,
            ));
        } else {
            out.push(PublishedText {
                source: format!("git {subcommand} message"),
                text: opt.value,
            });
        }
    }
    Some(out)
}

fn gh_texts(words: &[String], cwd: &Path) -> Option<Vec<PublishedText>> {
    let group = words.first()?.as_str();
    if group == "api" {
        let opts = collect_options(words, 1, &|name| {
            matches!(name, "-f" | "-F" | "--field" | "--raw-field")
        });
        let mut out = Vec::new();
        for opt in opts {
            let Some((key, text)) = opt.value.split_once('=') else {
                continue;
            };
            if !GH_API_TEXT_FIELDS.contains(&key) {
                continue;
            }
            if (opt.name == "-F" || opt.name == "--field")
                && let Some(file_arg) = text.strip_prefix('@')
            {
                out.extend(from_file(
                    format!("gh api field {key} from {file_arg}"),
                    file_arg,
                    cwd,
                ));
            } else {
                out.push(PublishedText {
                    source: format!("gh api field {key}"),
                    text: text.to_owned(),
                });
            }
        }
        return Some(out);
    }
    if !GH_TEXT_GROUPS.contains(&group) {
        return None;
    }
    let opts = collect_options(words, 1, &|name| gh_text_option_kind(name).is_some());
    let mut out = Vec::new();
    for opt in opts {
        if gh_text_option_kind(&opt.name) == Some("file") {
            out.extend(from_file(
                format!("gh {group} {} {}", opt.name, opt.value),
                &opt.value,
                cwd,
            ));
        } else {
            out.push(PublishedText {
                source: format!("gh {group} {}", opt.name),
                text: opt.value,
            });
        }
    }
    Some(out)
}

fn published_by(heredoc: &Heredoc, publisher_words: &[String]) -> bool {
    if PUBLISHER_ON_LINE_RE
        .as_ref()
        .is_some_and(|re| re.is_match(&heredoc.opener))
    {
        return true;
    }
    let Some(target_re) = HEREDOC_TARGET_RE.as_ref() else {
        return false;
    };
    target_re
        .captures_iter(&heredoc.opener)
        .filter_map(|caps| caps.get(1).map(|m| m.as_str()))
        .map(|raw| raw.trim_matches(|c| c == '"' || c == '\''))
        .any(|target| {
            !target.is_empty() && publisher_words.iter().any(|word| word.contains(target))
        })
}

/// Extracts every message or heredoc body `command` would publish via `git` or `gh` under `cwd`.
#[must_use]
pub fn published_texts(command: &str, cwd: &Path) -> Vec<PublishedText> {
    let Some(split) = split_command(command) else {
        return Vec::new();
    };
    let mut publisher_words: Vec<String> = Vec::new();
    let mut texts: Vec<PublishedText> = Vec::new();
    for words in &split.words {
        let Some(start) = words.iter().position(|w| {
            !PREFIXES.contains(&w.as_str())
                && !ENV_ASSIGN_RE.as_ref().is_some_and(|re| re.is_match(w))
        }) else {
            continue;
        };
        let program = words[start].as_str();
        let rest = &words[start + 1..];
        let name = program.rsplit('/').next().unwrap_or(program);
        let found = match name {
            "git" => git_texts(rest, cwd),
            "gh" => gh_texts(rest, cwd),
            _ => None,
        };
        if let Some(items) = found {
            publisher_words.extend(rest.iter().cloned());
            texts.extend(items);
        }
    }

    if !publisher_words.is_empty() {
        for heredoc in heredocs(command) {
            if published_by(&heredoc, &publisher_words) {
                texts.push(PublishedText {
                    source: "heredoc".to_owned(),
                    text: heredoc.body,
                });
            }
        }
    }

    texts
        .into_iter()
        .filter(|item| !item.text.trim_start().starts_with("$("))
        .collect()
}
