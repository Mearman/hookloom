//! Pure-Rust build tasks for `Mearman/hookloom`.
//!
//! Usage: `cargo run --package hookloom-xtask -- schema [--check]`

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{Map, Value, json};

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

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn schema_output_path() -> PathBuf {
    repo_root().join("schemas").join("registry.schema.json")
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

fn render_registry_schema() -> Result<String, String> {
    let mut rendered = serde_json::to_string_pretty(&generate_registry_schema())
        .map_err(|error| error.to_string())?;
    rendered.push('\n');
    Ok(rendered)
}

fn run(args: &[String]) -> Result<(), String> {
    let check = match args {
        [sub] if sub == "schema" => false,
        [sub, flag] if sub == "schema" && flag == "--check" => true,
        _ => return Err("usage: hookloom-xtask schema [--check]".to_owned()),
    };
    let path = schema_output_path();
    let expected = render_registry_schema()?;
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

    const COMMITTED_REGISTRY_SCHEMA: &str =
        include_str!("../../../../schemas/registry.schema.json");
    const COMMITTED_EXT_MANIFEST: &str =
        include_str!("../../../../schemas/x-hookloom.agent-session-ext.json");

    #[test]
    fn committed_registry_schema_matches_generated_output() {
        let rendered = match render_registry_schema() {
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
