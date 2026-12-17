//! Shell command-line splitter matching Claude Code compound-command rules.

use regex::Regex;
use std::sync::LazyLock;

/// Structured result of splitting a shell command line into simple commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitCommand {
    /// Text of every simple command, including nested substitutions/subshells, without leading assignments, keywords, or wrappers.
    pub commands: Vec<String>,
    /// Unquoted argv word list corresponding to each entry in `commands`.
    pub words: Vec<Vec<String>>,
    /// Unquoted leading assignments, keywords, and wrappers stripped from each entry.
    pub prefixes: Vec<Vec<String>>,
    /// Whether the command performs shell variable expansion or command substitution.
    pub expands: bool,
}

static ASSIGNMENT_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*\+?=").ok());

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        "!" | "{"
            | "}"
            | "if"
            | "then"
            | "elif"
            | "else"
            | "fi"
            | "while"
            | "until"
            | "do"
            | "done"
    )
}

fn is_assignment(word: &str) -> bool {
    ASSIGNMENT_RE.as_ref().is_some_and(|re| re.is_match(word))
}

fn skip_options(rest: &[&str]) -> usize {
    rest.iter()
        .position(|word| !word.starts_with('-'))
        .unwrap_or(rest.len())
}

fn skip_timeout(rest: &[&str]) -> usize {
    let mut index = 0usize;
    while let Some(word) = rest.get(index) {
        if !word.starts_with('-') {
            break;
        }
        index += if *word == "-s" || *word == "-k" { 2 } else { 1 };
    }
    index + 1
}

fn wrapper_skip(name: &str, rest: &[&str]) -> Option<usize> {
    match name {
        "time" | "nohup" | "noglob" | "builtin" | "stdbuf" => Some(skip_options(rest)),
        "command" => {
            if matches!(rest.first().copied(), Some("-v" | "-V")) {
                None
            } else {
                Some(skip_options(rest))
            }
        }
        "nice" => {
            if rest.first().copied() == Some("-n") {
                Some(2)
            } else {
                Some(skip_options(rest))
            }
        }
        "timeout" => Some(skip_timeout(rest)),
        "xargs" => {
            if rest.first().is_some_and(|w| w.starts_with('-')) {
                None
            } else {
                Some(0)
            }
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy)]
struct WordSpan {
    start: usize,
    end: usize,
}

#[derive(Debug)]
struct Unsplittable;

struct Scanner<'a> {
    source: &'a str,
    bytes: &'a [u8],
    position: usize,
    commands: Vec<String>,
    words: Vec<Vec<String>>,
    prefixes: Vec<Vec<String>>,
    expands: bool,
}

impl<'a> Scanner<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            position: 0,
            commands: Vec::new(),
            words: Vec::new(),
            prefixes: Vec::new(),
            expands: false,
        }
    }

    fn byte_at(&self, idx: usize) -> Option<u8> {
        self.bytes.get(idx).copied()
    }

    fn advance_char(&mut self) {
        if let Some(ch) = self.source[self.position..].chars().next() {
            self.position += ch.len_utf8();
        }
    }

    fn advance_escape(&mut self) {
        self.position += 1;
        if self.position < self.bytes.len() {
            self.advance_char();
        }
    }

    fn scan(&mut self, closing: Option<u8>) -> Result<(), Unsplittable> {
        let mut words: Vec<WordSpan> = Vec::new();
        let mut word_start: Option<usize> = None;
        let mut pending_operator = false;
        let mut heredocs: Vec<String> = Vec::new();

        let end_word = |pos: usize, ws: &mut Option<usize>, out: &mut Vec<WordSpan>| {
            if let Some(start) = ws.take() {
                out.push(WordSpan { start, end: pos });
            }
        };

        while self.position < self.bytes.len() {
            let b = self.bytes[self.position];
            let next = self.byte_at(self.position + 1);
            if closing == Some(b) {
                end_word(self.position, &mut word_start, &mut words);
                self.emit(&words);
                if pending_operator {
                    return Err(Unsplittable);
                }
                self.position += 1;
                return Ok(());
            }
            if matches!(b, b' ' | b'\t' | b'\r') {
                end_word(self.position, &mut word_start, &mut words);
                self.position += 1;
            } else if b == b'#' && word_start.is_none() {
                match self.source[self.position..].find('\n') {
                    Some(nl) => self.position += nl,
                    None => self.position = self.bytes.len(),
                }
            } else if b == b'\n' {
                end_word(self.position, &mut word_start, &mut words);
                self.emit(&words);
                if !words.is_empty() {
                    pending_operator = false;
                }
                words.clear();
                self.position += 1;
                for delimiter in heredocs.drain(..) {
                    self.skip_heredoc(&delimiter);
                }
            } else if self.source[self.position..].starts_with("<<<") {
                word_start.get_or_insert(self.position);
                self.position += 3;
            } else if b == b'<' && next == Some(b'<') {
                end_word(self.position, &mut word_start, &mut words);
                heredocs.push(self.heredoc_delimiter()?);
            } else if (b == b'&' && next == Some(b'>'))
                || ((b == b'>' || b == b'<') && next == Some(b'&'))
            {
                word_start.get_or_insert(self.position);
                self.position += 2;
            } else if matches!(b, b';' | b'&' | b'|') {
                end_word(self.position, &mut word_start, &mut words);
                self.emit(&words);
                words.clear();
                let is_double =
                    (b == b'&' && next == Some(b'&')) || (b == b'|' && next == Some(b'|'));
                pending_operator = is_double;
                self.position += if is_double || (b == b'|' && next == Some(b'&')) {
                    2
                } else {
                    1
                };
            } else if b == b'(' {
                end_word(self.position, &mut word_start, &mut words);
                self.emit(&words);
                words.clear();
                self.position += 1;
                self.scan(Some(b')'))?;
                pending_operator = false;
            } else if b == b')' {
                end_word(self.position, &mut word_start, &mut words);
                self.emit(&words);
                if !words.is_empty() {
                    pending_operator = false;
                }
                words.clear();
                self.position += 1;
            } else {
                word_start.get_or_insert(self.position);
                self.word(b)?;
            }
        }

        if closing.is_some() {
            return Err(Unsplittable);
        }
        end_word(self.position, &mut word_start, &mut words);
        self.emit(&words);
        if !words.is_empty() {
            pending_operator = false;
        }
        if pending_operator {
            return Err(Unsplittable);
        }
        Ok(())
    }

    fn word(&mut self, ch: u8) -> Result<(), Unsplittable> {
        if ch == b'\\' {
            self.advance_escape();
            Ok(())
        } else if ch == b'\'' {
            self.skip_to(b'\'')
        } else if ch == b'"' {
            self.double_quoted()
        } else if ch == b'$' && self.byte_at(self.position + 1) == Some(b'\'') {
            self.ansi_quoted()
        } else if !self.expansion()? {
            self.advance_char();
            Ok(())
        } else {
            Ok(())
        }
    }

    fn expansion(&mut self) -> Result<bool, Unsplittable> {
        let Some(b) = self.byte_at(self.position) else {
            return Ok(false);
        };
        let next = self.byte_at(self.position + 1);
        if b == b'`' {
            self.expands = true;
            self.position += 1;
            self.scan(Some(b'`'))?;
            return Ok(true);
        }
        if b != b'$' {
            return Ok(false);
        }
        let Some(n) = next else {
            return Ok(false);
        };
        if n == b'(' {
            if self.arithmetic()? {
                return Ok(true);
            }
            self.expands = true;
            self.position += 2;
            self.scan(Some(b')'))?;
            return Ok(true);
        }
        if n.is_ascii_alphanumeric() || matches!(n, b'_' | b'{' | b'@' | b'*' | b'?' | b'#' | b'!')
        {
            self.expands = true;
        }
        Ok(false)
    }

    fn arithmetic(&mut self) -> Result<bool, Unsplittable> {
        if !self.source[self.position..].starts_with("$((") {
            return Ok(false);
        }
        let start = self.position;
        let found = self.commands.len();
        self.position += 3;
        let mut depth = 0usize;
        while self.position < self.bytes.len() {
            let b = self.bytes[self.position];
            if b == b'(' {
                depth += 1;
            } else if b == b')' && depth > 0 {
                depth -= 1;
            } else if b == b')' {
                break;
            }
            if !self.expansion()? {
                self.advance_char();
            }
        }
        if self.source[self.position..].starts_with("))") {
            self.position += 2;
            self.expands = true;
            return Ok(true);
        }
        self.position = start;
        self.commands.truncate(found);
        self.words.truncate(found);
        self.prefixes.truncate(found);
        Ok(false)
    }

    fn skip_to(&mut self, quote: u8) -> Result<(), Unsplittable> {
        let slice = &self.source[self.position + 1..];
        let Some(rel) = slice.find(quote as char) else {
            return Err(Unsplittable);
        };
        self.position += 1 + rel + 1;
        Ok(())
    }

    fn ansi_quoted(&mut self) -> Result<(), Unsplittable> {
        self.position += 2;
        while self.position < self.bytes.len() {
            let b = self.bytes[self.position];
            if b == b'\\' {
                self.advance_escape();
            } else {
                self.advance_char();
                if b == b'\'' {
                    return Ok(());
                }
            }
        }
        Err(Unsplittable)
    }

    fn double_quoted(&mut self) -> Result<(), Unsplittable> {
        self.position += 1;
        while self.position < self.bytes.len() {
            let b = self.bytes[self.position];
            if b == b'"' {
                self.position += 1;
                return Ok(());
            }
            if b == b'\\' {
                self.advance_escape();
            } else if !self.expansion()? {
                self.advance_char();
            }
        }
        Err(Unsplittable)
    }

    fn heredoc_delimiter(&mut self) -> Result<String, Unsplittable> {
        let rest = &self.source[self.position..];
        // Handle quoted vs unquoted delimiter safely without regex backreference \1.
        let mut idx = 2usize; // after "<<"
        if rest.as_bytes().get(idx) == Some(&b'-') {
            idx += 1;
        }
        while rest
            .as_bytes()
            .get(idx)
            .is_some_and(|b| *b == b' ' || *b == b'\t')
        {
            idx += 1;
        }
        let quote = rest
            .as_bytes()
            .get(idx)
            .copied()
            .filter(|b| *b == b'"' || *b == b'\'');
        if quote.is_some() {
            idx += 1;
        }
        let delim_start = idx;
        while let Some(b) = rest.as_bytes().get(idx).copied() {
            if b.is_ascii_whitespace()
                || matches!(
                    b,
                    b'"' | b'\'' | b';' | b'&' | b'|' | b'<' | b'>' | b'(' | b')'
                )
            {
                break;
            }
            idx += 1;
        }
        let delim = &rest[delim_start..idx];
        if delim.is_empty() {
            return Err(Unsplittable);
        }
        if let Some(q) = quote {
            if rest.as_bytes().get(idx) != Some(&q) {
                return Err(Unsplittable);
            }
            idx += 1;
        }
        self.position += idx;
        Ok(delim.strip_prefix('\\').unwrap_or(delim).to_owned())
    }

    fn skip_heredoc(&mut self, delimiter: &str) {
        while self.position < self.bytes.len() {
            let line_end = self.source[self.position..]
                .find('\n')
                .map_or(self.bytes.len(), |nl| self.position + nl);
            let line = self.source[self.position..line_end].trim_start_matches('\t');
            self.position = (line_end + 1).min(self.bytes.len());
            if line == delimiter {
                return;
            }
        }
    }

    fn emit(&mut self, words: &[WordSpan]) {
        let texts: Vec<&str> = words.iter().map(|w| &self.source[w.start..w.end]).collect();
        let mut index = 0usize;
        loop {
            let Some(text) = texts.get(index).copied() else {
                return;
            };
            if is_keyword(text) || is_assignment(text) {
                index += 1;
                continue;
            }
            let Some(skip) = wrapper_skip(text, &texts[index + 1..]) else {
                break;
            };
            if index + 1 + skip >= texts.len() {
                break;
            }
            index += 1 + skip;
        }
        let (Some(first), Some(last)) = (words.get(index), words.last()) else {
            return;
        };
        self.commands
            .push(self.source[first.start..last.end].to_owned());
        self.words
            .push(texts[index..].iter().map(|t| unquoted(t)).collect());
        self.prefixes
            .push(texts[..index].iter().map(|t| unquoted(t)).collect());
    }
}

fn ansi_text(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\'') => out.push('\''),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn unquoted(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut rest = word;
    while !rest.is_empty() {
        if let Some(after_ansi) = rest.strip_prefix("$'") {
            let mut body = String::new();
            let mut chars = after_ansi.char_indices();
            let mut end_idx = after_ansi.len();
            let mut closed = false;
            while let Some((i, c)) = chars.next() {
                if c == '\\' {
                    body.push('\\');
                    if let Some((_, nc)) = chars.next() {
                        body.push(nc);
                    }
                } else if c == '\'' {
                    end_idx = i + 1;
                    closed = true;
                    break;
                } else {
                    body.push(c);
                }
            }
            if closed {
                out.push_str(&ansi_text(&body));
                rest = &after_ansi[end_idx..];
                continue;
            }
        }
        if let Some(after_sq) = rest.strip_prefix('\'')
            && let Some(close) = after_sq.find('\'')
        {
            out.push_str(&after_sq[..close]);
            rest = &after_sq[close + 1..];
            continue;
        }
        if let Some(after_dq) = rest.strip_prefix('"') {
            let mut inner = String::new();
            let mut chars = after_dq.char_indices();
            let mut end_idx = after_dq.len();
            let mut closed = false;
            while let Some((i, c)) = chars.next() {
                if c == '\\' {
                    if let Some((_, nc)) = chars.next() {
                        if matches!(nc, '$' | '`' | '"' | '\\' | '\n') {
                            inner.push(nc);
                        } else {
                            inner.push('\\');
                            inner.push(nc);
                        }
                    } else {
                        inner.push('\\');
                    }
                } else if c == '"' {
                    end_idx = i + 1;
                    closed = true;
                    break;
                } else {
                    inner.push(c);
                }
            }
            if closed {
                out.push_str(&inner);
                rest = &after_dq[end_idx..];
                continue;
            }
        }
        if let Some(after_bs) = rest.strip_prefix('\\')
            && let Some(c) = after_bs.chars().next()
        {
            out.push(c);
            rest = &after_bs[c.len_utf8()..];
            continue;
        }
        if let Some(c) = rest.chars().next() {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Splits a shell command line into simple commands, or returns `None` if syntactically unsplittable.
#[must_use]
pub fn split_command(command: &str) -> Option<SplitCommand> {
    let mut scanner = Scanner::new(command);
    scanner.scan(None).ok()?;
    Some(SplitCommand {
        commands: scanner.commands,
        words: scanner.words,
        prefixes: scanner.prefixes,
        expands: scanner.expands,
    })
}
