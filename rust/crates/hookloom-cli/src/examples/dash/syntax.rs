//! Comment and string delimiters per programming language, telling comments apart from string literals.

/// Comment and string-literal rules used by [`super::check::check_file`].
#[derive(Debug, Clone, Copy)]
pub struct Syntax {
    /// Single-line comment openers (`//`, `#`, `--`, `;`, `%`, `"`).
    pub line_comments: &'static [&'static str],
    /// Multi-line block comment `(open, close)` pairs.
    pub block_comments: &'static [(&'static str, &'static str)],
    /// Quote delimiter paired with whether `\` escapes inside that quote.
    pub strings: &'static [(&'static str, bool)],
    /// String quotes permitted to span physical lines without closing.
    pub multiline: &'static [&'static str],
    /// Whether `'x'` character literals count only within a short single-character span (preserving Rust lifetimes).
    pub character_literals: bool,
    /// Whether line comment openers only activate at column 0 or after whitespace (as `#` does in shell).
    pub comment_needs_space: bool,
}

const SLASHES_LINE: &[&str] = &["//"];
const SLASHES_BLOCK: &[(&str, &str)] = &[("/*", "*/")];
const QUOTES: &[(&str, bool)] = &[("\"", true), ("'", true)];

const NONE: Syntax = Syntax {
    line_comments: &[],
    block_comments: &[],
    strings: &[],
    multiline: &[],
    character_literals: false,
    comment_needs_space: false,
};

const C_LIKE: Syntax = Syntax {
    line_comments: SLASHES_LINE,
    block_comments: SLASHES_BLOCK,
    strings: QUOTES,
    multiline: &[],
    character_literals: true,
    comment_needs_space: false,
};

const GO: Syntax = Syntax {
    line_comments: SLASHES_LINE,
    block_comments: SLASHES_BLOCK,
    strings: &[("`", false), ("\"", true), ("'", true)],
    multiline: &["`"],
    character_literals: true,
    comment_needs_space: false,
};

const TRIPLE_QUOTED: Syntax = Syntax {
    line_comments: SLASHES_LINE,
    block_comments: SLASHES_BLOCK,
    strings: &[("\"\"\"", true), ("\"", true), ("'", true)],
    multiline: &["\"\"\""],
    character_literals: true,
    comment_needs_space: false,
};

const DART: Syntax = Syntax {
    line_comments: SLASHES_LINE,
    block_comments: SLASHES_BLOCK,
    strings: &[("\"\"\"", true), ("'''", true), ("\"", true), ("'", true)],
    multiline: &["\"\"\"", "'''"],
    character_literals: false,
    comment_needs_space: false,
};

const JAVASCRIPT: Syntax = Syntax {
    line_comments: SLASHES_LINE,
    block_comments: SLASHES_BLOCK,
    strings: &[("`", true), ("\"", true), ("'", true)],
    multiline: &["`"],
    character_literals: false,
    comment_needs_space: false,
};

const CSS: Syntax = Syntax {
    line_comments: &[],
    block_comments: SLASHES_BLOCK,
    strings: QUOTES,
    multiline: &[],
    character_literals: false,
    comment_needs_space: false,
};

const SCSS: Syntax = Syntax {
    line_comments: SLASHES_LINE,
    block_comments: SLASHES_BLOCK,
    strings: QUOTES,
    multiline: &[],
    character_literals: false,
    comment_needs_space: false,
};

const PHP: Syntax = Syntax {
    line_comments: &["//", "#"],
    block_comments: SLASHES_BLOCK,
    strings: QUOTES,
    multiline: &["\"", "'"],
    character_literals: false,
    comment_needs_space: false,
};

const SHELL: Syntax = Syntax {
    line_comments: &["#"],
    block_comments: &[],
    strings: &[("\"", true), ("'", false)],
    multiline: &["\"", "'"],
    character_literals: false,
    comment_needs_space: true,
};

const HASH: Syntax = Syntax {
    line_comments: &["#"],
    block_comments: &[],
    strings: QUOTES,
    multiline: &[],
    character_literals: false,
    comment_needs_space: true,
};

/// Syntax rules for Python files and `python*` interpreters.
pub const PYTHON: Syntax = Syntax {
    line_comments: &["#"],
    block_comments: &[],
    strings: &[("\"\"\"", true), ("'''", true), ("\"", true), ("'", true)],
    multiline: &["\"\"\"", "'''"],
    character_literals: false,
    comment_needs_space: false,
};

const NIX: Syntax = Syntax {
    line_comments: &["#"],
    block_comments: SLASHES_BLOCK,
    strings: &[("''", false), ("\"", true)],
    multiline: &["''", "\""],
    character_literals: false,
    comment_needs_space: true,
};

const INI: Syntax = Syntax {
    line_comments: &["#", ";"],
    block_comments: &[],
    strings: &[],
    multiline: &[],
    character_literals: false,
    comment_needs_space: true,
};

const SQL: Syntax = Syntax {
    line_comments: &["--"],
    block_comments: SLASHES_BLOCK,
    strings: &[("'", false), ("\"", false)],
    multiline: &["'", "\""],
    character_literals: false,
    comment_needs_space: false,
};

const LUA: Syntax = Syntax {
    line_comments: &["--"],
    block_comments: &[("--[[", "]]")],
    strings: &[("[[", false), ("\"", true), ("'", true)],
    multiline: &["[["],
    character_literals: false,
    comment_needs_space: false,
};

const HASKELL: Syntax = Syntax {
    line_comments: &["--"],
    block_comments: &[("{-", "-}")],
    strings: &[("\"", true)],
    multiline: &[],
    character_literals: true,
    comment_needs_space: false,
};

const LISP: Syntax = Syntax {
    line_comments: &[";"],
    block_comments: &[("#|", "|#")],
    strings: &[("\"", true)],
    multiline: &["\""],
    character_literals: false,
    comment_needs_space: false,
};

const ERLANG: Syntax = Syntax {
    line_comments: &["%"],
    block_comments: &[],
    strings: &[("\"", true)],
    multiline: &[],
    character_literals: true,
    comment_needs_space: false,
};

const VIM: Syntax = Syntax {
    line_comments: &["\""],
    block_comments: &[],
    strings: &[],
    multiline: &[],
    character_literals: false,
    comment_needs_space: true,
};

/// Returns syntax rules associated with lowercase dotted file `extension`.
#[must_use]
pub fn by_extension(extension: &str) -> Option<&'static Syntax> {
    match extension {
        ".c" | ".h" | ".cpp" | ".hpp" | ".cc" | ".cxx" | ".hh" | ".m" | ".mm" | ".java" | ".cs"
        | ".rs" | ".zig" | ".proto" | ".glsl" | ".hlsl" | ".wgsl" => Some(&C_LIKE),
        ".go" => Some(&GO),
        ".kt" | ".kts" | ".swift" | ".scala" | ".sc" | ".groovy" | ".gradle" => {
            Some(&TRIPLE_QUOTED)
        }
        ".dart" => Some(&DART),
        ".ts" | ".tsx" | ".js" | ".jsx" | ".mjs" | ".cjs" | ".mts" | ".cts" | ".jsonc"
        | ".json5" => Some(&JAVASCRIPT),
        ".css" => Some(&CSS),
        ".scss" | ".less" | ".sass" => Some(&SCSS),
        ".php" => Some(&PHP),
        ".sh" | ".bash" | ".zsh" | ".fish" | ".ksh" | ".bats" | ".envrc" => Some(&SHELL),
        ".rb" | ".yaml" | ".yml" | ".toml" | ".r" | ".pl" | ".pm" | ".tf" | ".tfvars" | ".hcl"
        | ".cmake" | ".mk" | ".mak" | ".dockerfile" | ".containerfile" | ".nu" | ".jl" | ".ex"
        | ".exs" | ".cr" | ".awk" | ".sed" | ".ps1" | ".psm1" | ".gitignore" | ".gitattributes"
        | ".editorconfig" | ".properties" | ".cfg" | ".conf" | ".coffee" | ".tcl" => Some(&HASH),
        ".nix" => Some(&NIX),
        ".ini" | ".desktop" | ".service" => Some(&INI),
        ".sql" => Some(&SQL),
        ".lua" => Some(&LUA),
        ".hs" | ".lhs" | ".elm" | ".purs" => Some(&HASKELL),
        ".lisp" | ".lsp" | ".cl" | ".el" | ".scm" | ".ss" | ".rkt" | ".clj" | ".cljs" | ".cljc"
        | ".edn" | ".fnl" | ".asm" | ".s" => Some(&LISP),
        ".erl" | ".hrl" => Some(&ERLANG),
        ".vim" => Some(&VIM),
        _ => None,
    }
}

/// Returns syntax rules associated with exact file basename `name`.
#[must_use]
pub fn by_name(name: &str) -> Option<&'static Syntax> {
    match name {
        "Makefile" | "makefile" | "GNUmakefile" | "Dockerfile" | "Containerfile" | "Gemfile"
        | "Rakefile" | "Brewfile" | "Vagrantfile" | "Procfile" | "CODEOWNERS" | ".gitignore"
        | ".gitattributes" | ".dockerignore" | ".npmrc" | ".editorconfig" | ".bashrc"
        | ".zshrc" | ".profile" | ".bash_profile" | ".zprofile" | ".zshenv" => Some(&HASH),
        _ => None,
    }
}

/// Returns syntax rules matched by a `#!` interpreter prefix (`sh`, `bash`, `node`, `ruby`, etc.).
#[must_use]
pub fn by_interpreter(interpreter: &str) -> Option<&'static Syntax> {
    for prefix in ["sh", "bash", "zsh", "dash", "ksh", "fish"] {
        if interpreter.starts_with(prefix) {
            return Some(&SHELL);
        }
    }
    for prefix in ["node", "deno", "bun", "tsx"] {
        if interpreter.starts_with(prefix) {
            return Some(&JAVASCRIPT);
        }
    }
    for prefix in ["ruby", "perl", "Rscript"] {
        if interpreter.starts_with(prefix) {
            return Some(&HASH);
        }
    }
    None
}

#[allow(dead_code)]
fn _unused_none() -> Syntax {
    NONE
}
