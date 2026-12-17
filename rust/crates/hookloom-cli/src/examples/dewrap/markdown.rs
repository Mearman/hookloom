//! Rejoins hard-wrapped Markdown or plain-text paragraphs while preserving structure.

use crate::examples::dewrap::lines::{
    Fences, IndentedCode, Rejoined, entry_prefix_len, hard_break_suffix, indent_columns,
    is_fence_marker, is_structural, starts_entry,
};
use regex::Regex;
use std::sync::LazyLock;

static RAW_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*<(pre|script|style|textarea)\b").ok());
static RAW_CLOSE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)</(pre|script|style|textarea)\s*>").ok());

fn frontmatter_lines(lines: &[&str]) -> usize {
    if lines.first().is_none_or(|l| l.trim() != "---") {
        return 0;
    }
    match lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| l.trim() == "---")
    {
        Some((idx, _)) => idx + 1,
        None => lines.len(),
    }
}

fn joined(block: &[&str]) -> String {
    let first = block.first().copied().unwrap_or("");
    let marker_len = entry_prefix_len(first);
    let prefix = match marker_len {
        Some(len) => &first[..len],
        None => {
            let ws_len = first.len() - first.trim_start().len();
            &first[..ws_len]
        }
    };
    let head = match marker_len {
        Some(len) => first[len..].trim(),
        None => first.trim(),
    };
    let mut parts: Vec<&str> = Vec::with_capacity(block.len());
    if !head.is_empty() {
        parts.push(head);
    }
    for &line in &block[1..] {
        let t = line.trim();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    let last = block.last().copied().unwrap_or("");
    let hard_break = hard_break_suffix(last);
    format!("{prefix}{}{hard_break}", parts.join(" "))
}

/// Joins wrapped prose lines in Markdown / plain text outside structural blocks and fences.
#[must_use]
pub fn rejoin_markdown(text: &str) -> Rejoined {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut index = frontmatter_lines(&lines);
    let mut output: Vec<String> = lines[..index].iter().map(|&s| s.to_owned()).collect();
    let mut changed = 0usize;
    let mut fences = Fences::default();
    let mut code = IndentedCode::default();
    let mut raw = false;

    while index < lines.len() {
        let line = lines[index];
        index += 1;
        if raw {
            output.push(line.to_owned());
            raw = !RAW_CLOSE_RE.as_ref().is_some_and(|re| re.is_match(line));
        } else if RAW_OPEN_RE.as_ref().is_some_and(|re| re.is_match(line))
            && !RAW_CLOSE_RE.as_ref().is_some_and(|re| re.is_match(line))
        {
            raw = true;
            output.push(line.to_owned());
        } else if fences.step(line) {
            code.feed(line.trim(), indent_columns(line));
            output.push(line.to_owned());
        } else if fences.inside()
            || code.feed(line.trim(), indent_columns(line))
            || is_structural(line)
        {
            output.push(line.to_owned());
        } else {
            let mut block = vec![line];
            while index < lines.len()
                && hard_break_suffix(block.last().copied().unwrap_or("")).is_empty()
            {
                let next = lines[index];
                if is_fence_marker(next) || is_structural(next) || starts_entry(next) {
                    break;
                }
                block.push(next);
                index += 1;
            }
            if block.len() > 1 {
                changed += block.len() - 1;
                output.push(joined(&block));
            } else {
                output.push(line.to_owned());
            }
        }
    }

    Rejoined {
        text: output.join("\n"),
        changed,
    }
}
