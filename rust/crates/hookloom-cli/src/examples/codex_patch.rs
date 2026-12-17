//! Rebuilds file contents a Codex `apply_patch` call would produce so hooks inspect whole files before and after.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// One file modification reconstructed from an `apply_patch` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Path named inside the patch header.
    pub path: String,
    /// Full file text prior to the patch (empty for newly added files).
    pub before: String,
    /// Full file text after applying the patch (empty for deleted files).
    pub after: String,
}

/// Failure reconstructing patch hunks against on-disk files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchError {
    /// Explanation why the patch could not be rebuilt.
    pub message: String,
}

impl PatchError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PatchError {}

fn normalize_loose_punctuation(line: &str) -> String {
    let trimmed = line.trim();
    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            '\u{2010}'..='\u{2015}' | '\u{2212}' => out.push('-'),
            '\u{2018}'..='\u{201B}' => out.push('\''),
            '\u{201C}'..='\u{201F}' => out.push('"'),
            '\u{00A0}' | '\u{2002}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => {
                out.push(' ');
            }
            other => out.push(other),
        }
    }
    out
}

fn line_matches(level: usize, actual: &str, expected: &str) -> bool {
    match level {
        0 => actual == expected,
        1 => actual.trim_end() == expected.trim_end(),
        2 => actual.trim() == expected.trim(),
        _ => normalize_loose_punctuation(actual) == normalize_loose_punctuation(expected),
    }
}

fn seek(lines: &[String], pattern: &[String], start: usize, at_end: bool) -> Option<usize> {
    if pattern.is_empty() {
        return Some(start);
    }
    if lines.len() < pattern.len() {
        return None;
    }
    let first = if at_end {
        start.max(lines.len() - pattern.len())
    } else {
        start
    };
    let max_pos = lines.len() - pattern.len();
    for level in 0..4 {
        for pos in first..=max_pos {
            if pattern
                .iter()
                .enumerate()
                .all(|(offset, expected)| line_matches(level, &lines[pos + offset], expected))
            {
                return Some(pos);
            }
        }
    }
    None
}

fn clean_resolve(cwd: &Path, name: &str) -> PathBuf {
    let raw = if Path::new(name).is_absolute() {
        PathBuf::from(name)
    } else {
        cwd.join(name)
    };
    let mut out = PathBuf::new();
    for comp in raw.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            other => out.push(other),
        }
    }
    out
}

struct Hunk {
    anchor: Option<String>,
    old: Vec<String>,
    replacement: Vec<String>,
    kept: Vec<(usize, usize)>,
    at_end: bool,
}

struct Patch<'a> {
    lines: Vec<String>,
    index: usize,
    staged: HashMap<PathBuf, Option<String>>,
    cwd: &'a Path,
    changes: Vec<FileChange>,
}

impl<'a> Patch<'a> {
    fn new(text: &str, cwd: &'a Path) -> Result<Self, PatchError> {
        let trimmed_trailing = text
            .strip_suffix("\r\n")
            .or_else(|| text.strip_suffix('\n'))
            .unwrap_or(text);
        let lines: Vec<String> = trimmed_trailing
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned())
            .collect();
        if lines.first().map(String::as_str) != Some("*** Begin Patch")
            || lines.last().map(String::as_str) != Some("*** End Patch")
        {
            return Err(PatchError::new("invalid patch envelope"));
        }
        Ok(Self {
            lines,
            index: 1,
            staged: HashMap::new(),
            cwd,
            changes: Vec::new(),
        })
    }

    fn apply(mut self) -> Result<Vec<FileChange>, PatchError> {
        while self.index < self.lines.len().saturating_sub(1) {
            let header = self.take();
            if let Some(name) = header.strip_prefix("*** Add File: ") {
                let name = name.to_owned();
                self.add(&name)?;
            } else if let Some(name) = header.strip_prefix("*** Delete File: ") {
                let name = name.to_owned();
                self.remove(&name)?;
            } else if let Some(name) = header.strip_prefix("*** Update File: ") {
                let name = name.to_owned();
                self.update(&name)?;
            } else {
                return Err(PatchError::new("unsupported patch operation"));
            }
        }
        Ok(self.changes)
    }

    fn next_line(&self) -> Option<&str> {
        if self.index < self.lines.len().saturating_sub(1) {
            self.lines.get(self.index).map(String::as_str)
        } else {
            None
        }
    }

    fn take(&mut self) -> String {
        let line = self.lines.get(self.index).cloned().unwrap_or_default();
        self.index += 1;
        line
    }

    fn read_file(&self, name: &str) -> Result<Option<String>, PatchError> {
        let path = clean_resolve(self.cwd, name);
        if let Some(staged) = self.staged.get(&path) {
            return Ok(staged.clone());
        }
        match fs::read_to_string(&path) {
            Ok(content) => Ok(Some(content)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(PatchError::new(err.to_string())),
        }
    }

    fn existing(&self, name: &str) -> Result<String, PatchError> {
        self.read_file(name)?
            .ok_or_else(|| PatchError::new(format!("{name} does not exist")))
    }

    fn add(&mut self, name: &str) -> Result<(), PatchError> {
        let mut added = Vec::new();
        while self
            .next_line()
            .is_some_and(|line| !line.starts_with("*** "))
        {
            let line = self.take();
            let Some(rest) = line.strip_prefix('+') else {
                return Err(PatchError::new("invalid added file line"));
            };
            added.push(rest.to_owned());
        }
        let before = self.read_file(name)?.unwrap_or_default();
        let after = if added.is_empty() {
            String::new()
        } else {
            format!("{}\n", added.join("\n"))
        };
        self.changes.push(FileChange {
            path: name.to_owned(),
            before,
            after: after.clone(),
        });
        self.staged
            .insert(clean_resolve(self.cwd, name), Some(after));
        Ok(())
    }

    fn remove(&mut self, name: &str) -> Result<(), PatchError> {
        let before = self.existing(name)?;
        self.changes.push(FileChange {
            path: name.to_owned(),
            before,
            after: String::new(),
        });
        self.staged.insert(clean_resolve(self.cwd, name), None);
        Ok(())
    }

    fn hunk(&mut self, first: bool) -> Result<Hunk, PatchError> {
        let next = self.next_line().unwrap_or("");
        let marker = if next.starts_with("@@") {
            let owned = next.to_owned();
            self.index += 1;
            owned
        } else if first && next.starts_with([' ', '+', '-']) {
            "@@".to_owned()
        } else {
            return Err(PatchError::new("invalid patch hunk header"));
        };

        let mut old = Vec::new();
        let mut replacement = Vec::new();
        let mut kept = Vec::new();
        while let Some(peek) = self.next_line()
            && !peek.starts_with("@@")
            && !peek.starts_with("*** ")
        {
            let line = self.take();
            let mut chars = line.chars();
            let kind = chars.next();
            let body = chars.as_str();
            if !matches!(kind, Some(' ' | '+' | '-')) {
                return Err(PatchError::new("invalid patch hunk line"));
            }
            if kind == Some(' ') {
                kept.push((old.len(), replacement.len()));
            }
            if kind != Some('+') {
                old.push(body.to_owned());
            }
            if kind != Some('-') {
                replacement.push(body.to_owned());
            }
        }
        let at_end = self.next_line() == Some("*** End of File");
        if at_end {
            self.index += 1;
        }
        let anchor = if marker == "@@" {
            None
        } else {
            Some(marker.strip_prefix("@@ ").unwrap_or(&marker).to_owned())
        };
        Ok(Hunk {
            anchor,
            old,
            replacement,
            kept,
            at_end,
        })
    }

    fn update(&mut self, name: &str) -> Result<(), PatchError> {
        let before = self.existing(name)?;
        let rows: Vec<&str> = before.split_inclusive('\n').collect();
        let original: Vec<String> = rows
            .iter()
            .map(|row| {
                row.strip_suffix("\r\n")
                    .or_else(|| row.strip_suffix('\n'))
                    .unwrap_or(row)
                    .to_owned()
            })
            .collect();
        let ending = if rows
            .iter()
            .find(|row| row.ends_with('\n'))
            .is_some_and(|row| row.ends_with("\r\n"))
        {
            "\r\n"
        } else {
            "\n"
        };
        let complete: Vec<String> = rows
            .iter()
            .map(|row| {
                if row.ends_with('\n') {
                    (*row).to_owned()
                } else {
                    format!("{row}{ending}")
                }
            })
            .collect();

        let mut output: Vec<String> = Vec::new();
        let mut position = 0usize;
        let target = if let Some(move_line) = self
            .next_line()
            .and_then(|l| l.strip_prefix("*** Move to: "))
            .map(str::to_owned)
        {
            self.take();
            move_line
        } else {
            name.to_owned()
        };

        let mut first = true;
        while self
            .next_line()
            .is_some_and(|peek| !peek.starts_with("*** "))
        {
            let mut hunk = self.hunk(first)?;
            first = false;
            if let Some(anchor) = hunk.anchor {
                let anchor_slice = [anchor];
                let found = seek(&original, &anchor_slice, position, false)
                    .ok_or_else(|| PatchError::new("patch anchor does not match"))?;
                output.extend(complete[position..=found].iter().cloned());
                position = found + 1;
            }

            let mut located = if hunk.old.is_empty() {
                Some(original.len())
            } else {
                seek(&original, &hunk.old, position, hunk.at_end).or_else(|| {
                    if hunk.at_end {
                        seek(&original, &hunk.old, position, false)
                    } else {
                        None
                    }
                })
            };

            if located.is_none() && hunk.old.last().is_some_and(String::is_empty) {
                hunk.old.pop();
                if hunk.replacement.last().is_some_and(String::is_empty) {
                    hunk.replacement.pop();
                }
                located = if hunk.old.is_empty() {
                    Some(original.len())
                } else {
                    seek(&original, &hunk.old, position, hunk.at_end).or_else(|| {
                        if hunk.at_end {
                            seek(&original, &hunk.old, position, false)
                        } else {
                            None
                        }
                    })
                };
            }

            let matched = located.ok_or_else(|| PatchError::new("patch context does not match"))?;
            let mut written: Vec<String> = hunk
                .replacement
                .iter()
                .map(|line| format!("{line}{ending}"))
                .collect();
            for (from, to) in hunk.kept {
                if from < hunk.old.len()
                    && to < written.len()
                    && let Some(source) = complete.get(matched + from)
                {
                    written[to] = source.clone();
                }
            }
            output.extend(complete[position..matched].iter().cloned());
            output.extend(written);
            position = matched + hunk.old.len();
        }
        output.extend(complete[position..].iter().cloned());
        let after = output.concat();

        self.changes.push(FileChange {
            path: target.clone(),
            before,
            after: after.clone(),
        });
        if target != name {
            self.staged.insert(clean_resolve(self.cwd, name), None);
        }
        self.staged
            .insert(clean_resolve(self.cwd, &target), Some(after));
        Ok(())
    }
}

/// Returns the affected file states (`before` and `after`) produced by applying `patch` against `cwd`.
pub fn patch_changes(patch: &str, cwd: &Path) -> Result<Vec<FileChange>, PatchError> {
    Patch::new(patch, cwd)?.apply()
}
