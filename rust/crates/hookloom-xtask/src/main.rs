//! Pure-Rust build tasks for `Mearman/hookloom`:
//! schema emission, deterministic plugin manifest generation/stamping, and repository hygiene checks.
//!
//! Usage:
//!   `cargo run --package hookloom-xtask -- schema [--check]`
//!   `cargo run --package hookloom-xtask -- manifests [--check | --stamp]`
//!   `cargo run --package hookloom-xtask -- hygiene`
//!   `cargo run --package hookloom-xtask -- set-version <version>`
//!   `cargo run --package hookloom-xtask -- package <binaries-dir> <out-dir>`
//!   `cargo run --package hookloom-xtask -- smoke <package-dir> <version>`

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hookloom_core::events::{Harness, all_known_events, event_contract, event_names};
use serde_json::{Map, Value, json};

mod release;

const CANONICAL_REGISTRY_SCHEMA_ID: &str =
    "https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/registry.schema.json";

const DRAFT_2020_12: &str = "https://json-schema.org/draft/2020-12/schema";

const ALL_EVENTS: [&str; 39] = [
    "SessionStart",
    "Setup",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "PreSkillShellCommand",
    "PreToolUse",
    "PermissionRequest",
    "PermissionDenied",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "MessageDisplay",
    "SubagentStart",
    "SubagentStop",
    "TaskCreated",
    "TaskCompleted",
    "Stop",
    "StopFailure",
    "TeammateIdle",
    "InstructionsLoaded",
    "ConfigChange",
    "CwdChanged",
    "DirectoryAdded",
    "FileChanged",
    "WorktreeCreate",
    "WorktreeRemove",
    "PreCompact",
    "PostCompact",
    "PreModelSwitch",
    "PostModelSwitch",
    "Elicitation",
    "ElicitationResult",
    "SessionEnd",
    "PreModelRequest",
    "PostModelRequest",
    "Interrupt",
    "PreInvocation",
    "PostInvocation",
];

const FORBIDDEN_SCRIPT_EXTENSIONS: &[&str] = &["ts", "tsx", "js", "mjs", "cjs", "py", "sh"];
const ALLOWED_SYNTHETIC_HOME_NAMES: &[&str] = &["runner", "user", "me"];

const CLAUDE_DISPATCH_COMMAND: &str = concat!(
    "echo --% >/dev/null;: ' | out-null\n<#'\n",
    "b=\"${HOOKLOOM_BIN:-}\"\n",
    "if [ -z \"$b\" ] && [ -r \"${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/bin\" ]; then IFS= read -r b <\"${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/bin\" || true; fi\n",
    "if [ -z \"$b\" ] && [ -x \"${CLAUDE_PLUGIN_ROOT}/bin/hookloom\" ]; then b=\"${CLAUDE_PLUGIN_ROOT}/bin/hookloom\"; fi\n",
    "exec \"${b:-hookloom}\" dispatch claude\n",
    "#>\n",
    "$b = $env:HOOKLOOM_BIN; if (-not $b -and (Test-Path \"${CLAUDE_PLUGIN_ROOT}\\bin\\hookloom.exe\")) { $b = \"${CLAUDE_PLUGIN_ROOT}\\bin\\hookloom.exe\" }; if (-not $b) { $b = \"hookloom\" }; & $b dispatch claude; exit $LASTEXITCODE"
);

const CODEX_DISPATCH_COMMAND_UNIX: &str = concat!(
    "if [ -n \"${HOOKLOOM_BIN:-}\" ]; then b=\"$HOOKLOOM_BIN\"; ",
    "elif [ -r \"${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/bin\" ] && IFS= read -r b <\"${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/bin\" && [ -n \"$b\" ]; then :; ",
    "elif [ -x \"${PLUGIN_ROOT}/bin/hookloom\" ]; then b=\"${PLUGIN_ROOT}/bin/hookloom\"; ",
    "else b=hookloom; fi; exec \"$b\" dispatch codex"
);

const CODEX_DISPATCH_COMMAND_WINDOWS: &str = "$b = $env:HOOKLOOM_BIN; if (-not $b -and (Test-Path \"${PLUGIN_ROOT}\\bin\\hookloom.exe\")) { $b = \"${PLUGIN_ROOT}\\bin\\hookloom.exe\" }; if (-not $b) { $b = \"hookloom\" }; & $b dispatch codex; exit $LASTEXITCODE";

const ANTIGRAVITY_DISPATCH_COMMAND: &str = concat!(
    "set _=' & (if defined HOOKLOOM_BIN (\"%HOOKLOOM_BIN%\" dispatch antigravity) else if exist \".\\bin\\hookloom.exe\" (\".\\bin\\hookloom.exe\" dispatch antigravity) else (hookloom dispatch antigravity)) & exit\n'\n",
    "if [ -n \"${HOOKLOOM_BIN:-}\" ]; then b=\"$HOOKLOOM_BIN\"; ",
    "elif [ -r \"${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/bin\" ] && IFS= read -r b <\"${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/bin\" && [ -n \"$b\" ]; then :; ",
    "elif [ -x ./bin/hookloom ]; then b=./bin/hookloom; ",
    "else b=hookloom; fi; exec \"$b\" dispatch antigravity"
);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn schema_output_path() -> PathBuf {
    repo_root().join("schemas").join("registry.schema.json")
}

fn verify_event_table_alignment() -> Result<(), String> {
    let schema_events: BTreeSet<&str> = ALL_EVENTS.into_iter().collect();
    let core_events = all_known_events();
    if schema_events != core_events {
        return Err(format!(
            "ALL_EVENTS in hookloom-xtask diverges from hookloom_core::events::all_known_events(): schema={schema_events:?} core={core_events:?}"
        ));
    }
    Ok(())
}

fn events_properties() -> Value {
    let mut map = Map::new();
    for event in ALL_EVENTS {
        map.insert(event.to_owned(), json!({ "$ref": "#/$defs/Groups" }));
    }
    Value::Object(map)
}

fn common_handler_properties() -> Map<String, Value> {
    let mut map = Map::new();
    map.insert(
        "timeout".to_owned(),
        json!({ "$ref": "#/$defs/PositiveNumber" }),
    );
    map.insert("statusMessage".to_owned(), json!({ "type": "string" }));
    map.insert("if".to_owned(), json!({ "type": "string" }));
    map.insert(
        "onFailure".to_owned(),
        json!({ "type": "string", "enum": ["block", "continue"] }),
    );
    map.insert("env".to_owned(), json!({ "$ref": "#/$defs/Environment" }));
    map.insert(
        "when".to_owned(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["field", "pattern"],
            "properties": {
                "field": { "type": "string" },
                "pattern": { "type": "string" }
            }
        }),
    );
    map.insert(
        "cache".to_owned(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["ttl"],
            "properties": {
                "ttl": { "$ref": "#/$defs/PositiveNumber" },
                "key": { "type": "array", "items": { "type": "string" } },
                "inputs": { "type": "array", "items": { "type": "string" } },
                "replay": { "type": "boolean" }
            }
        }),
    );
    map.insert(
        "repeat".to_owned(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["window_seconds"],
            "properties": {
                "window_seconds": { "$ref": "#/$defs/PositiveNumber" },
                "ignore_digits": { "type": "boolean" }
            }
        }),
    );
    map
}

fn command_handler_schema() -> Value {
    let mut props = common_handler_properties();
    props.insert("type".to_owned(), json!({ "const": "command" }));
    props.insert(
        "command".to_owned(),
        json!({ "type": "string", "minLength": 1 }),
    );
    props.insert(
        "args".to_owned(),
        json!({ "type": "array", "items": { "type": "string" } }),
    );
    props.insert(
        "commandWindows".to_owned(),
        json!({ "type": "string", "minLength": 1 }),
    );
    props.insert(
        "shell".to_owned(),
        json!({ "type": "string", "enum": ["bash", "powershell"] }),
    );
    props.insert("async".to_owned(), json!({ "type": "boolean" }));
    props.insert("asyncRewake".to_owned(), json!({ "type": "boolean" }));
    props.insert(
        "additionalContextLimit".to_owned(),
        json!({ "type": "integer", "minimum": 0 }),
    );
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["type", "command"],
        "properties": Value::Object(props)
    })
}

fn http_handler_schema() -> Value {
    let mut props = common_handler_properties();
    props.insert("type".to_owned(), json!({ "const": "http" }));
    props.insert(
        "url".to_owned(),
        json!({ "type": "string", "format": "uri", "pattern": "^https?://" }),
    );
    props.insert(
        "headers".to_owned(),
        json!({ "type": "object", "additionalProperties": { "type": "string" } }),
    );
    props.insert(
        "allowedEnvVars".to_owned(),
        json!({ "type": "array", "items": { "type": "string" }, "uniqueItems": true }),
    );
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["type", "url"],
        "properties": Value::Object(props)
    })
}

fn generate_registry_schema() -> Value {
    let events = events_properties();
    let mut top_level_props = match events.clone() {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    top_level_props.insert("$schema".to_owned(), json!({ "type": "string" }));
    top_level_props.insert("env".to_owned(), json!({ "$ref": "#/$defs/Environment" }));

    json!({
        "$schema": DRAFT_2020_12,
        "$id": CANONICAL_REGISTRY_SCHEMA_ID,
        "title": "hookloom Registry",
        "description": "Configuration schema for Mearman/hookloom multi-harness hook registries covering Claude Code, Codex, and Antigravity.",
        "oneOf": [
            {
                "type": "object",
                "additionalProperties": false,
                "required": ["hooks"],
                "properties": {
                    "$schema": { "type": "string" },
                    "config": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": {
                            "env": { "$ref": "#/$defs/Environment" }
                        }
                    },
                    "hooks": {
                        "type": "object",
                        "additionalProperties": false,
                        "properties": events
                    }
                }
            },
            {
                "type": "object",
                "additionalProperties": false,
                "properties": Value::Object(top_level_props)
            }
        ],
        "$defs": {
            "Environment": {
                "type": "object",
                "propertyNames": { "pattern": "^[A-Za-z_][A-Za-z0-9_]*$" },
                "additionalProperties": { "type": "string", "pattern": "^[^\\u0000]*$" }
            },
            "PositiveNumber": {
                "type": "number",
                "exclusiveMinimum": 0
            },
            "Harnesses": {
                "type": "array",
                "minItems": 1,
                "uniqueItems": true,
                "items": {
                    "type": "string",
                    "enum": ["claude", "codex", "antigravity"]
                }
            },
            "Groups": {
                "type": "array",
                "items": { "$ref": "#/$defs/Group" }
            },
            "Group": {
                "oneOf": [
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["harnesses", "hooks"],
                        "properties": {
                            "harnesses": { "$ref": "#/$defs/Harnesses" },
                            "matcher": { "type": "string" },
                            "env": { "$ref": "#/$defs/Environment" },
                            "hooks": {
                                "type": "array",
                                "minItems": 1,
                                "items": { "$ref": "#/$defs/Handler" }
                            }
                        }
                    },
                    {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["harnesses", "command"],
                        "properties": {
                            "harnesses": { "$ref": "#/$defs/Harnesses" },
                            "matcher": { "type": "string" },
                            "env": { "$ref": "#/$defs/Environment" },
                            "command": { "type": "string", "minLength": 1 },
                            "timeout": { "$ref": "#/$defs/PositiveNumber" }
                        }
                    }
                ]
            },
            "Handler": {
                "oneOf": [
                    command_handler_schema(),
                    http_handler_schema()
                ]
            }
        }
    })
}

fn render_pretty(value: &Value) -> Result<String, String> {
    let mut rendered = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    rendered.push('\n');
    Ok(rendered)
}

fn timeout_json(seconds: f64) -> Value {
    if seconds.fract() == 0.0 && seconds >= 0.0 && seconds <= (u64::MAX as f64) {
        json!(seconds as u64)
    } else {
        json!(seconds)
    }
}

fn generate_claude_hooks() -> Result<String, String> {
    let mut hooks = Map::new();
    for event in event_names(Harness::Claude) {
        let Some(contract) = event_contract(Harness::Claude, event) else {
            continue;
        };
        if !contract.registered_by_plugin {
            continue;
        }
        hooks.insert(
            event.to_owned(),
            json!([
                {
                    "hooks": [
                        {
                            "command": CLAUDE_DISPATCH_COMMAND,
                            "timeout": timeout_json(hookloom_core::events::GENERAL_TIMEOUT_SECONDS),
                            "type": "command"
                        }
                    ]
                }
            ]),
        );
    }
    render_pretty(&json!({ "hooks": Value::Object(hooks) }))
}

fn generate_codex_hooks() -> Result<String, String> {
    let mut hooks = Map::new();
    for event in event_names(Harness::Codex) {
        let Some(contract) = event_contract(Harness::Codex, event) else {
            continue;
        };
        if !contract.registered_by_plugin {
            continue;
        }
        hooks.insert(
            event.to_owned(),
            json!([
                {
                    "hooks": [
                        {
                            "command": CODEX_DISPATCH_COMMAND_UNIX,
                            "commandWindows": CODEX_DISPATCH_COMMAND_WINDOWS,
                            "timeout": timeout_json(contract.max_timeout_seconds),
                            "type": "command"
                        }
                    ]
                }
            ]),
        );
    }
    render_pretty(&json!({ "hooks": Value::Object(hooks) }))
}

fn generate_antigravity_hooks() -> Result<String, String> {
    let mut hookloom = Map::new();
    for event in event_names(Harness::Antigravity) {
        let Some(contract) = event_contract(Harness::Antigravity, event) else {
            continue;
        };
        if !contract.registered_by_plugin {
            continue;
        }
        let handler = json!({
            "command": ANTIGRAVITY_DISPATCH_COMMAND,
            "timeout": timeout_json(hookloom_core::events::GENERAL_TIMEOUT_SECONDS),
            "type": "command"
        });
        let value = if matches!(event, "PreToolUse" | "PostToolUse") {
            json!([
                {
                    "hooks": [handler],
                    "matcher": "*"
                }
            ])
        } else {
            json!([handler])
        };
        hookloom.insert(event.to_owned(), value);
    }
    render_pretty(&json!({ "hookloom": Value::Object(hookloom) }))
}

fn read_workspace_version(root: &Path) -> Result<String, String> {
    let cargo_toml = root.join("rust").join("Cargo.toml");
    let raw = fs::read_to_string(&cargo_toml)
        .map_err(|err| format!("failed to read {}: {err}", cargo_toml.display()))?;
    let mut in_pkg = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_pkg = trimmed == "[workspace.package]";
            continue;
        }
        if in_pkg
            && let Some(rhs) = trimmed.strip_prefix("version")
            && let Some(rhs) = rhs.trim_start().strip_prefix('=')
        {
            let ver = rhs.trim().trim_matches('"');
            if !ver.is_empty() {
                return Ok(ver.to_owned());
            }
        }
    }
    Err(format!(
        "could not locate [workspace.package].version in {}",
        cargo_toml.display()
    ))
}

fn stamp_plugin_manifests(root: &Path) -> Result<(), String> {
    let version = read_workspace_version(root)?;
    stamp_plugin_manifests_into(root, root, &version)
}

/// Writes each harness's `.<harness>-plugin/plugin.json` under `dest`, from the templates in `root/plugin/`
/// stamped with `version`.
fn stamp_plugin_manifests_into(root: &Path, dest: &Path, version: &str) -> Result<(), String> {
    for harness in Harness::ALL {
        let h = harness.as_str();
        let template_path = root.join("plugin").join(format!("{h}.json"));
        let raw = fs::read_to_string(&template_path)
            .map_err(|err| format!("failed to read {}: {err}", template_path.display()))?;
        let mut obj: Map<String, Value> = serde_json::from_str(&raw)
            .map_err(|err| format!("invalid {}: {err}", template_path.display()))?;
        obj.insert("version".to_owned(), Value::String(version.to_owned()));
        let rendered = render_pretty(&Value::Object(obj))?;
        let manifest = dest.join(format!(".{h}-plugin")).join("plugin.json");
        if let Some(parent) = manifest.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        fs::write(&manifest, rendered)
            .map_err(|err| format!("failed to write {}: {err}", manifest.display()))?;
    }
    Ok(())
}

fn run_schema(check: bool) -> Result<(), String> {
    verify_event_table_alignment()?;
    let path = schema_output_path();
    let expected = render_pretty(&generate_registry_schema())?;
    if check {
        let actual = fs::read_to_string(&path)
            .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
        if actual != expected {
            return Err(format!(
                "{} is out of date; run `schema` without `--check` to regenerate",
                path.display()
            ));
        }
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&path, expected)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}

fn manifest_targets(root: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    Ok(vec![
        (root.join("hooks.json"), generate_antigravity_hooks()?),
        (
            root.join("hooks").join("hooks.json"),
            generate_claude_hooks()?,
        ),
        (
            root.join("hooks").join("codex.json"),
            generate_codex_hooks()?,
        ),
    ])
}

fn run_manifests(check: bool, stamp: bool) -> Result<(), String> {
    let root = repo_root();
    let targets = manifest_targets(&root)?;
    for (path, expected) in targets {
        if check {
            let actual = fs::read_to_string(&path)
                .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
            if actual != expected {
                return Err(format!(
                    "{} is out of date; run `manifests` without `--check` to regenerate",
                    path.display()
                ));
            }
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|err| err.to_string())?;
            }
            fs::write(&path, expected)
                .map_err(|err| format!("failed to write {}: {err}", path.display()))?;
        }
    }
    if stamp {
        stamp_plugin_manifests(&root)?;
    }
    Ok(())
}

fn collect_non_rust_files(dir: &Path, root: &Path, out: &mut Vec<String>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let rel_str = rel.to_string_lossy();
        if rel_str == ".git" || rel_str == "rust/target" || rel_str == "rust\\target" {
            continue;
        }
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        if ft.is_dir() {
            collect_non_rust_files(&path, root, out)?;
        } else if ft.is_file()
            && let Some(ext) = path.extension().and_then(|e| e.to_str())
            && FORBIDDEN_SCRIPT_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
        {
            out.push(rel_str.into_owned());
        }
    }
    Ok(())
}

fn find_personal_home_dirs(text: &str) -> Option<String> {
    for needle in ["Users/", "home/"] {
        let mut search_from = 0usize;
        while let Some(rel) = text[search_from..].find(needle) {
            let idx = search_from + rel;
            if idx > 0 && text.as_bytes()[idx - 1] == b'/' {
                let after = &text[idx + needle.len()..];
                let name: String = after
                    .chars()
                    .take_while(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-')
                    })
                    .collect();
                if !name.is_empty()
                    && after.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                    && !ALLOWED_SYNTHETIC_HOME_NAMES.contains(&name.as_str())
                {
                    return Some(format!("/{needle}{name}"));
                }
            }
            search_from = idx + needle.len();
        }
    }
    None
}

fn walk_repo_files(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let rel = path.strip_prefix(root).unwrap_or(&path);
        let rel_str = rel.to_string_lossy();
        if rel_str == ".git" || rel_str == "rust/target" || rel_str == "rust\\target" {
            continue;
        }
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        if ft.is_dir() {
            walk_repo_files(&path, root, out)?;
        } else if ft.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

/// The 1-based line of the first `cargo` command in workflow `text` that names its manifest with
/// `--manifest-path`, which signals it runs outside `rust/` and so on the runner's default toolchain instead of
/// the one `rust/rust-toolchain.toml` pins. `None` when there is none.
fn toolchain_bypass_line(text: &str) -> Option<usize> {
    text.lines()
        .position(|line| line.contains("cargo ") && line.contains("--manifest-path"))
        .map(|index| index + 1)
}

fn run_hygiene() -> Result<(), String> {
    let root = repo_root();
    verify_event_table_alignment()?;

    let mut disallowed = Vec::new();
    collect_non_rust_files(&root, &root, &mut disallowed)?;
    if !disallowed.is_empty() {
        return Err(format!(
            "disallowed non-Rust source/script files found: {}",
            disallowed.join(", ")
        ));
    }

    let mut files = Vec::new();
    walk_repo_files(&root, &root, &mut files)?;
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if let Some(hit) = find_personal_home_dirs(&text) {
            let rel = path.strip_prefix(&root).unwrap_or(&path);
            return Err(format!(
                "personal home directory pattern `{hit}` found in {}",
                rel.display()
            ));
        }
    }

    let workflows = root.join(".github").join("workflows");
    for entry in fs::read_dir(&workflows).map_err(|e| format!("{}: {e}", workflows.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(line) = toolchain_bypass_line(&text) {
            return Err(format!(
                "{}:{line} runs cargo with --manifest-path; run it with working-directory: rust instead, because rustup applies rust/rust-toolchain.toml only to commands run inside rust/",
                path.display()
            ));
        }
    }

    // Confirm generated plugin manifests match core tables and hold zero legacy JS/launcher tokens.
    run_manifests(true, false)?;
    for (path, _) in manifest_targets(&root)? {
        let content = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        for forbidden in ["dispatcher.mjs", "launcher/hook.sh", "node "] {
            if content.contains(forbidden) {
                return Err(format!(
                    "legacy runtime reference `{forbidden}` found in {}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    match args {
        [sub] if sub == "schema" => run_schema(false),
        [sub, flag] if sub == "schema" && flag == "--check" => run_schema(true),
        [sub] if sub == "manifests" => run_manifests(false, false),
        [sub, flag] if sub == "manifests" && flag == "--check" => run_manifests(true, false),
        [sub, flag] if sub == "manifests" && flag == "--stamp" => run_manifests(false, true),
        [sub] if sub == "hygiene" => run_hygiene(),
        [sub, version] if sub == "set-version" => release::set_version(&repo_root(), version),
        [sub, binaries, out] if sub == "package" => {
            let root = repo_root();
            let version = read_workspace_version(&root)?;
            release::assemble(&root, Path::new(binaries), Path::new(out), &version)
        }
        [sub, package, version] if sub == "smoke" => release::smoke(Path::new(package), version),
        _ => Err(
            "usage: hookloom-xtask <schema [--check] | manifests [--check | --stamp] | hygiene | set-version <version> | package <binaries-dir> <out-dir> | smoke <package-dir> <version>>"
                .to_owned(),
        ),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("hookloom-xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cargo_command_naming_its_manifest_bypasses_the_pinned_toolchain() {
        assert_eq!(
            toolchain_bypass_line("steps:\n  run: cargo build --manifest-path rust/Cargo.toml\n"),
            Some(2)
        );
        assert_eq!(
            toolchain_bypass_line(
                "steps:\n  working-directory: rust\n  run: cargo build --locked\n"
            ),
            None
        );
    }

    const COMMITTED_REGISTRY_SCHEMA: &str =
        include_str!("../../../../schemas/registry.schema.json");
    const COMMITTED_EXT_MANIFEST: &str =
        include_str!("../../../../schemas/x-hookloom.agent-session-ext.json");

    #[test]
    fn schema_events_match_hookloom_core_table() {
        assert_eq!(verify_event_table_alignment(), Ok(()));
    }

    #[test]
    fn committed_registry_schema_matches_generated_output() {
        let rendered = match render_pretty(&generate_registry_schema()) {
            Ok(text) => text,
            Err(error) => unreachable!("schema rendering must succeed: {error}"),
        };
        assert_eq!(COMMITTED_REGISTRY_SCHEMA, rendered);
    }

    #[test]
    fn committed_registry_schema_uses_canonical_raw_github_url() {
        let parsed: Value = match serde_json::from_str(COMMITTED_REGISTRY_SCHEMA) {
            Ok(val) => val,
            Err(error) => unreachable!("schema must parse: {error}"),
        };
        assert_eq!(
            parsed.get("$id").and_then(Value::as_str),
            Some(CANONICAL_REGISTRY_SCHEMA_ID)
        );
        assert_eq!(
            parsed.get("$schema").and_then(Value::as_str),
            Some(DRAFT_2020_12)
        );
    }

    #[test]
    fn committed_x_hookloom_manifest_declares_expected_ids() {
        let parsed: Value = match serde_json::from_str(COMMITTED_EXT_MANIFEST) {
            Ok(val) => val,
            Err(error) => unreachable!("manifest must parse: {error}"),
        };
        assert_eq!(
            parsed.get("harness_id").and_then(Value::as_str),
            Some("x-hookloom")
        );
        assert_eq!(
            parsed.get("$schema").and_then(Value::as_str),
            Some(
                "https://raw.githubusercontent.com/ExaDev/agent-session/main/schema/agent-session-extension.schema.json"
            )
        );
    }
}
