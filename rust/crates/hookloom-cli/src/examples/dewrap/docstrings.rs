//! Rejoins hard-wrapped prose inside Python module, class, and function docstrings.

use crate::examples::dewrap::lines::{
    Fences, IndentedCode, Rejoined, indent_columns, is_fence_marker, is_structural,
    looks_like_code, starts_entry,
};
use regex::Regex;
use std::sync::LazyLock;

static DOCTEST_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*(?:>>>|\.\.\.)").ok());
static OPENER_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"^(\s*)([rRbBuU]{0,2})("""|''')(.*)$"#).ok());

enum Item<'a> {
    Blank,
    Line {
        indent: &'a str,
        content: &'a str,
        raw: &'a str,
    },
}

enum Output {
    Blank,
    Text { indent: String, text: String },
    AsIs { raw: String },
}

/// Returns `true` when `previous` (last non-empty line above the docstring) permits a Python docstring.
#[must_use]
pub fn is_docstring_position(previous: Option<&str>) -> bool {
    let Some(prev) = previous else {
        return true;
    };
    let trimmed = prev.trim_end();
    trimmed.ends_with(':') || trimmed.trim_start().starts_with('#')
}

fn stands_alone(raw: &str) -> bool {
    let text = raw.trim();
    DOCTEST_RE.as_ref().is_some_and(|re| re.is_match(raw))
        || looks_like_code(text)
        || is_fence_marker(raw)
        || starts_entry(text)
        || is_structural(text)
}

fn merge(items: &[Item<'_>], base: usize) -> Vec<Output> {
    let mut output = Vec::new();
    let mut run: Option<(String, Vec<String>)> = None;
    let flush = |run: &mut Option<(String, Vec<String>)>, output: &mut Vec<Output>| {
        if let Some((indent, words)) = run.take() {
            output.push(Output::Text {
                indent,
                text: words.join(" "),
            });
        }
    };

    let mut fences = Fences::default();
    let mut code = IndentedCode::default();
    for item in items {
        match item {
            Item::Blank => {
                code.feed("", 0);
                flush(&mut run, &mut output);
                output.push(Output::Blank);
            }
            Item::Line {
                indent,
                content,
                raw,
            } => {
                let columns = indent_columns(raw).saturating_sub(base);
                let marker = fences.step(raw);
                if marker {
                    code.feed(content, columns);
                }
                if marker || fences.inside() || code.feed(content, columns) || stands_alone(raw) {
                    flush(&mut run, &mut output);
                    output.push(Output::AsIs {
                        raw: (*raw).to_owned(),
                    });
                } else if let Some((run_indent, words)) = &mut run
                    && run_indent == indent
                {
                    words.push((*content).to_owned());
                } else {
                    flush(&mut run, &mut output);
                    run = Some(((*indent).to_owned(), vec![(*content).to_owned()]));
                }
            }
        }
    }
    flush(&mut run, &mut output);
    output
}

fn render(item: &Output) -> String {
    match item {
        Output::Blank => String::new(),
        Output::AsIs { raw } => raw.clone(),
        Output::Text { indent, text } => format!("{indent}{text}"),
    }
}

fn indent_of(line: &str) -> &str {
    let ws = line.len() - line.trim_start().len();
    &line[..ws]
}

fn rewrite(
    indent: &str,
    prefix: &str,
    quote: &str,
    trailing: &str,
    inside: &[&str],
    closing: &str,
) -> Vec<String> {
    let quote_pos = closing.find(quote).unwrap_or(0);
    let before = &closing[..quote_pos];
    let closing_indent = indent_of(closing);
    let opener_text = !trailing.trim().is_empty();
    let closer_text = !before.trim().is_empty();

    let items: Vec<Item<'_>> = inside
        .iter()
        .map(|&raw| {
            if raw.trim().is_empty() {
                Item::Blank
            } else {
                Item::Line {
                    indent: indent_of(raw),
                    content: raw.trim(),
                    raw,
                }
            }
        })
        .collect();
    let mut body = merge(&items, indent_columns(indent));
    let start = format!("{indent}{prefix}{quote}");
    if opener_text && closer_text && body.is_empty() {
        return vec![format!(
            "{start}{} {}{quote}",
            trailing.trim_end(),
            before.trim()
        )];
    }

    let mut output = Vec::new();
    match body.first() {
        Some(Output::Text {
            indent: first_indent,
            ..
        }) if opener_text && first_indent == indent => {
            if let Output::Text { text, .. } = body.remove(0) {
                output.push(format!("{start}{} {text}", trailing.trim_end()));
            }
        }
        _ => {
            if opener_text {
                output.push(format!("{start}{}", trailing.trim_end()));
            } else {
                output.push(start);
            }
        }
    }

    if closer_text
        && matches!(
            body.last(),
            Some(Output::Text {
                indent: last_indent,
                ..
            }) if last_indent == closing_indent
        )
        && let Some(Output::Text { text, .. }) = body.pop()
    {
        for item in &body {
            output.push(render(item));
        }
        output.push(format!("{closing_indent}{text} {}{quote}", before.trim()));
        return output;
    }

    for item in &body {
        output.push(render(item));
    }
    let tail = if closer_text { before.trim() } else { "" };
    output.push(format!("{closing_indent}{tail}{quote}"));
    output
}

/// Joins wrapped prose inside Python docstrings.
#[must_use]
pub fn rejoin_docstrings(text: &str) -> Rejoined {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut output = Vec::new();
    let mut changed = 0usize;
    let mut index = 0usize;

    while index < lines.len() {
        let line = lines[index];
        let opener = OPENER_RE.as_ref().and_then(|re| re.captures(line));
        let close_opt = if let Some(ref caps) = opener {
            let quote = caps.get(3).map_or("", |m| m.as_str());
            let trailing = caps.get(4).map_or("", |m| m.as_str());
            let prev = lines[..index]
                .iter()
                .rev()
                .find(|l| !l.trim().is_empty())
                .copied();
            if !trailing.trim_end().ends_with(quote) && is_docstring_position(prev) {
                lines
                    .iter()
                    .enumerate()
                    .skip(index + 1)
                    .find(|(_, cand)| cand.contains(quote))
                    .map(|(i, _)| i)
            } else {
                None
            }
        } else {
            None
        };

        let (Some(caps), Some(close)) = (opener, close_opt) else {
            output.push(line.to_owned());
            index += 1;
            continue;
        };

        let indent = caps.get(1).map_or("", |m| m.as_str());
        let prefix = caps.get(2).map_or("", |m| m.as_str());
        let quote = caps.get(3).map_or("", |m| m.as_str());
        let trailing = caps.get(4).map_or("", |m| m.as_str());
        let rewritten = rewrite(
            indent,
            prefix,
            quote,
            trailing,
            &lines[index + 1..close],
            lines[close],
        );
        let consumed = close - index + 1;
        changed += consumed.saturating_sub(rewritten.len());
        output.extend(rewritten);
        index = close + 1;
    }

    Rejoined {
        text: output.join("\n"),
        changed,
    }
}
