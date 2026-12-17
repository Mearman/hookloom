//! Identifies zero-based physical line indices starting inside string literals, heredocs, or YAML block scalars.

use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

#[derive(Clone, Copy)]
struct Rules {
    line: &'static str,
    block: Option<(&'static str, &'static str)>,
    single: &'static str,
    multi: &'static str,
    triple: &'static [&'static str],
    template: bool,
    heredoc: bool,
    literal: &'static [&'static str],
    rust: bool,
    lua_close: bool,
}

#[derive(Debug, Clone)]
enum Frame {
    Block { closer: &'static str },
    String { closer: String, literal: bool },
    Template,
    Expression { depth: usize },
    Heredoc { terminator: String, style: String },
}

static HEREDOC_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r#"\A<<([~-]?)\s*(?:'([A-Za-z_]\w*)'|"([A-Za-z_]\w*)"|\\?([A-Za-z_]\w*))"#).ok()
});
static RUST_CHAR_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\A'(?:\\.[^'\n]*|[^'\\\n])'").ok());
static RUST_RAW_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"\Ar(#*)""#).ok());
static BLOCK_SCALAR_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(\s*)(?:-\s+)*(?:[^\s#][^#]*?:\s+)?[|>][+-]?\d*\s*(?:#.*)?$").ok()
});

const JAVASCRIPT: Rules = Rules {
    line: "//",
    block: Some(("/*", "*/")),
    single: "\"'",
    multi: "",
    triple: &[],
    template: true,
    heredoc: false,
    literal: &[],
    rust: false,
    lua_close: false,
};

const C_LIKE: Rules = Rules {
    line: "//",
    block: Some(("/*", "*/")),
    single: "\"'",
    multi: "",
    triple: &[],
    template: false,
    heredoc: false,
    literal: &[],
    rust: false,
    lua_close: false,
};

const TRIPLE_C: Rules = Rules {
    triple: &["\"\"\""],
    ..C_LIKE
};

const DART: Rules = Rules {
    triple: &["\"\"\"", "'''"],
    ..C_LIKE
};

const GO: Rules = Rules {
    multi: "`",
    literal: &["`"],
    ..C_LIKE
};

const RUST: Rules = Rules {
    line: "//",
    block: Some(("/*", "*/")),
    single: "",
    multi: "\"",
    triple: &[],
    template: false,
    heredoc: false,
    literal: &[],
    rust: true,
    lua_close: false,
};

const PYTHON: Rules = Rules {
    line: "#",
    block: None,
    single: "\"'",
    multi: "",
    triple: &["\"\"\"", "'''"],
    template: false,
    heredoc: false,
    literal: &[],
    rust: false,
    lua_close: false,
};

const SHELL: Rules = Rules {
    line: "#",
    block: None,
    single: "",
    multi: "\"'",
    triple: &[],
    template: false,
    heredoc: true,
    literal: &["'"],
    rust: false,
    lua_close: false,
};

const HASH: Rules = Rules {
    line: "#",
    block: None,
    single: "",
    multi: "\"'",
    triple: &[],
    template: false,
    heredoc: true,
    literal: &[],
    rust: false,
    lua_close: false,
};

const TOML: Rules = Rules {
    line: "#",
    block: None,
    single: "\"'",
    multi: "",
    triple: &["\"\"\"", "'''"],
    template: false,
    heredoc: false,
    literal: &["'", "'''"],
    rust: false,
    lua_close: false,
};

const SQL: Rules = Rules {
    line: "--",
    block: Some(("/*", "*/")),
    single: "",
    multi: "'",
    triple: &[],
    template: false,
    heredoc: false,
    literal: &["'"],
    rust: false,
    lua_close: false,
};

const LUA: Rules = Rules {
    line: "--",
    block: None,
    single: "\"'",
    multi: "",
    triple: &["[["],
    template: false,
    heredoc: false,
    literal: &[],
    rust: false,
    lua_close: true,
};

const LISP: Rules = Rules {
    line: ";",
    block: None,
    single: "",
    multi: "\"",
    triple: &[],
    template: false,
    heredoc: false,
    literal: &[],
    rust: false,
    lua_close: false,
};

fn rules_for(extension: &str) -> Option<&'static Rules> {
    match extension {
        ".ts" | ".tsx" | ".js" | ".jsx" | ".mjs" | ".cjs" => Some(&JAVASCRIPT),
        ".c" | ".h" | ".cpp" | ".hpp" | ".cc" | ".zig" => Some(&C_LIKE),
        ".java" | ".kt" | ".kts" | ".scala" | ".swift" => Some(&TRIPLE_C),
        ".dart" => Some(&DART),
        ".go" => Some(&GO),
        ".rs" => Some(&RUST),
        ".py" => Some(&PYTHON),
        ".sh" | ".bash" | ".zsh" => Some(&SHELL),
        ".rb" | ".pl" | ".tf" | ".hcl" => Some(&HASH),
        ".toml" => Some(&TOML),
        ".sql" => Some(&SQL),
        ".lua" => Some(&LUA),
        ".lisp" | ".clj" | ".cljs" | ".el" => Some(&LISP),
        _ => None,
    }
}

fn block_scalar_lines(lines: &[&str]) -> BTreeSet<usize> {
    let mut verbatim = BTreeSet::new();
    let mut index = 0usize;
    while index < lines.len() {
        let caps = BLOCK_SCALAR_RE
            .as_ref()
            .and_then(|re| re.captures(lines[index]));
        index += 1;
        let Some(caps) = caps else {
            continue;
        };
        let base = caps.get(1).map_or(0, |m| m.as_str().len());
        while let Some(&line) = lines.get(index) {
            let leading = line.len() - line.trim_start().len();
            if line.trim().is_empty() || leading > base {
                verbatim.insert(index);
                index += 1;
            } else {
                break;
            }
        }
    }
    verbatim
}

fn step_char(line: &str, index: usize) -> usize {
    index + line[index..].chars().next().map_or(1, char::len_utf8)
}

fn skip_escape(line: &str, index: usize) -> usize {
    if index + 1 < line.len() {
        index + 1 + line[index + 1..].chars().next().map_or(0, char::len_utf8)
    } else {
        line.len()
    }
}

fn closes(line: &str, index: usize, closer: &str, escapes: bool) -> Option<usize> {
    let mut pos = index;
    while pos < line.len() {
        if escapes && line.as_bytes()[pos] == b'\\' {
            pos = skip_escape(line, pos);
        } else if line[pos..].starts_with(closer) {
            return Some(pos + closer.len());
        } else {
            pos = step_char(line, pos);
        }
    }
    None
}

struct Lexer {
    pending: Vec<Frame>,
    stack: Vec<Frame>,
    rules: &'static Rules,
}

impl Lexer {
    fn new(rules: &'static Rules) -> Self {
        Self {
            pending: Vec::new(),
            stack: Vec::new(),
            rules,
        }
    }

    fn feed_line(&mut self, line: &str) {
        let mut index = Some(0usize);
        while let Some(pos) = index {
            if pos >= line.len() {
                break;
            }
            index = self.token(line, pos);
        }
        while let Some(frame) = self.pending.pop() {
            self.stack.push(frame);
        }
    }

    fn token(&mut self, line: &str, index: usize) -> Option<usize> {
        match self.stack.last_mut() {
            Some(Frame::Block { closer }) => {
                let closer = *closer;
                let end = line[index..].find(closer).map(|rel| index + rel)?;
                self.stack.pop();
                Some(end + closer.len())
            }
            Some(Frame::String { closer, literal }) => {
                let closer_owned = closer.clone();
                let is_lit = *literal;
                let escapes = !is_lit && !self.rules.literal.contains(&closer_owned.as_str());
                let end = closes(line, index, &closer_owned, escapes);
                if end.is_some() {
                    self.stack.pop();
                }
                end
            }
            Some(Frame::Template) => {
                let bytes = line.as_bytes();
                if bytes[index] == b'\\' {
                    return Some(skip_escape(line, index));
                }
                if bytes[index] == b'`' {
                    self.stack.pop();
                    return Some(index + 1);
                }
                if !line[index..].starts_with("${") {
                    return Some(step_char(line, index));
                }
                self.stack.push(Frame::Expression { depth: 0 });
                Some(index + 2)
            }
            _ => self.code(line, index),
        }
    }

    fn code(&mut self, line: &str, index: usize) -> Option<usize> {
        if line[index..].starts_with(self.rules.line) {
            let allow_hash = if self.rules.line == "#" && index > 0 && self.rules.heredoc {
                line[..index]
                    .chars()
                    .next_back()
                    .is_some_and(|c| matches!(c, ' ' | '\t' | ';' | '|' | '&' | '('))
            } else {
                true
            };
            if allow_hash {
                return None;
            }
        }
        if let Some((open, closer)) = self.rules.block
            && line[index..].starts_with(open)
        {
            self.stack.push(Frame::Block { closer });
            return Some(index + open.len());
        }
        if self.rules.rust {
            let prev_is_word = index > 0
                && line[..index]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !prev_is_word
                && let Some(caps) = RUST_RAW_RE
                    .as_ref()
                    .and_then(|re| re.captures(&line[index..]))
                && let Some(whole) = caps.get(0)
            {
                let hashes = caps.get(1).map_or("", |m| m.as_str());
                self.stack.push(Frame::String {
                    closer: format!("\"{hashes}"),
                    literal: true,
                });
                return Some(index + whole.end());
            }
            if let Some(m) = RUST_CHAR_RE.as_ref().and_then(|re| re.find(&line[index..])) {
                return Some(index + m.end());
            }
        }
        for &triple in self.rules.triple {
            if line[index..].starts_with(triple) {
                let closer = if self.rules.lua_close {
                    "]]".to_owned()
                } else {
                    triple.to_owned()
                };
                self.stack.push(Frame::String {
                    closer,
                    literal: false,
                });
                return Some(index + triple.len());
            }
        }
        let ch = line[index..].chars().next()?;
        if let Some(Frame::Expression { depth }) = self.stack.last_mut() {
            if ch == '{' {
                *depth += 1;
            } else if ch == '}' {
                if *depth == 0 {
                    self.stack.pop();
                } else {
                    *depth -= 1;
                }
            }
        }
        if ch == '`' && self.rules.template {
            self.stack.push(Frame::Template);
            return Some(index + 1);
        }
        if self.rules.multi.contains(ch) {
            self.stack.push(Frame::String {
                closer: ch.to_string(),
                literal: false,
            });
            return Some(index + ch.len_utf8());
        }
        if self.rules.single.contains(ch) {
            let quote_str = ch.to_string();
            return Some(
                closes(line, index + ch.len_utf8(), &quote_str, true).unwrap_or(line.len()),
            );
        }
        if ch == '\\' {
            return Some(skip_escape(line, index));
        }
        if !self.rules.heredoc
            || !line[index..].starts_with("<<")
            || line[index..].starts_with("<<<")
        {
            return Some(index + ch.len_utf8());
        }
        let Some(caps) = HEREDOC_RE
            .as_ref()
            .and_then(|re| re.captures(&line[index..]))
        else {
            return Some(index + 2);
        };
        let whole = caps.get(0)?;
        let terminator = caps
            .get(2)
            .or_else(|| caps.get(3))
            .or_else(|| caps.get(4))
            .map_or("", |m| m.as_str())
            .to_owned();
        let style = caps.get(1).map_or("", |m| m.as_str()).to_owned();
        self.pending.push(Frame::Heredoc { terminator, style });
        Some(index + whole.end())
    }
}

/// Returns zero-based physical line indices starting inside multi-line literals or heredocs.
#[must_use]
pub fn verbatim_lines(text: &str, extension: &str) -> BTreeSet<usize> {
    let lines: Vec<&str> = text.split('\n').collect();
    if extension == ".yaml" || extension == ".yml" {
        return block_scalar_lines(&lines);
    }
    let Some(rules) = rules_for(extension) else {
        return BTreeSet::new();
    };
    let mut verbatim = BTreeSet::new();
    let mut lexer = Lexer::new(rules);
    for (index, &line) in lines.iter().enumerate() {
        let top = lexer.stack.last();
        if matches!(
            top,
            Some(Frame::String { .. } | Frame::Template | Frame::Heredoc { .. })
        ) {
            verbatim.insert(index);
        }
        if let Some(Frame::Heredoc { terminator, style }) = top {
            let candidate = if style == "~" {
                line.trim()
            } else if style.is_empty() {
                line
            } else {
                line.trim_start_matches('\t')
            };
            if candidate == terminator {
                lexer.stack.pop();
            }
        } else {
            lexer.feed_line(line);
        }
    }
    verbatim
}
