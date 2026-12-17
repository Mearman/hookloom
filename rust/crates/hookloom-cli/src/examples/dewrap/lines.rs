//! Line classification helpers shared across Markdown, comment, and docstring rejoiners.

use regex::Regex;
use std::sync::LazyLock;

const TAB_WIDTH: usize = 4;

/// Indentation threshold (4 columns past block base) treating lines as Markdown indented code.
pub const CODE_INDENT: usize = TAB_WIDTH;

/// Output returned by [`super::markdown::rejoin_markdown`], [`super::comments::rejoin_line_comments`],
/// [`super::comments::rejoin_block_comments`], [`super::docstrings::rejoin_docstrings`], and [`super::file::rejoin`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejoined {
    /// Rewritten text after rejoining wrapped lines.
    pub text: String,
    /// Number of line breaks removed.
    pub changed: usize,
}

static FENCE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(\s*)(`{3,}|~{3,})").ok());
static CLOSING_RUN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*([`~]+)\s*$").ok());
static HEADING_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s{0,3}#{1,6}(?:\s|$)").ok());
static LIST_ITEM_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(\s*)(?:[-*+]|\d+[.)])\s+").ok());
static LABEL_DEFINITION_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\[\^?[^\]]+\]:\s*").ok());
static SPEAKER_LABEL_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\*\*[^*\n]{1,60}:\*\*").ok());
static BLOCKQUOTE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^\s{0,3}>").ok());
static HTML_TAG_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*</?[a-zA-Z!]").ok());
static HTML_COMMENT_CLOSE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^\s*-->").ok());
static MATH_FENCE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:\$\$|\\\[|\\\]|\\(?:begin|end)\{(?:align|alignat|equation|gather|multline|eqnarray|cases)\*?\})\s*$")
        .ok()
});
static HARD_BREAK_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(?: {2,}|\\)$").ok());

static CODE_END_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:[{(\[\\]|=>)$").ok());
static CODE_START_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?:[})\]]|\$ |(?:const|let|var)\s+[\p{L}\p{N}_$]+\s*[=:;,]|def\s+[\p{L}\p{N}_]+\(.*\):$|class\s+[\p{L}\p{N}_]+\(.*\):$|from\s+[\p{L}\p{N}_.]+\s+import\b|import\s+(?:.+\s+from\s+)?[\x22\x27])")
        .ok()
});
static CODE_ASSIGNMENT_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_$.\[\]\x27\x22-]+\s=\s?\S").ok());
static CODE_CALL_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_$.]+\(").ok());
static CODE_CALL_EVIDENCE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"[;,{\x22\x27`]|=>|\)$|^[^)]*$").ok());
static SHELL_COMMAND_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?:sudo\s+)?(?:git|docker|npm|pnpm|npx|cd|echo|curl|ssh|kubectl|python3?|node|cp|mv|rm|ls|cat|mkdir|chmod|export)\s+(?:-\S|\$\S|[./~]\S*/|[\x22\x27])")
        .ok()
});

/// Matches `^\s{0,3}([-*_=])(\s*\1){2,}\s*$` without regex backreferences.
fn is_horizontal_rule(line: &str) -> bool {
    let mut chars = line.chars().peekable();
    let mut leading_ws = 0usize;
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            leading_ws += 1;
            if leading_ws > 3 {
                return false;
            }
            chars.next();
        } else {
            break;
        }
    }
    let Some(marker) = chars.next() else {
        return false;
    };
    if !matches!(marker, '-' | '*' | '_' | '=') {
        return false;
    }
    let mut count = 1usize;
    for ch in chars {
        if ch == marker {
            count += 1;
        } else if !ch.is_whitespace() {
            return false;
        }
    }
    count >= 3
}

/// Returns trailing Markdown hard-break suffix (`"  "` / `"\\"`), if present.
#[must_use]
pub fn hard_break_suffix(line: &str) -> &str {
    HARD_BREAK_RE
        .as_ref()
        .and_then(|re| re.find(line))
        .map_or("", |m| m.as_str())
}

/// Returns byte length of a list item prefix (`- `, `1. `) or label definition (`[a]: `), if present.
#[must_use]
pub fn entry_prefix_len(line: &str) -> Option<usize> {
    LIST_ITEM_RE
        .as_ref()
        .and_then(|re| re.find(line))
        .or_else(|| LABEL_DEFINITION_RE.as_ref().and_then(|re| re.find(line)))
        .map(|m| m.end())
}

/// Returns byte length of a list item prefix, if present.
#[must_use]
pub fn list_item_prefix_len(line: &str) -> Option<usize> {
    LIST_ITEM_RE
        .as_ref()
        .and_then(|re| re.find(line))
        .map(|m| m.end())
}

/// Whether `line` stands alone and must not be joined with neighboring lines.
#[must_use]
pub fn is_structural(line: &str) -> bool {
    line.trim().is_empty()
        || HEADING_RE.as_ref().is_some_and(|re| re.is_match(line))
        || is_horizontal_rule(line)
        || BLOCKQUOTE_RE.as_ref().is_some_and(|re| re.is_match(line))
        || HTML_TAG_RE.as_ref().is_some_and(|re| re.is_match(line))
        || HTML_COMMENT_CLOSE_RE
            .as_ref()
            .is_some_and(|re| re.is_match(line))
        || line.contains('|')
}

/// Whether `line` begins a list item, footnote/link label definition, or bold speaker label.
#[must_use]
pub fn starts_entry(line: &str) -> bool {
    LIST_ITEM_RE.as_ref().is_some_and(|re| re.is_match(line))
        || LABEL_DEFINITION_RE
            .as_ref()
            .is_some_and(|re| re.is_match(line))
        || SPEAKER_LABEL_RE
            .as_ref()
            .is_some_and(|re| re.is_match(line))
}

/// Whether `line` is a Markdown code fence or display-math fence delimiter.
#[must_use]
pub fn is_fence_marker(line: &str) -> bool {
    FENCE_RE.as_ref().is_some_and(|re| re.is_match(line))
        || MATH_FENCE_RE.as_ref().is_some_and(|re| re.is_match(line))
}

/// Tracks open code fences and display-math fences line by line.
#[derive(Debug, Default, Clone)]
pub struct Fences {
    code: Option<(char, usize)>,
    math: bool,
}

impl Fences {
    /// Returns `true` while currently positioned inside a code or math fence.
    #[must_use]
    pub const fn inside(&self) -> bool {
        self.math || self.code.is_some()
    }

    /// Consumes `line` and returns `true` when that line opened or closed a fence.
    pub fn step(&mut self, line: &str) -> bool {
        if let Some((ch, min_len)) = self.code {
            let run = CLOSING_RUN_RE
                .as_ref()
                .and_then(|re| re.captures(line))
                .and_then(|c| c.get(1))
                .map_or("", |m| m.as_str());
            if run.len() < min_len || !run.chars().all(|c| c == ch) {
                return false;
            }
            self.code = None;
            return true;
        }
        if self.math {
            self.math = !MATH_FENCE_RE.as_ref().is_some_and(|re| re.is_match(line));
            return !self.math;
        }
        if let Some(caps) = FENCE_RE.as_ref().and_then(|re| re.captures(line))
            && let Some(run_match) = caps.get(2)
        {
            let run = run_match.as_str();
            if let Some(ch) = run.chars().next() {
                self.code = Some((ch, run.len()));
                return true;
            }
        }
        self.math = MATH_FENCE_RE.as_ref().is_some_and(|re| re.is_match(line));
        self.math
    }
}

/// Leading column count of `line`, advancing tabs to 4-column stops.
#[must_use]
pub fn indent_columns(line: &str) -> usize {
    let mut columns = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => columns += 1,
            '\t' => columns += TAB_WIDTH - (columns % TAB_WIDTH),
            _ => break,
        }
    }
    columns
}

/// Tracks indented code blocks outside fences using CommonMark 4-column rules.
#[derive(Debug, Clone)]
pub struct IndentedCode {
    after_break: bool,
    list_column: Option<usize>,
}

impl Default for IndentedCode {
    fn default() -> Self {
        Self {
            after_break: true,
            list_column: None,
        }
    }
}

impl IndentedCode {
    /// Evaluates one trimmed line with relative column offset `columns`.
    pub fn feed(&mut self, text: &str, columns: usize) -> bool {
        if text.is_empty() {
            self.after_break = true;
            return false;
        }
        if self.after_break && columns >= self.list_column.unwrap_or(0) + CODE_INDENT {
            return true;
        }
        if let Some(item_len) = list_item_prefix_len(text) {
            self.list_column = Some(columns + item_len);
        } else if columns == 0 && self.after_break {
            self.list_column = None;
        }
        self.after_break = is_structural(text) || is_fence_marker(text);
        false
    }
}

/// Returns `true` when comment body `text` looks like code rather than wrapped prose.
#[must_use]
pub fn looks_like_code(text: &str) -> bool {
    if CODE_END_RE.as_ref().is_some_and(|re| re.is_match(text))
        || CODE_START_RE.as_ref().is_some_and(|re| re.is_match(text))
        || CODE_ASSIGNMENT_RE
            .as_ref()
            .is_some_and(|re| re.is_match(text))
        || text.contains("=>")
        || SHELL_COMMAND_RE
            .as_ref()
            .is_some_and(|re| re.is_match(text))
    {
        return true;
    }
    CODE_CALL_RE.as_ref().is_some_and(|re| re.is_match(text))
        && CODE_CALL_EVIDENCE_RE
            .as_ref()
            .is_some_and(|re| re.is_match(text))
}

/// Reproduces `^\s*(?:#{1,6}(?=\s|$)|\/\/|--(?=\s|$)|;|%|#|[-*+](?=\s|$)|\d+[.)](?=\s|$)|>)\s*`.
fn strip_leader(line: &str) -> &str {
    let s = line.trim_start();
    let hashes = s.bytes().take_while(|&b| b == b'#').count();
    let rest = if (1..=6).contains(&hashes)
        && s[hashes..].chars().next().is_none_or(char::is_whitespace)
    {
        &s[hashes..]
    } else if let Some(after) = s.strip_prefix("//") {
        after
    } else if let Some(after) = s.strip_prefix("--")
        && after.chars().next().is_none_or(char::is_whitespace)
    {
        after
    } else if let Some(after) = s.strip_prefix(';') {
        after
    } else if let Some(after) = s.strip_prefix('%') {
        after
    } else if let Some(after) = s.strip_prefix('#') {
        after
    } else if s.starts_with(['-', '*', '+'])
        && s[1..].chars().next().is_none_or(char::is_whitespace)
    {
        &s[1..]
    } else {
        let digits = s.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && matches!(s.as_bytes().get(digits), Some(b'.' | b')'))
            && s[digits + 1..]
                .chars()
                .next()
                .is_none_or(char::is_whitespace)
        {
            &s[digits + 1..]
        } else if let Some(after) = s.strip_prefix('>') {
            after
        } else {
            return line;
        }
    };
    rest.trim_start()
}

/// Non-empty content tokens of `text` after stripping per-line comment and Markdown leaders.
#[must_use]
pub fn content_words(text: &str) -> Vec<String> {
    text.split('\n')
        .flat_map(|line| {
            strip_leader(line)
                .split(char::is_whitespace)
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}
