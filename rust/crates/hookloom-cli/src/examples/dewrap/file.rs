//! File-level rejoining, safety word checks, frontmatter/fence guards, and edit-region dispatch.

use crate::examples::dewrap::comments::{rejoin_block_comments, rejoin_line_comments};
use crate::examples::dewrap::docstrings::rejoin_docstrings;
use crate::examples::dewrap::lines::{Fences, Rejoined, content_words};
use crate::examples::dewrap::markdown::rejoin_markdown;
use crate::examples::dewrap::verbatim::verbatim_lines;
use regex::Regex;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

const MARKDOWN_EXTENSIONS: &[&str] = &[".md", ".markdown", ".mdx", ".txt"];
const TEMPLATE_EXTENSIONS: &[&str] = &[
    ".tpl",
    ".j2",
    ".jinja",
    ".jinja2",
    ".mustache",
    ".hbs",
    ".ejs",
    ".tmpl",
];
const SKIPPED_DIRECTORIES: &[&str] = &[
    "node_modules",
    ".git",
    "vendor",
    "dist",
    "build",
    ".venv",
    "__pycache__",
];

static REQUIREMENTS_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:requirements|constraints)(?:-[\p{L}\p{N}_.]+)?\.txt$").ok()
});
static CONVENTIONAL_SUBJECT_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(?:\([^()\n]+\))?!?: \S.*|(?:Merge|Revert) \S.*)$")
        .ok()
});

const MESSAGE_WORDS: &[&str] = &[
    "commit", "msg", "message", "editmsg", "body", "draft", "final", "merge", "tag",
];
const MESSAGE_NAMES: &[&str] = &["msg", "merge msg", "tag editmsg", "commit editmsg"];

/// Edit scope applied by [`rejoin_file`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Whole file was replaced or created.
    Whole,
    /// Only the listed inserted text fragments were edited.
    Regions {
        /// Newly added regions in document order.
        regions: Vec<String>,
        /// Whether each replacement covered every occurrence (`replace_all: true`).
        everywhere: bool,
    },
}

fn comment_prefix(extension: &str) -> Option<&'static str> {
    match extension {
        ".ts" | ".tsx" | ".js" | ".jsx" | ".mjs" | ".cjs" | ".go" | ".rs" | ".java" | ".c"
        | ".h" | ".cpp" | ".hpp" | ".cc" | ".swift" | ".kt" | ".kts" | ".scala" | ".dart"
        | ".zig" => Some("//"),
        ".py" | ".rb" | ".sh" | ".bash" | ".zsh" | ".yaml" | ".yml" | ".toml" | ".r" | ".pl"
        | ".tf" | ".hcl" => Some("#"),
        ".sql" | ".lua" | ".hs" => Some("--"),
        ".lisp" | ".clj" | ".cljs" | ".el" | ".asm" | ".s" => Some(";"),
        ".tex" | ".erl" => Some("%"),
        _ => None,
    }
}

fn suffixes(name: &str) -> Vec<String> {
    let trimmed = name.trim_start_matches('.');
    trimmed
        .split('.')
        .skip(1)
        .map(|part| format!(".{part}"))
        .collect()
}

/// Whether a filename or header line indicates a git commit/tag/merge message whose manual wraps must stay intact.
#[must_use]
pub fn is_commit_message(name: &str, text: &str) -> bool {
    let sfxs = suffixes(name);
    let last_len = sfxs.last().map_or(0, String::len);
    let stem = &name[..name.len() - last_len];
    let lower = stem.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| matches!(c, '-' | '_' | '.') || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect();
    let named: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| !w.chars().all(|c| c.is_ascii_digit()))
        .collect();
    if MESSAGE_NAMES.contains(&words.join(" ").as_str())
        || (named.contains(&"commit") && named.iter().all(|w| MESSAGE_WORDS.contains(w)))
    {
        return true;
    }
    let mut lines = text.split('\n');
    let subject = lines.next().unwrap_or("");
    let second = lines.next();
    CONVENTIONAL_SUBJECT_RE
        .as_ref()
        .is_some_and(|re| re.is_match(subject))
        && second.is_none_or(|s| s.trim().is_empty())
}

/// Rejoins prose inside `text` according to lowercase file `extension`.
#[must_use]
pub fn rejoin(text: &str, extension: &str) -> Rejoined {
    if MARKDOWN_EXTENSIONS.contains(&extension) {
        return rejoin_markdown(text);
    }
    let Some(prefix) = comment_prefix(extension) else {
        return Rejoined {
            text: text.to_owned(),
            changed: 0,
        };
    };

    let mut current = text.to_owned();
    let mut changed = 0usize;
    if extension == ".py" {
        let next = rejoin_docstrings(&current);
        changed += next.changed;
        current = next.text;
    }
    if prefix == "//" {
        let v = verbatim_lines(&current, extension);
        let next = rejoin_block_comments(&current, &v);
        changed += next.changed;
        current = next.text;
    }
    let v = verbatim_lines(&current, extension);
    let next = rejoin_line_comments(&current, prefix, &v);
    changed += next.changed;
    Rejoined {
        text: next.text,
        changed,
    }
}

fn occurrences(text: &str, needle: &str) -> Vec<usize> {
    if needle.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = text[from..].find(needle) {
        let idx = from + rel;
        out.push(idx);
        from = idx + text[idx..].chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// Returns `true` when any occurrence of `needle` inside `text` opens inside a code or math fence.
#[must_use]
pub fn inside_fence(text: &str, needle: &str) -> bool {
    occurrences(text, needle).into_iter().any(|index| {
        let mut fences = Fences::default();
        for line in text[..index].split('\n') {
            fences.step(line);
        }
        fences.inside()
    })
}

/// Byte offset immediately following a leading YAML frontmatter block, or `None` if absent/unclosed.
#[must_use]
pub fn frontmatter_end(text: &str) -> Option<usize> {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.first()?.trim() != "---" {
        return None;
    }
    let close = lines
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, l)| l.trim() == "---")
        .map(|(i, _)| i)?;
    Some(lines[..=close].iter().map(|l| l.len() + 1).sum())
}

/// Returns `true` when any occurrence of `needle` starts inside leading frontmatter.
#[must_use]
pub fn inside_frontmatter(text: &str, needle: &str) -> bool {
    let Some(end) = frontmatter_end(text) else {
        return false;
    };
    occurrences(text, needle)
        .into_iter()
        .any(|index| index < end)
}

fn inside_verbatim(text: &str, needle: &str, extension: &str) -> bool {
    let verbatim = verbatim_lines(text, extension);
    let span = needle.split('\n').count();
    occurrences(text, needle).into_iter().any(|index| {
        let first = text[..index].split('\n').count() - 1;
        (0..span).any(|offset| verbatim.contains(&(first + offset)))
    })
}

fn rejoin_regions(text: &str, extension: &str, regions: &[String], everywhere: bool) -> Rejoined {
    let mut current = text.to_owned();
    let mut changed = 0usize;
    for region in regions {
        if !current.contains(region.as_str()) {
            continue;
        }
        if MARKDOWN_EXTENSIONS.contains(&extension)
            && (inside_fence(&current, region) || inside_frontmatter(&current, region))
        {
            continue;
        }
        if comment_prefix(extension).is_some() && inside_verbatim(&current, region, extension) {
            continue;
        }
        let result = rejoin(region, extension);
        if result.changed == 0 || result.text == *region {
            continue;
        }
        current = if everywhere {
            current.replace(region.as_str(), &result.text)
        } else {
            current.replacen(region.as_str(), &result.text, 1)
        };
        changed += result.changed;
    }
    Rejoined {
        text: current,
        changed,
    }
}

/// Rejoins wrapped prose in `path` on disk under `edit` and reports what changed (or `None`).
pub fn rejoin_file(path: &Path, edit: &Edit) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    if path.components().any(|comp| {
        comp.as_os_str()
            .to_str()
            .is_some_and(|s| SKIPPED_DIRECTORIES.contains(&s))
    }) {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let all: Vec<String> = suffixes(name)
        .into_iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    if all.iter().any(|s| s == ".snippet")
        || REQUIREMENTS_RE.as_ref().is_some_and(|re| re.is_match(name))
    {
        return None;
    }
    let mut extension = all.last().cloned().unwrap_or_default();
    if TEMPLATE_EXTENSIONS.contains(&extension.as_str()) && all.len() >= 2 {
        extension = all[all.len() - 2].clone();
    }

    let raw_bytes = fs::read(path).ok()?;
    if raw_bytes.contains(&0) {
        return None;
    }
    let raw = String::from_utf8(raw_bytes).ok()?;
    if raw.contains('\u{FFFD}') {
        return None;
    }
    let windows_endings = raw.contains("\r\n");
    let text = raw.replace("\r\n", "\n");
    if MARKDOWN_EXTENSIONS.contains(&extension.as_str()) && is_commit_message(name, &text) {
        return None;
    }

    let result = match edit {
        Edit::Whole => rejoin(&text, &extension),
        Edit::Regions {
            regions,
            everywhere,
        } => {
            if regions.is_empty() {
                return None;
            }
            rejoin_regions(&text, &extension, regions, *everywhere)
        }
    };
    if result.changed == 0 || result.text == text {
        return None;
    }
    if content_words(&text) != content_words(&result.text) {
        return match edit {
            Edit::Whole => Some(format!(
                "dewrap: skipped {} (content safety check failed, no changes applied)",
                path.display()
            )),
            Edit::Regions { .. } => None,
        };
    }

    let output = if windows_endings {
        result.text.replace('\n', "\r\n")
    } else {
        result.text
    };
    if fs::write(path, output).is_err() {
        return None;
    }
    let scope = match edit {
        Edit::Whole => "",
        Edit::Regions { .. } => "the edited region of ",
    };
    Some(format!(
        "dewrap: joined {} hard-wrapped line(s) in {scope}{name}",
        result.changed
    ))
}
