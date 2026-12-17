//! Replays all 267 golden conformance cases in `test/conformance/dewrap.json` plus CRLF preservation.

use core::fmt::Debug;
use hookloom_cli::examples::dewrap::comments::{rejoin_block_comments, rejoin_line_comments};
use hookloom_cli::examples::dewrap::docstrings::{is_docstring_position, rejoin_docstrings};
use hookloom_cli::examples::dewrap::file::{
    frontmatter_end, inside_fence, inside_frontmatter, rejoin,
};
use hookloom_cli::examples::dewrap::lines::{content_words, looks_like_code};
use hookloom_cli::examples::dewrap::markdown::rejoin_markdown;
use hookloom_cli::examples::dewrap::run as run_dewrap;
use hookloom_cli::examples::dewrap::verbatim::verbatim_lines;
use hookloom_core::dispatch::payload::parse_payload;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

type TestResult = Result<(), Box<dyn std::error::Error>>;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hookloom-dw-it-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn check_eq<T: PartialEq + Debug>(actual: &T, expected: &T, ctx: &str) -> TestResult {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{ctx}: expected {expected:?}, got {actual:?}").into())
    }
}

#[derive(Debug, Deserialize)]
struct RejoinedCase {
    from: String,
    text: String,
    result: String,
    changed: usize,
}

#[derive(Debug, Deserialize)]
struct LineCommentCase {
    from: String,
    text: String,
    prefix: String,
    verbatim: Vec<usize>,
    result: String,
    changed: usize,
}

#[derive(Debug, Deserialize)]
struct BlockCommentCase {
    from: String,
    text: String,
    verbatim: Vec<usize>,
    result: String,
    changed: usize,
}

#[derive(Debug, Deserialize)]
struct FragmentCase {
    from: String,
    text: String,
    extension: String,
    result: String,
    changed: usize,
}

#[derive(Debug, Deserialize)]
struct VerbatimCase {
    from: String,
    text: String,
    extension: String,
    result: Vec<usize>,
}

#[derive(Debug, Deserialize)]
struct BoolCase {
    from: String,
    text: String,
    result: bool,
}

#[derive(Debug, Deserialize)]
struct WordsCase {
    from: String,
    text: String,
    result: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct DocstringPosCase {
    from: String,
    text: Option<String>,
    result: bool,
}

#[derive(Debug, Deserialize)]
struct NeedleBoolCase {
    from: String,
    text: String,
    needle: String,
    result: bool,
}

#[derive(Debug, Deserialize)]
struct OffsetCase {
    from: String,
    text: String,
    result: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct ProgramFile {
    path: String,
    before: String,
    after: String,
}

#[derive(Debug, Deserialize)]
struct ProgramCase {
    from: String,
    tool: Option<String>,
    input: Map<String, Value>,
    response: Option<Value>,
    files: Vec<ProgramFile>,
    output: String,
}

#[derive(Debug, Deserialize)]
struct DewrapCorpus {
    dewrap_markdown: Vec<RejoinedCase>,
    dewrap_comments: Vec<LineCommentCase>,
    dewrap_block_comments: Vec<BlockCommentCase>,
    dewrap_docstrings: Vec<RejoinedCase>,
    #[serde(rename = "_dewrap_fragment")]
    dewrap_fragment: Vec<FragmentCase>,
    verbatim_lines: Vec<VerbatimCase>,
    looks_like_code: Vec<BoolCase>,
    content_words: Vec<WordsCase>,
    #[serde(rename = "_is_docstring_position")]
    is_docstring_position: Vec<DocstringPosCase>,
    #[serde(rename = "_any_occurrence_inside_fence")]
    any_occurrence_inside_fence: Vec<NeedleBoolCase>,
    #[serde(rename = "_any_occurrence_inside_frontmatter")]
    any_occurrence_inside_frontmatter: Vec<NeedleBoolCase>,
    #[serde(rename = "_frontmatter_end_offset")]
    frontmatter_end_offset: Vec<OffsetCase>,
    program: Vec<ProgramCase>,
}

#[test]
fn conformance_dewrap_corpus() -> TestResult {
    let raw = include_str!("../../../../test/conformance/dewrap.json");
    let corpus: DewrapCorpus = serde_json::from_str(raw)?;

    for c in &corpus.dewrap_markdown {
        let actual = rejoin_markdown(&c.text);
        check_eq(
            &actual.text,
            &c.result,
            &format!("markdown text: {}", c.from),
        )?;
        check_eq(
            &actual.changed,
            &c.changed,
            &format!("markdown changed: {}", c.from),
        )?;
    }
    for c in &corpus.dewrap_comments {
        let v: BTreeSet<usize> = c.verbatim.iter().copied().collect();
        let actual = rejoin_line_comments(&c.text, &c.prefix, &v);
        check_eq(
            &actual.text,
            &c.result,
            &format!("line comment text: {}", c.from),
        )?;
        check_eq(
            &actual.changed,
            &c.changed,
            &format!("line comment changed: {}", c.from),
        )?;
    }
    for c in &corpus.dewrap_block_comments {
        let v: BTreeSet<usize> = c.verbatim.iter().copied().collect();
        let actual = rejoin_block_comments(&c.text, &v);
        check_eq(
            &actual.text,
            &c.result,
            &format!("block comment text: {}", c.from),
        )?;
        check_eq(
            &actual.changed,
            &c.changed,
            &format!("block comment changed: {}", c.from),
        )?;
    }
    for c in &corpus.dewrap_docstrings {
        let actual = rejoin_docstrings(&c.text);
        check_eq(
            &actual.text,
            &c.result,
            &format!("docstring text: {}", c.from),
        )?;
        check_eq(
            &actual.changed,
            &c.changed,
            &format!("docstring changed: {}", c.from),
        )?;
    }
    for c in &corpus.dewrap_fragment {
        let actual = rejoin(&c.text, &c.extension);
        check_eq(
            &actual.text,
            &c.result,
            &format!("fragment text: {}", c.from),
        )?;
        check_eq(
            &actual.changed,
            &c.changed,
            &format!("fragment changed: {}", c.from),
        )?;
    }
    for c in &corpus.verbatim_lines {
        let actual: Vec<usize> = verbatim_lines(&c.text, &c.extension).into_iter().collect();
        check_eq(&actual, &c.result, &format!("verbatim_lines: {}", c.from))?;
    }
    for c in &corpus.looks_like_code {
        let actual = looks_like_code(&c.text);
        check_eq(
            &actual,
            &c.result,
            &format!("looks_like_code ({}): {}", c.from, c.text),
        )?;
    }
    for c in &corpus.content_words {
        let actual = content_words(&c.text);
        check_eq(&actual, &c.result, &format!("content_words: {}", c.from))?;
    }
    for c in &corpus.is_docstring_position {
        let actual = is_docstring_position(c.text.as_deref());
        check_eq(
            &actual,
            &c.result,
            &format!("is_docstring_position: {}", c.from),
        )?;
    }
    for c in &corpus.any_occurrence_inside_fence {
        let actual = inside_fence(&c.text, &c.needle);
        check_eq(&actual, &c.result, &format!("inside_fence: {}", c.from))?;
    }
    for c in &corpus.any_occurrence_inside_frontmatter {
        let actual = inside_frontmatter(&c.text, &c.needle);
        check_eq(
            &actual,
            &c.result,
            &format!("inside_frontmatter: {}", c.from),
        )?;
    }
    for c in &corpus.frontmatter_end_offset {
        let actual = frontmatter_end(&c.text);
        check_eq(
            &actual,
            &c.result,
            &format!("frontmatter_end_offset: {}", c.from),
        )?;
    }
    for c in &corpus.program {
        let tmp = TempDir::new("prog")?;
        for f in &c.files {
            let p = tmp.path.join(&f.path);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(p, &f.before)?;
        }
        let mut ti = c.input.clone();
        if !ti.get("command").is_some_and(Value::is_string)
            && let Some(first) = c.files.first()
        {
            ti.insert(
                "file_path".to_owned(),
                Value::String(tmp.path.join(&first.path).to_string_lossy().into_owned()),
            );
        }
        let payload = parse_payload(
            &json!({
                "tool_name": c.tool,
                "tool_input": ti,
                "tool_response": c.response,
                "cwd": tmp.path,
            })
            .to_string(),
        )?;
        let answer = run_dewrap(&payload);
        for f in &c.files {
            let on_disk = fs::read_to_string(tmp.path.join(&f.path))?;
            check_eq(
                &on_disk,
                &f.after,
                &format!("program file {}: {}", f.path, c.from),
            )?;
        }
        let expected_msg: Option<String> = if c.output.trim().is_empty() {
            None
        } else {
            let v: Value = serde_json::from_str(&c.output)?;
            v.get("systemMessage")
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let actual_msg = answer.and_then(|v| {
            v.get("systemMessage")
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
        check_eq(
            &actual_msg,
            &expected_msg,
            &format!("program output: {}", c.from),
        )?;
    }

    // Windows CRLF line-ending preservation
    let crlf_tmp = TempDir::new("crlf")?;
    let md = crlf_tmp.path.join("a.md");
    fs::write(&md, "one\r\ntwo\r\n")?;
    let crlf_payload = parse_payload(
        &json!({
            "tool_name": "Write",
            "tool_input": { "file_path": md }
        })
        .to_string(),
    )?;
    let _ = run_dewrap(&crlf_payload);
    check_eq(
        &fs::read_to_string(&md)?,
        &"one two\r\n".to_owned(),
        "preserves CRLF endings",
    )?;
    Ok(())
}
