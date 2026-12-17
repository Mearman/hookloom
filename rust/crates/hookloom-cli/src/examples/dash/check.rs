//! Em-dash and spaced double-hyphen detection across prose, markup, and source comments.

use crate::examples::dash::syntax::{PYTHON, Syntax, by_extension, by_interpreter, by_name};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

/// Unicode em-dash (`U+2014`), constructed from scalar codepoint so source files stay clean.
pub const EM_DASH: char = '\u{2014}';

const PROSE_EXTENSIONS: &[&str] = &[
    ".md",
    ".markdown",
    ".mdx",
    ".mdc",
    ".txt",
    ".rst",
    ".adoc",
    ".asciidoc",
    ".org",
    ".tex",
    ".textile",
    ".wiki",
];

const PROSE_NAMES: &[&str] = &[
    "README",
    "LICENSE",
    "LICENCE",
    "NOTICE",
    "AUTHORS",
    "CONTRIBUTORS",
    "CHANGELOG",
    "CHANGES",
    "HISTORY",
    "COPYING",
    "TODO",
    "COMMIT_EDITMSG",
    "MERGE_MSG",
    "TAG_EDITMSG",
    "SQUASH_MSG",
    "EDIT_DESCRIPTION",
];

const MARKUP_EXTENSIONS: &[&str] = &[
    ".html", ".htm", ".xhtml", ".xml", ".svg", ".vue", ".svelte", ".astro", ".xsl", ".xslt",
    ".plist",
];

const TEMPLATE_EXTENSIONS: &[&str] = &[
    ".tpl",
    ".j2",
    ".jinja",
    ".jinja2",
    ".mustache",
    ".hbs",
    ".ejs",
    ".tmpl",
    ".erb",
    ".liquid",
];

const PYTHON_EXTENSIONS: &[&str] = &[".py", ".pyi", ".pyw"];

/// Banned dash pattern variant matched on a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Pattern {
    /// Literal Unicode em-dash character (`U+2014`).
    #[serde(rename = "em-dash")]
    EmDash,
    /// Two ASCII hyphens bounded by whitespace on both sides.
    #[serde(rename = "spaced double hyphen")]
    SpacedDoubleHyphen,
}

impl Pattern {
    /// Canonical human label (`"em-dash"` / `"spaced double hyphen"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EmDash => "em-dash",
            Self::SpacedDoubleHyphen => "spaced double hyphen",
        }
    }
}

/// One banned punctuation occurrence reported by [`check_prose`] or [`check_file`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Finding {
    /// 1-based physical line number inside the inspected file or fragment.
    pub line: usize,
    /// Trimmed text of the offending line.
    pub text: String,
    /// Matched punctuation pattern.
    pub what: Pattern,
}

#[derive(Debug, Clone)]
struct Segment {
    line: usize,
    text: String,
}

static FENCE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*(?:`{3,}|~{3,})").ok());
static CHAR_LIT_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"\A'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])'").ok()
});
static HTML_COMMENT_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?s)<!--(.*?)-->").ok());
static ANY_TAG_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"<[^>]*>").ok());
static RAW_TAG_OPEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)<(script|style|pre|code|textarea)\b").ok());
static HASH_COMMENT_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"#[^\n]*").ok());
static DOCSTRING_PREFIX_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*[rRbBuUfF]{0,2}$").ok());
static DOCSTRING_AFTER_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*(?:#.*)?$").ok());
static TRAILING_BACKSLASH_NL_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\\\r?\n$").ok());
static INTERPRETER_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^#!\s*(?:/usr/bin/env\s+(?:-\S+\s+)*)?(\S+)").ok());

/// Strips inline code spans (`+)(?:(?!\1).)+?\1 on one line (never crossing newline).
fn without_inline_code(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let mut run = 1usize;
            while i + run < bytes.len() && bytes[i + run] == b'`' {
                run += 1;
            }
            let mut matched_end = None;
            for k in (1..=run).rev() {
                let needle = &line[i..i + k];
                let body_start = i + k;
                if body_start < bytes.len() && !line[body_start..].starts_with(needle) {
                    // Advance past first non-matching character inside body (`+` quantifier)
                    let step = line[body_start..].chars().next().map_or(1, char::len_utf8);
                    let mut j = body_start + step;
                    while j + k <= bytes.len() {
                        if line[j..].starts_with(needle) {
                            matched_end = Some(j + k);
                            break;
                        }
                        let ch_step = line[j..].chars().next().map_or(1, char::len_utf8);
                        j += ch_step;
                    }
                    if matched_end.is_some() {
                        break;
                    }
                }
            }
            if let Some(end) = matched_end {
                i = end;
            } else {
                out.push('`');
                i += 1;
            }
        } else if let Some(ch) = line[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn count_spaced_double_hyphens(line: &str) -> usize {
    let stripped = without_inline_code(line);
    let bytes = stripped.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i + 2 < bytes.len() {
        if bytes[i] == b'-'
            && bytes[i + 1] == b'-'
            && let Some(prev) = stripped[..i].chars().next_back()
            && let Some(next) = stripped[i + 2..].chars().next()
            && prev.is_whitespace()
            && next.is_whitespace()
        {
            count += 1;
            i += 2;
        } else if let Some(ch) = stripped[i..].chars().next() {
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    count
}

fn found(count: usize, line: usize, text: &str, what: Pattern) -> Vec<Finding> {
    let trimmed = text.trim().to_owned();
    (0..count)
        .map(|_| Finding {
            line,
            text: trimmed.clone(),
            what,
        })
        .collect()
}

fn hyphens(seg: &Segment) -> Vec<Finding> {
    found(
        count_spaced_double_hyphens(&seg.text),
        seg.line,
        &seg.text,
        Pattern::SpacedDoubleHyphen,
    )
}

fn em_dashes(seg: &Segment, skip_inline_code: bool) -> Vec<Finding> {
    let source = if skip_inline_code {
        without_inline_code(&seg.text)
    } else {
        seg.text.clone()
    };
    let count = source.matches(EM_DASH).count();
    found(count, seg.line, &seg.text, Pattern::EmDash)
}

fn numbered(text: &str, first: usize) -> Vec<Segment> {
    text.split('\n')
        .enumerate()
        .map(|(offset, raw)| Segment {
            line: first + offset,
            text: raw.strip_suffix('\r').unwrap_or(raw).to_owned(),
        })
        .collect()
}

/// Checks prose lines for em-dashes and spaced double hyphens outside code blocks and inline code.
#[must_use]
pub fn check_prose(text: &str) -> Vec<Finding> {
    let mut fenced = false;
    let mut out = Vec::new();
    for seg in numbered(text, 1) {
        if FENCE_RE.as_ref().is_some_and(|re| re.is_match(&seg.text)) {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            out.extend(em_dashes(&seg, true));
            out.extend(hyphens(&seg));
        }
    }
    out
}

fn line_at(text: &str, byte_offset: usize) -> usize {
    text[..byte_offset].bytes().filter(|&b| b == b'\n').count() + 1
}

fn skip_string(text: &str, start: usize, quote: &str, syntax: &Syntax) -> usize {
    let closer = if quote == "[[" { "]]" } else { quote };
    let escapes = syntax
        .strings
        .iter()
        .find(|(q, _)| *q == quote)
        .is_some_and(|(_, esc)| *esc);
    let multiline = syntax.multiline.contains(&quote);

    let mut pos = start + quote.len();
    while pos < text.len() {
        if escapes && text.as_bytes()[pos] == b'\\' {
            let next_len = text[pos + 1..].chars().next().map_or(0, char::len_utf8);
            pos = (pos + 1 + next_len).min(text.len());
            continue;
        }
        if text[pos..].starts_with(closer) {
            return pos + closer.len();
        }
        if text.as_bytes()[pos] == b'\n' && !multiline {
            return pos;
        }
        let step = text[pos..].chars().next().map_or(1, char::len_utf8);
        pos += step;
    }
    text.len()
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

struct Lexed {
    comments: Vec<Segment>,
    strings: Vec<(usize, usize)>,
}

fn lex(text: &str, syntax: &Syntax) -> Lexed {
    let mut openers: Vec<&str> = Vec::new();
    for (q, _) in syntax.strings {
        openers.push(q);
    }
    for (open, _) in syntax.block_comments {
        openers.push(open);
    }
    for lc in syntax.line_comments {
        openers.push(lc);
    }
    openers.sort_by_key(|o| std::cmp::Reverse(o.len()));
    if openers.is_empty() {
        return Lexed {
            comments: Vec::new(),
            strings: Vec::new(),
        };
    }

    let alt: Vec<String> = openers.iter().map(|o| regex_escape(o)).collect();
    let Ok(opening) = Regex::new(&alt.join("|")) else {
        return Lexed {
            comments: Vec::new(),
            strings: Vec::new(),
        };
    };

    let mut comments = Vec::new();
    let mut strings = Vec::new();
    let mut position = 0usize;

    while let Some(m) = opening.find_at(text, position) {
        let start = m.start();
        let step_char = text[start..].chars().next().map_or(1, char::len_utf8);
        position = start + step_char;
        for &opener in &openers {
            if !text[start..].starts_with(opener) {
                continue;
            }
            if let Some((_, closer)) = syntax.block_comments.iter().find(|(o, _)| *o == opener) {
                let body_start = start + opener.len();
                let end = text[body_start..]
                    .find(closer)
                    .map_or(text.len(), |rel| body_start + rel);
                comments.extend(numbered(&text[body_start..end], line_at(text, start)));
                position = (end + closer.len()).min(text.len());
            } else if syntax.line_comments.contains(&opener) {
                if syntax.comment_needs_space
                    && start > 0
                    && !text[..start]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_whitespace)
                {
                    continue;
                }
                let body_start = start + opener.len();
                let end = text[start..]
                    .find('\n')
                    .map_or(text.len(), |rel| start + rel);
                if body_start <= end {
                    comments.extend(numbered(&text[body_start..end], line_at(text, start)));
                }
                position = end;
            } else if opener == "'" && syntax.character_literals {
                if let Some(lit) = CHAR_LIT_RE.as_ref().and_then(|re| re.find(&text[start..])) {
                    position = start + lit.end();
                } else {
                    position = start + step_char;
                }
            } else {
                position = skip_string(text, start, opener, syntax);
                strings.push((start, position));
            }
            break;
        }
    }

    Lexed { comments, strings }
}

fn docstrings(text: &str, strings: &[(usize, usize)]) -> Vec<Segment> {
    let mut out = Vec::new();
    for &(start, end) in strings {
        let line_start = text[..start].rfind('\n').map_or(0, |pos| pos + 1);
        let mut before = text[..start].to_owned();
        for &(from, to) in strings.iter().rev() {
            if to <= start {
                before.replace_range(from..to, "");
            }
        }
        let code = HASH_COMMENT_RE.as_ref().map_or_else(
            || before.clone(),
            |re| re.replace_all(&before, "").into_owned(),
        );
        let opens = code
            .chars()
            .filter(|c| matches!(c, '(' | '[' | '{'))
            .count();
        let closes = code
            .chars()
            .filter(|c| matches!(c, ')' | ']' | '}'))
            .count();
        let depth = isize::try_from(opens).unwrap_or(0) - isize::try_from(closes).unwrap_or(0);

        let prefix = &text[line_start..start];
        let after = text[end..].split('\n').next().unwrap_or("");
        let whole = DOCSTRING_PREFIX_RE
            .as_ref()
            .is_some_and(|re| re.is_match(prefix))
            && depth == 0
            && DOCSTRING_AFTER_RE
                .as_ref()
                .is_some_and(|re| re.is_match(after))
            && !TRAILING_BACKSLASH_NL_RE
                .as_ref()
                .is_some_and(|re| re.is_match(&text[..line_start]));
        if whole {
            out.extend(numbered(&text[start..end], line_at(text, start)));
        }
    }
    out
}

fn blank_preserving_newlines(slice: &str) -> String {
    slice
        .chars()
        .map(|ch| if ch == '\n' { '\n' } else { ' ' })
        .collect()
}

fn blank_by_regex(text: &str, re: &Regex) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for m in re.find_iter(text) {
        out.push_str(&text[last..m.start()]);
        out.push_str(&blank_preserving_newlines(m.as_str()));
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

fn blank_raw_tags(text: &str) -> String {
    let Some(open_re) = RAW_TAG_OPEN_RE.as_ref() else {
        return text.to_owned();
    };
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    while let Some(caps) = open_re.captures(&text[pos..]) {
        let Some(whole_open) = caps.get(0) else {
            break;
        };
        let Some(tag_match) = caps.get(1) else {
            break;
        };
        let open_start = pos + whole_open.start();
        let search_from = pos + whole_open.end();
        let close_pat = format!(r"(?i)</{}\s*>", regex_escape(tag_match.as_str()));
        if let Ok(close_re) = Regex::new(&close_pat)
            && let Some(close_m) = close_re.find(&text[search_from..])
        {
            let span_end = search_from + close_m.end();
            out.push_str(&text[pos..open_start]);
            out.push_str(&blank_preserving_newlines(&text[open_start..span_end]));
            pos = span_end;
        } else {
            out.push_str(&text[pos..search_from]);
            pos = search_from;
        }
    }
    out.push_str(&text[pos..]);
    out
}

fn check_markup(text: &str) -> Vec<Finding> {
    let mut comments = Vec::new();
    if let Some(re) = HTML_COMMENT_RE.as_ref() {
        for caps in re.captures_iter(text) {
            if let (Some(whole), Some(body)) = (caps.get(0), caps.get(1)) {
                comments.extend(numbered(
                    body.as_str(),
                    line_at(text, whole.start() + "<!--".len()),
                ));
            }
        }
    }

    let step1 = HTML_COMMENT_RE
        .as_ref()
        .map_or_else(|| text.to_owned(), |re| blank_by_regex(text, re));
    let step2 = blank_raw_tags(&step1);
    let visible = ANY_TAG_RE
        .as_ref()
        .map_or(step2.clone(), |re| blank_by_regex(&step2, re));

    let mut segments = comments;
    segments.extend(numbered(&visible, 1));

    let mut out = Vec::new();
    for seg in &segments {
        out.extend(em_dashes(seg, true));
    }
    for seg in &segments {
        out.extend(hyphens(seg));
    }
    out
}

enum Kind {
    Prose,
    Markup,
    Python,
    Other,
    Code(&'static Syntax),
}

fn file_extension(name: &str) -> String {
    match name.rfind('.') {
        Some(idx) if idx > 0 => name[idx..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn kind_of(path: &str, text: &str) -> Kind {
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path);
    let mut extension = file_extension(name);
    if TEMPLATE_EXTENSIONS.contains(&extension.as_str()) {
        let stripped = &name[..name.len() - extension.len()];
        let inner = file_extension(stripped);
        if !inner.is_empty() {
            extension = inner;
        }
    }
    if extension.is_empty() && name.starts_with('.') {
        extension = name.to_ascii_lowercase();
    }
    if PROSE_EXTENSIONS.contains(&extension.as_str())
        || PROSE_NAMES.contains(&name.to_ascii_uppercase().as_str())
    {
        return Kind::Prose;
    }
    if MARKUP_EXTENSIONS.contains(&extension.as_str()) {
        return Kind::Markup;
    }
    if PYTHON_EXTENSIONS.contains(&extension.as_str()) {
        return Kind::Python;
    }
    if let Some(syntax) = by_extension(&extension).or_else(|| by_name(name)) {
        return Kind::Code(syntax);
    }
    let Some(interp) = INTERPRETER_RE
        .as_ref()
        .and_then(|re| re.captures(text))
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().rsplit('/').next())
    else {
        return Kind::Other;
    };
    if interp.starts_with("python") {
        return Kind::Python;
    }
    by_interpreter(interp).map_or(Kind::Other, Kind::Code)
}

/// Checks full `text` according to file `path` extension, basename, or `#!` shebang rules.
#[must_use]
pub fn check_file(path: &str, text: &str) -> Vec<Finding> {
    match kind_of(path, text) {
        Kind::Prose => check_prose(text),
        Kind::Markup => check_markup(text),
        Kind::Other => numbered(text, 1)
            .iter()
            .flat_map(|seg| em_dashes(seg, false))
            .collect(),
        Kind::Python => {
            let everywhere: Vec<Finding> = numbered(text, 1)
                .iter()
                .flat_map(|seg| em_dashes(seg, false))
                .collect();
            let lexed = lex(text, &PYTHON);
            let mut commented = lexed.comments;
            commented.extend(docstrings(text, &lexed.strings));
            let mut out = everywhere;
            for seg in &commented {
                out.extend(hyphens(seg));
            }
            out
        }
        Kind::Code(syntax) => {
            let everywhere: Vec<Finding> = numbered(text, 1)
                .iter()
                .flat_map(|seg| em_dashes(seg, false))
                .collect();
            let lexed = lex(text, syntax);
            let mut out = everywhere;
            for seg in &lexed.comments {
                out.extend(hyphens(seg));
            }
            out
        }
    }
}

const SHOWN_LINES: usize = 10;
const SHOWN_CHARACTERS: usize = 160;

/// Formats up to 10 distinct [`Finding`] entries for inclusion inside a hook refusal message.
#[must_use]
pub fn describe_findings(findings: &[Finding]) -> String {
    let mut seen = BTreeSet::new();
    let mut distinct = Vec::new();
    for f in findings {
        if seen.insert(f) {
            distinct.push(f);
        }
    }
    let mut lines: Vec<String> = distinct
        .iter()
        .take(SHOWN_LINES)
        .map(|f| {
            let preview: String = f.text.chars().take(SHOWN_CHARACTERS).collect();
            format!("  line {} ({}): {preview}", f.line, f.what.as_str())
        })
        .collect();
    if distinct.len() > SHOWN_LINES {
        lines.push(format!("  ...and {} more", distinct.len() - SHOWN_LINES));
    }
    lines.join("\n")
}
