//! Rejoins wrapped prose inside line comments and `*`-led block comments.

use crate::examples::dewrap::lines::{
    CODE_INDENT, Fences, IndentedCode, Rejoined, indent_columns, is_fence_marker, is_structural,
    list_item_prefix_len, looks_like_code, starts_entry,
};
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

static TAG_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^@[\p{L}\p{N}_]").ok());
static SEPARATOR_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[-=*_#]{3,}$").ok());
static CLOUD_CONFIG_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^#cloud-config\b").ok());
static SCRIPT_METADATA_FENCE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^#\s*///").ok());
static DIRECTIVE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[A-Z][A-Z0-9_]+\s+(?:-{1,2}\S|\$)").ok());
static BLOCK_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(\s*)(/\*\*?)(?:\s+(\S.*))?$").ok());
static BLOCK_CLOSE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^\s*\*/\s*$").ok());
static STAR_LINE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(\s*)\*(\s?)(.*)$").ok());

struct StarLine {
    indent: String,
    content: String,
    raw: String,
}

fn starred(indent: &str, content: &str) -> String {
    if content.is_empty() {
        format!("{indent}*")
    } else {
        format!("{indent}* {content}")
    }
}

fn is_tag(s: &str) -> bool {
    TAG_RE.as_ref().is_some_and(|re| re.is_match(s))
}

fn is_separator(s: &str) -> bool {
    SEPARATOR_RE.as_ref().is_some_and(|re| re.is_match(s))
}

fn ends_run(content: &str) -> bool {
    is_structural(content)
        || is_separator(content)
        || is_tag(content)
        || starts_entry(content)
        || is_fence_marker(content)
        || looks_like_code(content)
}

fn rejoin_body(body: &[StarLine]) -> (Vec<String>, usize) {
    let mut lines = Vec::new();
    let mut changed = 0usize;
    let mut fences = Fences::default();
    let mut code = IndentedCode::default();
    let mut example = false;
    let mut index = 0usize;

    while index < body.len() {
        let item = &body[index];
        index += 1;
        if item.content.starts_with("@example") {
            example = true;
        } else if example && is_tag(&item.content) {
            example = false;
        }

        if example {
            lines.push(starred(&item.indent, &item.raw));
        } else if fences.step(&item.content) {
            code.feed(&item.content, indent_columns(&item.raw));
            lines.push(starred(&item.indent, &item.content));
        } else if fences.inside() || is_structural(&item.content) || is_separator(&item.content) {
            if !fences.inside() {
                code.feed(&item.content, indent_columns(&item.raw));
            }
            lines.push(starred(&item.indent, &item.content));
        } else if code.feed(&item.content, indent_columns(&item.raw))
            || looks_like_code(&item.content)
        {
            lines.push(starred(&item.indent, &item.raw));
        } else {
            let mut block = vec![item.content.as_str()];
            while let Some(next) = body.get(index) {
                if next.indent != item.indent || ends_run(&next.content) {
                    break;
                }
                block.push(&next.content);
                index += 1;
            }
            changed += block.len() - 1;
            if block.len() > 1 {
                lines.push(starred(&item.indent, &block.join(" ")));
            } else {
                lines.push(starred(&item.indent, &item.content));
            }
        }
    }

    (lines, changed)
}

fn block_body(lines: &[&str], start: usize) -> Option<(Vec<StarLine>, usize)> {
    let star_re = STAR_LINE_RE.as_ref()?;
    let close_re = BLOCK_CLOSE_RE.as_ref()?;
    let mut body = Vec::new();
    for (index, &line) in lines.iter().enumerate().skip(start) {
        if close_re.is_match(line) {
            return Some((body, index));
        }
        let caps = star_re.captures(line)?;
        let indent = caps.get(1).map_or("", |m| m.as_str()).to_owned();
        let text = caps.get(3).map_or("", |m| m.as_str());
        body.push(StarLine {
            indent,
            content: text.trim().to_owned(),
            raw: text.trim_end().to_owned(),
        });
    }
    None
}

/// Joins wrapped prose inside C/JS/Rust `*`-led multi-line block comments, skipping lines in `verbatim`.
#[must_use]
pub fn rejoin_block_comments(text: &str, verbatim: &BTreeSet<usize>) -> Rejoined {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut output = Vec::new();
    let mut changed = 0usize;
    let mut index = 0usize;

    while index < lines.len() {
        let line = lines[index];
        let open = BLOCK_OPEN_RE.as_ref().and_then(|re| re.captures(line));
        let parsed_block = if open.is_none() || line.contains("*/") || verbatim.contains(&index) {
            None
        } else {
            block_body(&lines, index + 1)
        };
        let (Some(caps), Some((body, close))) = (open, parsed_block) else {
            output.push(line.to_owned());
            index += 1;
            continue;
        };

        let indent = caps.get(1).map_or("", |m| m.as_str());
        let marker = caps.get(2).map_or("", |m| m.as_str());
        let first = caps.get(3).map_or("", |m| m.as_str());
        let opening = first.trim();
        if opening.is_empty() {
            let (merged_lines, merged_changed) = rejoin_body(&body);
            output.push(line.to_owned());
            output.extend(merged_lines);
            changed += merged_changed;
        } else {
            let star_indent = body
                .first()
                .map_or_else(|| format!("{indent} "), |b| b.indent.clone());
            let mut full = Vec::with_capacity(body.len() + 1);
            full.push(StarLine {
                indent: star_indent,
                content: opening.to_owned(),
                raw: opening.to_owned(),
            });
            full.extend(body);
            let (merged_lines, merged_changed) = rejoin_body(&full);
            let head = merged_lines.first().map_or("", String::as_str);
            let content = STAR_LINE_RE
                .as_ref()
                .and_then(|re| re.captures(head))
                .and_then(|c| c.get(3))
                .map_or(head, |m| m.as_str());
            if content.is_empty() {
                output.push(format!("{indent}{marker}"));
            } else {
                output.push(format!("{indent}{marker} {content}"));
            }
            for rest in merged_lines.into_iter().skip(1) {
                output.push(rest);
            }
            changed += merged_changed + 1;
        }
        output.push(lines[close].to_owned());
        index = close + 1;
    }

    Rejoined {
        text: output.join("\n"),
        changed,
    }
}

struct ParsedComment {
    indent: String,
    space: String,
    content: String,
    words: String,
    extra: String,
}

fn split_marker(content: &str, prefix: &str, space: &str) -> (String, String) {
    let trimmed = content.trim();
    if prefix == "#" || !space.is_empty() {
        return (trimmed.to_owned(), String::new());
    }
    if prefix == "//" && trimmed.starts_with('!') {
        return (trimmed[1..].trim_start().to_owned(), "!".to_owned());
    }
    let Some(repeated) = prefix.chars().last() else {
        return (trimmed.to_owned(), String::new());
    };
    let count = trimmed.chars().take_while(|&c| c == repeated).count();
    if count == 0 {
        (trimmed.to_owned(), String::new())
    } else {
        let byte_len = count * repeated.len_utf8();
        (
            trimmed[byte_len..].trim_start().to_owned(),
            repeated.to_string().repeat(count),
        )
    }
}

fn is_indented_code(comment: &ParsedComment) -> bool {
    if comment.space == "\t" {
        return true;
    }
    let mut rest = comment
        .content
        .get(comment.extra.len()..)
        .unwrap_or(&comment.content);
    if !comment.extra.is_empty()
        && let Some(after) = rest.strip_prefix(' ')
    {
        rest = after;
    }
    !rest.trim().is_empty() && indent_columns(rest) >= CODE_INDENT
}

fn regex_escape(lit: &str) -> String {
    let mut out = String::with_capacity(lit.len() * 2);
    for ch in lit.chars() {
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

/// Joins wrapped prose inside single-line comment runs prefixed with `prefix`, skipping `verbatim`.
#[must_use]
pub fn rejoin_line_comments(text: &str, prefix: &str, verbatim: &BTreeSet<usize>) -> Rejoined {
    let Ok(pattern) = Regex::new(&format!(r"^(\s*){}(\s?)(.*)$", regex_escape(prefix))) else {
        return Rejoined {
            text: text.to_owned(),
            changed: 0,
        };
    };
    let lines: Vec<&str> = text.split('\n').collect();
    let mut output = Vec::new();
    let mut changed = 0usize;
    let mut metadata = false;
    let mut fences = Fences::default();

    let parse = |line: &str| -> Option<ParsedComment> {
        let caps = pattern.captures(line)?;
        let indent = caps.get(1).map_or("", |m| m.as_str()).to_owned();
        let space = caps.get(2).map_or("", |m| m.as_str()).to_owned();
        let content = caps.get(3).map_or("", |m| m.as_str()).to_owned();
        let (words, extra) = split_marker(&content, prefix, &space);
        Some(ParsedComment {
            indent,
            space,
            content,
            words,
            extra,
        })
    };

    let is_special = |trimmed: &str| {
        trimmed.starts_with("#!")
            || CLOUD_CONFIG_RE
                .as_ref()
                .is_some_and(|re| re.is_match(trimmed))
            || SCRIPT_METADATA_FENCE_RE
                .as_ref()
                .is_some_and(|re| re.is_match(trimmed))
    };
    let is_directive =
        |words: &str| prefix == "#" && DIRECTIVE_RE.as_ref().is_some_and(|re| re.is_match(words));

    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        let stripped = line.trim();
        if !verbatim.contains(&index)
            && SCRIPT_METADATA_FENCE_RE
                .as_ref()
                .is_some_and(|re| re.is_match(stripped))
        {
            metadata = !metadata;
            output.push(line.to_owned());
            index += 1;
            continue;
        }
        let comment = if verbatim.contains(&index)
            || metadata
            || stripped.starts_with("#!")
            || CLOUD_CONFIG_RE
                .as_ref()
                .is_some_and(|re| re.is_match(stripped))
        {
            None
        } else {
            parse(line)
        };

        let Some(first) = comment else {
            output.push(line.to_owned());
            index += 1;
            continue;
        };
        if fences.step(&first.words) || fences.inside() {
            output.push(line.to_owned());
            index += 1;
            continue;
        }
        if is_indented_code(&first)
            || looks_like_code(&first.words)
            || is_structural(&first.words)
            || is_tag(&first.words)
            || is_separator(&first.words)
            || list_item_prefix_len(&first.content).is_some()
            || is_directive(&first.words)
        {
            output.push(line.to_owned());
            index += 1;
            continue;
        }

        let mut block = vec![first.words.clone()];
        loop {
            let next_idx = index + block.len();
            let Some(&next_line) = lines.get(next_idx) else {
                break;
            };
            if verbatim.contains(&next_idx) || is_special(next_line.trim()) {
                break;
            }
            let Some(next) = parse(next_line) else {
                break;
            };
            if next.indent != first.indent || next.extra != first.extra {
                break;
            }
            let ends = is_indented_code(&next)
                || looks_like_code(&next.words)
                || is_structural(&next.words)
                || is_tag(&next.words)
                || is_separator(&next.words)
                || starts_entry(&next.words)
                || is_fence_marker(&next.words)
                || is_directive(&next.words);
            if ends {
                break;
            }
            block.push(next.words);
        }
        if block.len() > 1 {
            output.push(format!(
                "{}{prefix}{} {}",
                first.indent,
                first.extra,
                block.join(" ")
            ));
            changed += block.len() - 1;
            index += block.len();
        } else {
            output.push(line.to_owned());
            index += 1;
        }
    }

    Rejoined {
        text: output.join("\n"),
        changed,
    }
}
