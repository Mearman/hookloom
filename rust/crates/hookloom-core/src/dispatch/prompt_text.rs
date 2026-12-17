//! Prompt sanitization separating human prompts from harness/cross-agent wrappers.

use regex::Regex;
use std::sync::LazyLock;

const MESSAGE_TAGS: [&str; 4] = [
    "agent-message",
    "teammate-message",
    "cross-session-message",
    "task-notification",
];

const NOTICE_TAGS: [&str; 2] = ["system-reminder", "codex_internal_context"];

static ARTIFACT_AUTHORED_BY_OTHERS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"<artifact-content-authored-by-others\s*/>").ok());

static CROSS_SESSION_NOTICE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?m)^\[Cross-session idle notice\](?:[\s\S]*?This is an automated notice from that session's harness[^\n]*|[^\n]*)|^\[Cross-session delivery notice\][^\n]*$",
    )
    .ok()
});

static HARNESS_LINES: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&[
        r"^Another Claude session sent a message(?: while you were working)?:[ \t]*$",
        r"^This came from another Claude session\b[^\n]*\bnot typed by your user\b[^\n]*$",
        r#"^That "[^\n]*?" is an agent working inside this same session\b[^\n]*$"#,
        r"^\[SYSTEM NOTIFICATION - NOT USER INPUT\][ \t]*(?:\n(?:This is an automated background-task event|Do NOT interpret this as|No human input has been received)[^\n]*)*",
        r"^Goal check-in: «(?:[\s\S]*?\nCheck on their progress[^\n]*|[^\n]*)",
        r"^\[Earlier usage-limit notes no longer apply\.[^\n]*$",
        r"^\[Request interrupted by user[^\n]*$",
        r"^This session is being continued from another machine\. Application state may have changed\.[^\n]*$",
    ].join("|"))
    .ok()
});

static MULTILINE_HARNESS_LINES: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&[
        r"(?m)^Another Claude session sent a message(?: while you were working)?:[ \t]*$",
        r"(?m)^This came from another Claude session\b[^\n]*\bnot typed by your user\b[^\n]*$",
        r#"(?m)^That "[^\n]*?" is an agent working inside this same session\b[^\n]*$"#,
        r"(?m)^\[SYSTEM NOTIFICATION - NOT USER INPUT\][ \t]*(?:\n(?:This is an automated background-task event|Do NOT interpret this as|No human input has been received)[^\n]*)*",
        r"(?m)^Goal check-in: «(?:[\s\S]*?^Check on their progress[^\n]*|[^\n]*)",
        r"(?m)^\[Earlier usage-limit notes no longer apply\.[^\n]*$",
        r"(?m)^\[Request interrupted by user[^\n]*$",
        r"(?m)^This session is being continued from another machine\. Application state may have changed\.[^\n]*$",
    ].join("|"))
    .ok()
});

static HARNESS_PROMPT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^\s*(?:Stop hook feedback:|Base directory for this skill:|This session is being continued from a previous conversation|The summarized conversation included Artifact content)",
    )
    .ok()
});

fn is_tag_boundary(b: u8) -> bool {
    b.is_ascii_whitespace() || b == b'/' || b == b'>'
}

/// Strips `<tag ...>...</tag>` blocks using either single-line or start-of-line closing tags
/// matching `MESSAGE_BLOCK` (`agent-message`, `teammate-message`, `cross-session-message`, `task-notification`).
fn strip_message_blocks(mut text: String) -> String {
    for tag in MESSAGE_TAGS {
        let open_prefix = format!("<{tag}");
        let close_tag = format!("</{tag}>");
        let mut out = String::with_capacity(text.len());
        let mut pos = 0usize;
        while let Some(rel) = text[pos..].find(&open_prefix) {
            let start = pos + rel;
            let after_name = start + open_prefix.len();
            let valid_boundary = text
                .as_bytes()
                .get(after_name)
                .copied()
                .is_some_and(is_tag_boundary);
            if !valid_boundary {
                out.push_str(&text[pos..after_name]);
                pos = after_name;
                continue;
            }
            // Scan opening header until `>` without crossing `\n`.
            let Some(gt_rel) = text[after_name..].find(['>', '\n']) else {
                break;
            };
            if text.as_bytes()[after_name + gt_rel] != b'>' {
                out.push_str(&text[pos..after_name]);
                pos = after_name;
                continue;
            }
            let body_start = after_name + gt_rel + 1;
            // Closing tag counts either on the opening line OR at start of a line (with optional spaces/tabs).
            let mut matched_end: Option<usize> = None;
            let line_end = text[body_start..]
                .find('\n')
                .map_or(text.len(), |i| body_start + i);
            if let Some(same_line_close) = text[body_start..line_end].find(&close_tag) {
                matched_end = Some(body_start + same_line_close + close_tag.len());
            } else {
                let mut scan = line_end;
                while scan < text.len() {
                    if text.as_bytes()[scan] == b'\n' {
                        scan += 1;
                    }
                    let mut ws = scan;
                    while text
                        .as_bytes()
                        .get(ws)
                        .is_some_and(|b| *b == b' ' || *b == b'\t')
                    {
                        ws += 1;
                    }
                    if text[ws..].starts_with(&close_tag) {
                        matched_end = Some(ws + close_tag.len());
                        break;
                    }
                    match text[scan..].find('\n') {
                        Some(nl) => scan += nl + 1,
                        None => break,
                    }
                }
            }
            if let Some(end) = matched_end {
                out.push_str(&text[pos..start]);
                out.push(' ');
                pos = end;
            } else {
                out.push_str(&text[pos..after_name]);
                pos = after_name;
            }
        }
        out.push_str(&text[pos..]);
        text = out;
    }
    text
}

/// Strips `<tag ...>...</tag>` blocks for `system-reminder` and `codex_internal_context`.
fn strip_notice_blocks(mut text: String) -> String {
    for tag in NOTICE_TAGS {
        let open_prefix = format!("<{tag}");
        let close_tag = format!("</{tag}>");
        let mut out = String::with_capacity(text.len());
        let mut pos = 0usize;
        while let Some(rel) = text[pos..].find(&open_prefix) {
            let start = pos + rel;
            let after_name = start + open_prefix.len();
            let valid_boundary = text
                .as_bytes()
                .get(after_name)
                .copied()
                .is_some_and(is_tag_boundary);
            if !valid_boundary {
                out.push_str(&text[pos..after_name]);
                pos = after_name;
                continue;
            }
            let Some(gt_rel) = text[after_name..].find('>') else {
                break;
            };
            let body_start = after_name + gt_rel + 1;
            if let Some(close_rel) = text[body_start..].find(&close_tag) {
                out.push_str(&text[pos..start]);
                out.push(' ');
                pos = body_start + close_rel + close_tag.len();
            } else {
                out.push_str(&text[pos..after_name]);
                pos = after_name;
            }
        }
        out.push_str(&text[pos..]);
        text = out;
    }
    if let Some(re) = ARTIFACT_AUTHORED_BY_OTHERS.as_ref() {
        text = re.replace_all(&text, " ").into_owned();
    }
    text
}

/// Returns `prompt` stripped of harness notices and inter-agent message wrappers, or `""` when only harness boilerplate remains.
#[must_use]
pub fn without_harness_messages(prompt: &str) -> String {
    let mut text = strip_message_blocks(prompt.to_owned());
    text = strip_notice_blocks(text);
    if let Some(re) = CROSS_SESSION_NOTICE.as_ref() {
        text = re.replace_all(&text, " ").into_owned();
    }
    let _ = &*HARNESS_LINES;
    if let Some(re) = MULTILINE_HARNESS_LINES.as_ref() {
        text = re.replace_all(&text, " ").into_owned();
    }
    if HARNESS_PROMPT.as_ref().is_some_and(|re| re.is_match(&text)) {
        return String::new();
    }
    text.trim().to_owned()
}
