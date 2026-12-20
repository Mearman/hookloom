//! Comprehensive unit test suite covering every module in `hookloom-core`.

use agent_session::{BuiltinHarness, HarnessName};
use core::fmt::Debug;
use hookloom_core::dispatch::combine::{Outcome, Response, combine};
use hookloom_core::dispatch::payload::parse_payload;
use hookloom_core::dispatch::permission_rule::{
    Directories, parse_permission_rule, permission_rule_matches, permission_rule_problem,
};
use hookloom_core::dispatch::result::{BLOCKING_CODE, HookResult};
use hookloom_core::dispatch::select::{Occurrence, select_handlers};
use hookloom_core::dispatch::shell::split_command;
use hookloom_core::events::{all_known_events, event_contract, event_names};
use hookloom_core::registry::check::check_registry;
use hookloom_core::registry::schema::{Group, OnFailure, Registry, handlers_of, parse_registry};
use hookloom_core::{Harness, matches_everything, matches_matcher};
use serde_json::{Value, json};

#[cfg(feature = "native")]
use hookloom_core::dispatch::command_line::{
    Invocation, Platform, claude_uses_powershell, invocation,
};
#[cfg(feature = "native")]
use hookloom_core::paths::{
    EnvMap, cache_directory, claude_directory, configuration_directory, expand_tilde, home_dir,
    registry_path,
};
#[cfg(feature = "native")]
use hookloom_core::registry::schema::{CommandHandler, CommonHandlerFields, ShellKind};
#[cfg(feature = "native")]
use std::path::{Path, PathBuf};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn check(cond: bool, msg: &str) -> TestResult {
    if cond {
        Ok(())
    } else {
        Err(msg.to_owned().into())
    }
}

fn check_eq<T: PartialEq + Debug>(actual: &T, expected: &T, ctx: &str) -> TestResult {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{ctx}: expected {expected:?}, got {actual:?}").into())
    }
}

fn parse_reg(val: Value) -> Result<Registry, Box<dyn std::error::Error>> {
    Ok(parse_registry(&val)?)
}

#[test]
fn events_harness_and_contracts() -> TestResult {
    check_eq(
        &Harness::parse("claude"),
        &Some(Harness::Claude),
        "parse claude",
    )?;
    check_eq(
        &Harness::parse("codex"),
        &Some(Harness::Codex),
        "parse codex",
    )?;
    check_eq(
        &Harness::parse("antigravity"),
        &Some(Harness::Antigravity),
        "parse antigravity",
    )?;
    check_eq(&Harness::parse("pi"), &None, "parse unknown")?;
    check_eq(&Harness::Claude.as_str(), &"claude", "as_str claude")?;
    check_eq(
        &Harness::Claude.to_agent_session_harness(),
        &HarnessName::Builtin(BuiltinHarness::ClaudeCode),
        "claude -> agent-session",
    )?;
    check_eq(
        &Harness::Codex.to_agent_session_harness(),
        &HarnessName::Builtin(BuiltinHarness::Codex),
        "codex -> agent-session",
    )?;
    check_eq(
        &Harness::Antigravity.to_agent_session_harness(),
        &HarnessName::Builtin(BuiltinHarness::Agy),
        "agy -> agent-session",
    )?;

    check_eq(
        &event_names(Harness::Claude).len(),
        &34,
        "claude event count",
    )?;
    check_eq(&event_names(Harness::Codex).len(), &14, "codex event count")?;
    check_eq(
        &event_names(Harness::Antigravity).len(),
        &6,
        "antigravity event count",
    )?;
    let known = all_known_events();
    check(known.contains("PreToolUse"), "contains PreToolUse")?;
    check(known.contains("Interrupt"), "contains Interrupt")?;
    check(known.contains("PreInvocation"), "contains PreInvocation")?;

    let claude_end =
        event_contract(Harness::Claude, "SessionEnd").ok_or("missing Claude SessionEnd")?;
    check_eq(
        &claude_end.default_timeout_seconds,
        &1.5,
        "claude SessionEnd default",
    )?;
    check_eq(
        &claude_end.max_timeout_seconds,
        &1.5,
        "claude SessionEnd max",
    )?;
    check_eq(
        &claude_end.match_field,
        &Some("reason"),
        "claude SessionEnd match",
    )?;
    check(!claude_end.decides, "claude SessionEnd does not decide")?;

    let claude_prompt = event_contract(Harness::Claude, "UserPromptSubmit")
        .ok_or("missing Claude UserPromptSubmit")?;
    check_eq(
        &claude_prompt.default_timeout_seconds,
        &30.0,
        "claude UserPromptSubmit default",
    )?;
    check(claude_prompt.decides, "claude UserPromptSubmit decides")?;

    let claude_display =
        event_contract(Harness::Claude, "MessageDisplay").ok_or("missing Claude MessageDisplay")?;
    check_eq(
        &claude_display.default_timeout_seconds,
        &10.0,
        "MessageDisplay timeout",
    )?;

    let claude_file =
        event_contract(Harness::Claude, "FileChanged").ok_or("missing Claude FileChanged")?;
    check(
        !claude_file.registered_by_plugin,
        "FileChanged not registered",
    )?;

    let codex_end =
        event_contract(Harness::Codex, "SessionEnd").ok_or("missing Codex SessionEnd")?;
    check_eq(
        &codex_end.default_timeout_seconds,
        &1.0,
        "codex SessionEnd default",
    )?;
    check_eq(&codex_end.max_timeout_seconds, &3.0, "codex SessionEnd max")?;

    let agy_pre = event_contract(Harness::Antigravity, "PreToolUse")
        .ok_or("missing Antigravity PreToolUse")?;
    check_eq(
        &agy_pre.match_field,
        &Some("toolCall.name"),
        "agy match_field",
    )?;
    check_eq(
        &agy_pre.default_timeout_seconds,
        &30.0,
        "agy default timeout",
    )?;
    check_eq(&agy_pre.max_timeout_seconds, &600.0, "agy max timeout")?;
    check(agy_pre.decides, "agy PreToolUse decides")?;
    check(!agy_pre.evaluates_if, "agy PreToolUse does not evaluate if")?;

    check(matches_everything(""), "empty matches everything")?;
    check(matches_everything("*"), "* matches everything")?;
    check(
        !matches_everything("Bash"),
        "Bash does not match everything",
    )?;
    check(
        matches_matcher(Harness::Claude, "PreToolUse", "Bash|Edit", &["Edit"])?,
        "exact pipe matcher",
    )?;
    check(
        matches_matcher(
            Harness::Codex,
            "PreToolUse",
            "^mcp__.*",
            &["mcp__github__get"],
        )?,
        "regex matcher",
    )?;
    check(
        matches_matcher(Harness::Claude, "PreToolUse", "[unclosed", &["Bash"]).is_err(),
        "invalid regex errors",
    )?;
    Ok(())
}

#[cfg(feature = "native")]
#[test]
fn paths_resolution_and_tilde() -> TestResult {
    let mut env = EnvMap::new();
    env.insert("HOME".to_owned(), "/tmp/hookloom-home".to_owned());
    let home = home_dir(&env);
    check_eq(
        &home,
        &PathBuf::from("/tmp/hookloom-home"),
        "home_dir from HOME",
    )?;

    check_eq(
        &expand_tilde("~/hooks/a.json", Path::new("/home/user")),
        &Path::new("/home/user").join("hooks/a.json"),
        "expand ~/ prefix",
    )?;
    check_eq(
        &expand_tilde("~other/hooks/a.json", Path::new("/home/user")),
        &PathBuf::from("~other/hooks/a.json"),
        "leave ~other untouched",
    )?;

    env.insert("XDG_CONFIG_HOME".to_owned(), "/tmp/xdg-cfg".to_owned());
    env.insert("XDG_CACHE_HOME".to_owned(), "/tmp/xdg-cache".to_owned());
    env.insert("APPDATA".to_owned(), "/tmp/xdg-cfg".to_owned());
    env.insert("LOCALAPPDATA".to_owned(), "/tmp/xdg-cache".to_owned());
    check_eq(
        &configuration_directory(&env),
        &Path::new("/tmp/xdg-cfg").join("hookloom"),
        "config dir XDG",
    )?;
    check_eq(
        &cache_directory(&env),
        &Path::new("/tmp/xdg-cache").join("hookloom"),
        "cache dir XDG",
    )?;
    check_eq(
        &registry_path(&env),
        &Path::new("/tmp/xdg-cfg")
            .join("hookloom")
            .join("registry.json"),
        "default registry path",
    )?;
    check_eq(
        &claude_directory(&env),
        &Path::new("/tmp/hookloom-home").join(".claude"),
        "default claude dir",
    )?;

    env.insert("HOOKLOOM_REGISTRY".to_owned(), "~/my-hooks.json".to_owned());
    env.insert(
        "HOOKLOOM_CACHE_DIR".to_owned(),
        "/tmp/custom-cache".to_owned(),
    );
    env.insert(
        "CLAUDE_CONFIG_DIR".to_owned(),
        "/tmp/agent-shim/id1".to_owned(),
    );
    check_eq(
        &registry_path(&env),
        &Path::new("/tmp/hookloom-home").join("my-hooks.json"),
        "HOOKLOOM_REGISTRY expands ~/",
    )?;
    check_eq(
        &cache_directory(&env),
        &PathBuf::from("/tmp/custom-cache"),
        "HOOKLOOM_CACHE_DIR override",
    )?;
    check_eq(
        &claude_directory(&env),
        &PathBuf::from("/tmp/agent-shim/id1"),
        "CLAUDE_CONFIG_DIR isolation",
    )?;
    Ok(())
}

#[test]
fn registry_schema_validation_and_checking() -> TestResult {
    let wrapped = parse_reg(json!({
        "$schema": "https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/registry.schema.json",
        "config": { "env": { "GLOBAL_FLAG": "1" } },
        "hooks": {
            "PreToolUse": [
                {
                    "harnesses": ["claude", "codex"],
                    "matcher": "Bash",
                    "command": "echo ok",
                    "timeout": 5
                }
            ],
            "PostToolUse": [
                {
                    "harnesses": ["claude"],
                    "hooks": [
                        {
                            "type": "http",
                            "url": "https://example.com/hook",
                            "headers": { "Authorization": "Bearer ${API_TOKEN}" },
                            "allowedEnvVars": ["API_TOKEN"],
                            "cache": { "ttl": 30, "inputs": ["{chain}/Cargo.toml"] }
                        }
                    ]
                }
            ]
        }
    }))?;
    check_eq(
        &wrapped.env.get("GLOBAL_FLAG").map(String::as_str),
        &Some("1"),
        "config.env parsed",
    )?;
    let pre_groups = wrapped
        .events
        .get("PreToolUse")
        .ok_or("missing PreToolUse")?;
    check(
        matches!(&pre_groups[0], Group::Shorthand { .. }),
        "shorthand group",
    )?;
    check_eq(
        &handlers_of(&pre_groups[0]).len(),
        &1,
        "shorthand expands to 1 handler",
    )?;
    check(
        check_registry(&wrapped, &Harness::ALL).is_empty(),
        "valid registry produces zero check problems",
    )?;

    // Shorthand negative schema cases
    let invalids = [
        json!([]),
        json!({ "$schema": "x", "hooks": {}, "unexpected": 1 }),
        json!({ "UnknownEvent": [] }),
        json!({ "PreToolUse": [{ "harnesses": [], "command": "x" }] }),
        json!({ "PreToolUse": [{ "harnesses": ["claude", "claude"], "command": "x" }] }),
        json!({ "PreToolUse": [{ "harnesses": ["claude"], "hooks": [{ "type": "command", "command": "x", "when": { "field": "tool_name", "pattern": "[bad" } }] }] }),
        json!({ "PreToolUse": [{ "harnesses": ["claude"], "command": "x", "timeout": 0 }] }),
        json!({ "PostToolUse": [{ "harnesses": ["claude"], "hooks": [{ "type": "command", "command": "x", "cache": { "ttl": -1 } }] }] }),
        json!({ "Stop": [{ "harnesses": ["claude"], "hooks": [{ "type": "command", "command": "x", "repeat": { "window_seconds": 0 } }] }] }),
        json!({ "PostToolUse": [{ "harnesses": ["claude"], "hooks": [{ "type": "http", "url": "ftp://example.com/h" }] }] }),
        json!({ "PostToolUse": [{ "harnesses": ["claude"], "hooks": [{ "type": "http", "url": "not a url" }] }] }),
        json!({ "PostToolUse": [{ "harnesses": ["claude"], "hooks": [{ "type": "http", "url": "https://example.com", "allowedEnvVars": ["A", "A"] }] }] }),
        json!({ "env": { "1BAD": "v" } }),
    ];
    for (idx, bad) in invalids.iter().enumerate() {
        check(
            parse_registry(bad).is_err(),
            &format!("invalid registry case {idx} should error"),
        )?;
    }

    // Semantic checker cases
    let bad_checks = parse_reg(json!({
        "Stop": [
            { "harnesses": ["claude"], "matcher": "[bad", "hooks": [
                { "type": "command", "command": "x", "additionalContextLimit": 50, "async": true, "asyncRewake": true, "cache": { "ttl": 5 }, "repeat": { "window_seconds": 5 }, "if": "Bash(echo *)" }
            ]}
        ],
        "SessionEnd": [
            { "harnesses": ["claude"], "command": "x", "timeout": 2 },
            { "harnesses": ["codex"], "command": "y", "timeout": 4 }
        ],
        "PreToolUse": [
            { "harnesses": ["codex", "antigravity"], "hooks": [
                { "type": "http", "url": "https://example.com/hook" },
                { "type": "command", "command": "x", "if": "Write(/a)", "cache": { "ttl": 10 }, "repeat": { "window_seconds": 10 } }
            ]}
        ],
        "FileChanged": [
            { "harnesses": ["claude"], "command": "x" }
        ]
    }))?;
    let problems = check_registry(&bad_checks, &Harness::ALL);
    let msgs: Vec<String> = problems
        .iter()
        .map(|p| format!("{}:{}:{}", p.harness, p.event, p.message))
        .collect();
    let joined = msgs.join("\n");
    for expected_substr in [
        "does not support matchers on this event",
        "not a valid regular expression",
        "additionalContextLimit",
        "async and asyncRewake cannot be combined",
        "a background handler has no result to cache",
        "a background handler has no output to suppress",
        "claude ignores if on this event",
        "exceeds the 1.5 second limit",
        "exceeds the 3 second limit",
        "HTTP handlers are only supported by Claude Code",
        "never matches a Write",
        "deciding event cannot cache",
        "deciding event cannot suppress repeats",
        "plugin does not register FileChanged",
    ] {
        check(
            joined.contains(expected_substr),
            &format!("expected checker problem containing {expected_substr:?}, got:\n{joined}"),
        )?;
    }

    // Advisory deciding events ALLOW repeat suppression
    let advisory = parse_reg(json!({
        "UserPromptSubmit": [{ "harnesses": ["claude"], "hooks": [{ "type": "command", "command": "echo hi", "repeat": { "window_seconds": 30 } }] }],
        "PreInvocation": [{ "harnesses": ["antigravity"], "hooks": [{ "type": "command", "command": "echo hi", "repeat": { "window_seconds": 30 } }] }]
    }))?;
    check(
        check_registry(&advisory, &Harness::ALL).is_empty(),
        "advisory deciding events permit repeat config",
    )?;
    Ok(())
}

#[cfg(feature = "native")]
#[test]
fn command_line_invocations_match_harness_rules() -> TestResult {
    let mut env = EnvMap::new();
    env.insert("HOME".to_owned(), "/home/user".to_owned());
    env.insert("SHELL".to_owned(), "/bin/zsh".to_owned());
    env.insert(
        "COMSPEC".to_owned(),
        r"C:\Windows\System32\cmd.exe".to_owned(),
    );

    let cmd = |s: &str| CommandHandler {
        command: s.to_owned(),
        args: None,
        command_windows: None,
        shell: None,
        async_mode: None,
        async_rewake: None,
        additional_context_limit: None,
        common: CommonHandlerFields::default(),
    };

    let unix = Platform {
        windows: false,
        env: &env,
    };
    let win = Platform {
        windows: true,
        env: &env,
    };

    // Direct args bypass shell
    let mut direct = cmd("/usr/bin/tool");
    direct.args = Some(vec!["--flag".to_owned(), "val".to_owned()]);
    check_eq(
        &invocation(Harness::Claude, &direct, &unix)?,
        &Invocation {
            program: "/usr/bin/tool".to_owned(),
            args: vec!["--flag".to_owned(), "val".to_owned()],
        },
        "direct args invocation",
    )?;

    // Claude Unix
    check_eq(
        &invocation(Harness::Claude, &cmd("echo hi"), &unix)?,
        &Invocation {
            program: "/bin/sh".to_owned(),
            args: vec!["-c".to_owned(), "echo hi".to_owned()],
        },
        "claude unix default",
    )?;
    let mut bash_cmd = cmd("echo hi");
    bash_cmd.shell = Some(ShellKind::Bash);
    check_eq(
        &invocation(Harness::Claude, &bash_cmd, &unix)?,
        &Invocation {
            program: "bash".to_owned(),
            args: vec!["-c".to_owned(), "echo hi".to_owned()],
        },
        "claude unix bash",
    )?;
    let mut ps_cmd = cmd("Write-Host hi");
    ps_cmd.shell = Some(ShellKind::Powershell);
    check(
        invocation(Harness::Claude, &ps_cmd, &unix).is_err(),
        "powershell on unix fails",
    )?;
    check_eq(
        &invocation(Harness::Claude, &ps_cmd, &win)?,
        &Invocation {
            program: "powershell.exe".to_owned(),
            args: vec![
                "-NoProfile".to_owned(),
                "-Command".to_owned(),
                "Write-Host hi".to_owned(),
            ],
        },
        "explicit powershell on windows",
    )?;
    let system_git_bash_present = Path::new(r"C:\Program Files\Git\bin\bash.exe").exists()
        || Path::new(r"C:\Program Files (x86)\Git\bin\bash.exe").exists();
    if !system_git_bash_present {
        check(
            claude_uses_powershell(&win),
            "windows without git bash uses powershell",
        )?;
        check_eq(
            &invocation(Harness::Claude, &cmd("Write-Host hi"), &win)?,
            &Invocation {
                program: "powershell.exe".to_owned(),
                args: vec![
                    "-NoProfile".to_owned(),
                    "-Command".to_owned(),
                    "Write-Host hi".to_owned(),
                ],
            },
            "claude windows powershell fallback",
        )?;
    }

    let mut win_git_env = env.clone();
    win_git_env.insert(
        "CLAUDE_CODE_GIT_BASH_PATH".to_owned(),
        r"D:\Git\bin\bash.exe".to_owned(),
    );
    let win_git = Platform {
        windows: true,
        env: &win_git_env,
    };
    check(
        !claude_uses_powershell(&win_git),
        "git bash env disables powershell",
    )?;
    check_eq(
        &invocation(Harness::Claude, &cmd("echo hi"), &win_git)?.program,
        &r"D:\Git\bin\bash.exe".to_owned(),
        "git bash env path selected for claude",
    )?;
    let mut win_override = cmd("echo unix");
    win_override.command_windows = Some("echo win".to_owned());
    check_eq(
        &invocation(Harness::Codex, &win_override, &win)?,
        &Invocation {
            program: "powershell.exe".to_owned(),
            args: vec![
                "-NoProfile".to_owned(),
                "-Command".to_owned(),
                "echo win".to_owned(),
            ],
        },
        "codex commandWindows + powershell",
    )?;

    // Codex Unix uses SHELL
    check_eq(
        &invocation(Harness::Codex, &cmd("echo codex"), &unix)?,
        &Invocation {
            program: "/bin/zsh".to_owned(),
            args: vec!["-c".to_owned(), "echo codex".to_owned()],
        },
        "codex unix SHELL",
    )?;

    // Antigravity Unix & Windows tilde expansion
    check_eq(
        &invocation(Harness::Antigravity, &cmd("~/bin/run"), &unix)?,
        &Invocation {
            program: "/bin/sh".to_owned(),
            args: vec!["-c".to_owned(), "~/bin/run".to_owned()],
        },
        "antigravity unix",
    )?;
    check_eq(
        &invocation(Harness::Antigravity, &cmd("~/bin/run"), &win)?,
        &Invocation {
            program: r"C:\Windows\System32\cmd.exe".to_owned(),
            args: vec![
                "/d".to_owned(),
                "/c".to_owned(),
                "/home/user/bin/run".to_owned(),
            ],
        },
        "antigravity windows COMSPEC + tilde",
    )?;
    Ok(())
}

#[test]
fn shell_command_splitting_and_heredoc() -> TestResult {
    let simple =
        split_command("FOO=bar git status --short | head -n 5").ok_or("failed simple pipeline")?;
    check_eq(
        &simple.commands,
        &vec!["git status --short".to_owned(), "head -n 5".to_owned()],
        "pipeline commands",
    )?;
    check_eq(&simple.expands, &false, "no expansion")?;

    let wrapped = split_command("time nohup nice -n 5 command echo 'ok' && command -v git")
        .ok_or("failed wrappers")?;
    check_eq(
        &wrapped.commands,
        &vec!["echo 'ok'".to_owned(), "command -v git".to_owned()],
        "wrapper stripping vs command -v",
    )?;
    check_eq(
        &wrapped.words,
        &vec![
            vec!["echo".to_owned(), "ok".to_owned()],
            vec!["command".to_owned(), "-v".to_owned(), "git".to_owned()],
        ],
        "wrapper words unquoted",
    )?;

    let nested =
        split_command("echo $(git rev-parse HEAD) `id -u`").ok_or("failed nested substitutions")?;
    check(nested.expands, "substitution sets expands")?;
    check(
        nested.commands.iter().any(|c| c == "git rev-parse HEAD"),
        "extracts $(...) inner command",
    )?;
    check(
        nested.commands.iter().any(|c| c == "id -u"),
        "extracts backtick inner command",
    )?;

    let heredoc = split_command("cat <<'EOF'\nhello world\nEOF\necho done")
        .ok_or("heredoc should split cleanly without backreference regex")?;
    check(
        heredoc.commands.iter().any(|c| c.starts_with("cat")),
        "heredoc keeps cat command",
    )?;
    check(
        heredoc.commands.iter().any(|c| c == "echo done"),
        "heredoc resumes after delimiter",
    )?;

    check(
        split_command("echo 'unterminated").is_none(),
        "unterminated single quote returns None",
    )?;
    check(
        split_command("echo \"$(unclosed\"").is_none(),
        "unterminated nested expansion returns None",
    )?;
    Ok(())
}

#[test]
fn permission_rules_parsing_problems_and_matching() -> TestResult {
    let parsed = parse_permission_rule("Bash(git status *)").ok_or("parse Bash(git status *)")?;
    check_eq(&parsed.tool, &"Bash".to_owned(), "rule tool")?;
    check_eq(
        &parsed.specifier,
        &Some("git status *".to_owned()),
        "rule specifier",
    )?;
    let star = parse_permission_rule("Bash(*)").ok_or("parse Bash(*)")?;
    check_eq(&star.specifier, &None, "Bash(*) collapses to bare rule")?;

    check(
        permission_rule_problem("Read(/etc/**)").is_none(),
        "Read path rule valid",
    )?;
    check(
        permission_rule_problem("WebFetch(domain:*.github.com)").is_none(),
        "WebFetch domain param valid",
    )?;
    check(
        permission_rule_problem("Write(/tmp/a)").is_some(),
        "Write path rule reports problem",
    )?;
    check(
        permission_rule_problem("Glob(**/*.rs)").is_some(),
        "Glob rule reports problem",
    )?;
    check(
        permission_rule_problem("Grep(foo)").is_some(),
        "Grep rule reports problem",
    )?;
    check(
        permission_rule_problem("mcp__srv(arg:1)").is_some(),
        "mcp rule with parens reports problem",
    )?;
    check(
        permission_rule_problem("not a valid rule").is_some(),
        "whitespace tool fails syntax",
    )?;

    let dirs = Directories {
        cwd: "/work/repo".to_owned(),
        home: "/home/user".to_owned(),
        settings: "/home/user/.claude".to_owned(),
    };

    let bash_payload = parse_payload(
        r#"{"tool_name":"Bash","tool_input":{"command":"echo ok && git commit -m msg"}}"#,
    )?;
    let git_rule = parse_permission_rule("Bash(git:*)").ok_or("git rule")?;
    let ls_rule = parse_permission_rule("Bash(ls *)").ok_or("ls rule")?;
    check(
        permission_rule_matches(&git_rule, &bash_payload, &dirs),
        "compound command matches git specifier",
    )?;
    check(
        !permission_rule_matches(&ls_rule, &bash_payload, &dirs),
        "compound command does not match ls specifier",
    )?;

    // File rules: Edit covers Write; anchoring rules (//, ~/, /, ./)
    let write_payload = parse_payload(
        r#"{"tool_name":"Write","tool_input":{"file_path":"/work/repo/src/lib.rs"}}"#,
    )?;
    let edit_cwd = parse_permission_rule("Edit(./src/**/*.rs)").ok_or("edit cwd rule")?;
    check(
        permission_rule_matches(&edit_cwd, &write_payload, &dirs),
        "Edit matches Write with ./ anchor",
    )?;

    let read_settings = parse_payload(
        r#"{"tool_name":"Read","tool_input":{"file_path":"/home/user/.claude/settings.json"}}"#,
    )?;
    let settings_rule = parse_permission_rule("Read(/settings.json)").ok_or("settings anchor")?;
    check(
        permission_rule_matches(&settings_rule, &read_settings, &dirs),
        "single leading slash anchors at settings directory",
    )?;

    let read_home = parse_payload(
        r#"{"tool_name":"Read","tool_input":{"file_path":"/home/user/notes/a.md"}}"#,
    )?;
    let home_rule = parse_permission_rule("Read(~/notes/*.md)").ok_or("home rule")?;
    check(
        permission_rule_matches(&home_rule, &read_home, &dirs),
        "~/ anchors at home directory",
    )?;

    let read_abs =
        parse_payload(r#"{"tool_name":"Read","tool_input":{"file_path":"/etc/hosts"}}"#)?;
    let abs_rule = parse_permission_rule("Read(//etc/*)").ok_or("abs rule")?;
    check(
        permission_rule_matches(&abs_rule, &read_abs, &dirs),
        "// anchors at filesystem root",
    )?;

    let fetch_payload = parse_payload(
        r#"{"tool_name":"WebFetch","tool_input":{"url":"https://api.github.com/repos"}}"#,
    )?;
    let fetch_rule = parse_permission_rule("WebFetch(domain:*.github.com)").ok_or("domain rule")?;
    check(
        permission_rule_matches(&fetch_rule, &fetch_payload, &dirs),
        "WebFetch domain wildcard matches host",
    )?;
    Ok(())
}

#[test]
fn select_handlers_aliases_monitor_if_and_when() -> TestResult {
    let reg = parse_reg(json!({
        "PreToolUse": [
            {
                "harnesses": ["codex"],
                "matcher": "Write",
                "command": "echo codex-write"
            },
            {
                "harnesses": ["claude"],
                "matcher": "Bash",
                "hooks": [
                    {
                        "type": "command",
                        "command": "echo bash-guard",
                        "if": "Bash(cargo *)",
                        "when": { "field": "command", "pattern": "^cargo test" }
                    }
                ]
            }
        ],
        "PreModelSwitch": [
            {
                "harnesses": ["claude"],
                "matcher": "claude-sonnet-4-6",
                "command": "echo model"
            }
        ]
    }))?;
    let dirs = Directories {
        cwd: "/work".to_owned(),
        home: "/home/user".to_owned(),
        settings: "/home/user/.claude".to_owned(),
    };

    // Codex apply_patch aliases to Write
    let codex_patch =
        parse_payload(r#"{"hook_event_name":"PreToolUse","tool_name":"apply_patch"}"#)?;
    let codex_sel = select_handlers(
        &reg,
        &Occurrence {
            harness: Harness::Codex,
            event: "PreToolUse",
            payload: &codex_patch,
            directories: &dirs,
        },
    )?;
    check_eq(&codex_sel.len(), &1, "codex apply_patch matches Write")?;

    // Claude [1m] context suffix stripped on PreModelSwitch
    let model_payload = parse_payload(
        r#"{"hook_event_name":"PreModelSwitch","to_model":"claude-sonnet-4-6[1m]"}"#,
    )?;
    let model_sel = select_handlers(
        &reg,
        &Occurrence {
            harness: Harness::Claude,
            event: "PreModelSwitch",
            payload: &model_payload,
            directories: &dirs,
        },
    )?;
    check_eq(&model_sel.len(), &1, "PreModelSwitch strips [1m]")?;

    // Claude Monitor translates to Bash with restricted = true + preserves when/if
    let mon_match = parse_payload(
        r#"{"hook_event_name":"PreToolUse","tool_name":"Monitor","tool_input":{"command":"cargo test --all"}}"#,
    )?;
    let mon_sel = select_handlers(
        &reg,
        &Occurrence {
            harness: Harness::Claude,
            event: "PreToolUse",
            payload: &mon_match,
            directories: &dirs,
        },
    )?;
    check_eq(&mon_sel.len(), &1, "Monitor translated to Bash")?;
    check(
        mon_sel[0].restricted,
        "Monitor translated selection is restricted",
    )?;
    check_eq(
        &mon_sel[0].input.get("tool_name").and_then(Value::as_str),
        &Some("Bash"),
        "translated payload has tool_name=Bash",
    )?;

    // `when` pattern filters out `cargo build`
    let mon_skip = parse_payload(
        r#"{"hook_event_name":"PreToolUse","tool_name":"Monitor","tool_input":{"command":"cargo build"}}"#,
    )?;
    let skip_sel = select_handlers(
        &reg,
        &Occurrence {
            harness: Harness::Claude,
            event: "PreToolUse",
            payload: &mon_skip,
            directories: &dirs,
        },
    )?;
    check(
        skip_sel.is_empty(),
        "when filter rejects non-matching command",
    )?;
    Ok(())
}

#[test]
fn combine_policies_precedence_and_antigravity_merges() -> TestResult {
    let ok_json = |s: &str| HookResult {
        stdout: s.to_owned(),
        ..HookResult::silent()
    };

    // Failure policies & PreModelSwitch timeout
    let timeout_switch = combine(
        Harness::Claude,
        "PreModelSwitch",
        &[Outcome {
            result: HookResult {
                code: 124,
                stderr: "timed out\n".to_owned(),
                failed: true,
                timed_out: true,
                ..HookResult::silent()
            },
            on_failure: Some(OnFailure::Continue),
            background: false,
            restricted: false,
        }],
    );
    check_eq(
        &timeout_switch.code,
        &BLOCKING_CODE,
        "PreModelSwitch timeout forces block",
    )?;

    let continue_err = combine(
        Harness::Claude,
        "PostToolUse",
        &[Outcome {
            result: HookResult {
                code: 1,
                stderr: "err".to_owned(),
                failed: false,
                timed_out: false,
                ..HookResult::silent()
            },
            on_failure: Some(OnFailure::Continue),
            background: false,
            restricted: false,
        }],
    );
    check_eq(&continue_err.code, &0, "onFailure=continue silences error")?;

    // Precedence: deny > allow, and restricted strips allow + updatedInput
    let pre_tool = combine(
        Harness::Claude,
        "PreToolUse",
        &[
            Outcome {
                result: ok_json(
                    r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow","updatedInput":{"x":1}}}"#,
                ),
                on_failure: None,
                background: false,
                restricted: true,
            },
            Outcome {
                result: ok_json(
                    r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"nope"}}"#,
                ),
                on_failure: None,
                background: false,
                restricted: false,
            },
        ],
    );
    let parsed_pre: Value = serde_json::from_str(&pre_tool.stdout)?;
    let specific = parsed_pre
        .get("hookSpecificOutput")
        .ok_or("missing hookSpecificOutput")?;
    check_eq(
        &specific.get("permissionDecision").and_then(Value::as_str),
        &Some("deny"),
        "deny overrides allow",
    )?;
    check(
        specific.get("updatedInput").is_none(),
        "restricted outcome stripped updatedInput",
    )?;

    // Plain-text additionalContext merging on SessionStart
    let plain_res = combine(
        Harness::Claude,
        "SessionStart",
        &[
            Outcome {
                result: ok_json("hello context\n"),
                on_failure: None,
                background: false,
                restricted: false,
            },
            Outcome {
                result: ok_json(
                    r#"{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"first"}}"#,
                ),
                on_failure: None,
                background: false,
                restricted: false,
            },
        ],
    );
    let parsed_plain: Value = serde_json::from_str(&plain_res.stdout)?;
    check_eq(
        &parsed_plain["hookSpecificOutput"]["additionalContext"].as_str(),
        &Some("first\nhello context"),
        "plain text appended into additionalContext",
    )?;

    // Continue: false overrides exit-2 block
    let stop_combo = combine(
        Harness::Claude,
        "Stop",
        &[
            Outcome {
                result: HookResult {
                    code: BLOCKING_CODE,
                    stderr: "stay\n".to_owned(),
                    ..HookResult::silent()
                },
                on_failure: None,
                background: false,
                restricted: false,
            },
            Outcome {
                result: ok_json(r#"{"continue":false}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
        ],
    );
    check_eq(
        &stop_combo.code,
        &0,
        "continue:false overrides blocking exit 2",
    )?;

    // Antigravity PreToolUse legacy allowTool:false + force_ask -> deny
    let agy_pre = combine(
        Harness::Antigravity,
        "PreToolUse",
        &[
            Outcome {
                result: ok_json(
                    r#"{"decision":"force_ask","reason":"careful","permissionOverrides":["a"]}"#,
                ),
                on_failure: None,
                background: false,
                restricted: false,
            },
            Outcome {
                result: ok_json(
                    r#"{"allowTool":false,"denyReason":"unsafe","permissionOverrides":["a","b"],"overwrite":{"k":1}}"#,
                ),
                on_failure: None,
                background: false,
                restricted: false,
            },
        ],
    );
    let agy_pre_val: Value = serde_json::from_str(&agy_pre.stdout)?;
    check_eq(
        &agy_pre_val["decision"].as_str(),
        &Some("deny"),
        "agy legacy allowTool:false is deny",
    )?;
    check_eq(
        &agy_pre_val["reason"].as_str(),
        &Some("unsafe"),
        "reason matches winning rank",
    )?;
    check_eq(
        &agy_pre_val["permissionOverrides"],
        &json!(["a", "b"]),
        "permissionOverrides deduplicated",
    )?;
    check_eq(
        &agy_pre_val["overwrite"]["k"],
        &json!(1),
        "overwrite merged",
    )?;

    // Antigravity PostToolUse overwriteResult + SessionStart injectSteps + PostInvocation terminationBehavior + Stop continue
    let agy_post = combine(
        Harness::Antigravity,
        "PostToolUse",
        &[
            Outcome {
                result: ok_json(r#"{"overwriteResult":"first"}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
            Outcome {
                result: ok_json(r#"{"overwriteResult":"second"}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
        ],
    );
    check_eq(
        &serde_json::from_str::<Value>(&agy_post.stdout)?["overwriteResult"].as_str(),
        &Some("second"),
        "last overwriteResult wins",
    )?;

    let agy_start = combine(
        Harness::Antigravity,
        "SessionStart",
        &[
            Outcome {
                result: ok_json(r#"{"injectSteps":[{"a":1}]}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
            Outcome {
                result: ok_json(r#"{"injectSteps":[{"b":2}]}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
        ],
    );
    check_eq(
        &serde_json::from_str::<Value>(&agy_start.stdout)?["injectSteps"],
        &json!([{"a": 1}, {"b": 2}]),
        "injectSteps concatenated",
    )?;

    let agy_inv = combine(
        Harness::Antigravity,
        "PostInvocation",
        &[
            Outcome {
                result: ok_json(r#"{"terminationBehavior":"force_continue"}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
            Outcome {
                result: ok_json(r#"{"terminationBehavior":"terminate"}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
        ],
    );
    check_eq(
        &serde_json::from_str::<Value>(&agy_inv.stdout)?["terminationBehavior"].as_str(),
        &Some("terminate"),
        "terminate beats force_continue",
    )?;

    let agy_stop = combine(
        Harness::Antigravity,
        "Stop",
        &[
            Outcome {
                result: ok_json(r#"{"decision":"continue","reason":"need tests"}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
            Outcome {
                result: ok_json(r#"{"decision":"stop","reason":"ignored"}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
            Outcome {
                result: ok_json(r#"{"decision":"continue","reason":"need tests"}"#),
                on_failure: None,
                background: false,
                restricted: false,
            },
        ],
    );
    let agy_stop_val: Value = serde_json::from_str(&agy_stop.stdout)?;
    check_eq(
        &agy_stop_val["decision"].as_str(),
        &Some("continue"),
        "continue wins stop",
    )?;
    check_eq(
        &agy_stop_val["reason"].as_str(),
        &Some("need tests"),
        "unique reasons deduplicated",
    )?;

    let empty_resp: Response = combine(Harness::Claude, "Stop", &[]);
    check_eq(&empty_resp.code, &0, "empty combine code 0")?;
    check(empty_resp.stdout.is_empty(), "empty combine empty stdout")?;
    Ok(())
}

#[test]
fn wildcard_star_matcher_is_valid_when_event_supports_matchers() -> TestResult {
    let reg = parse_reg(json!({
        "PreToolUse": [
            { "harnesses": ["antigravity"], "matcher": "*", "command": "echo pre-agy" },
            { "harnesses": ["claude"], "matcher": "*", "command": "echo pre-claude" },
            { "harnesses": ["codex"], "matcher": "*", "command": "echo pre-codex" }
        ]
    }))?;
    let problems = check_registry(&reg, &Harness::ALL);
    check(
        problems.is_empty(),
        &format!("expected '*' matcher on PreToolUse to be valid, got: {problems:?}"),
    )?;

    let stop_reg = parse_reg(json!({
        "Stop": [
            { "harnesses": ["claude"], "matcher": "*", "command": "echo stop" }
        ]
    }))?;
    let stop_problems = check_registry(&stop_reg, &[Harness::Claude]);
    check_eq(&stop_problems.len(), &1, "'*' on Stop still rejected")?;
    Ok(())
}

fn failed_outcome(code: i32, timed_out: bool, on_failure: Option<OnFailure>) -> Outcome {
    Outcome {
        result: HookResult {
            code,
            stderr: "guard timed out\n".to_owned(),
            failed: timed_out,
            timed_out,
            ..HookResult::silent()
        },
        on_failure,
        background: false,
        restricted: false,
    }
}

fn allowing_outcome(stdout: &str) -> Outcome {
    Outcome {
        result: HookResult {
            stdout: stdout.to_owned(),
            ..HookResult::silent()
        },
        on_failure: None,
        background: false,
        restricted: false,
    }
}

#[test]
fn on_failure_passes_registry_validation_on_codex_and_antigravity() -> TestResult {
    let reg = parse_reg(json!({
        "PreToolUse": [
            { "harnesses": ["codex"], "matcher": "Bash", "hooks": [{ "type": "command", "command": "guard", "onFailure": "block" }] },
            { "harnesses": ["antigravity"], "matcher": "run_command", "hooks": [{ "type": "command", "command": "guard", "onFailure": "block" }] },
            { "harnesses": ["codex", "antigravity"], "hooks": [{ "type": "command", "command": "audit", "onFailure": "continue" }] }
        ],
        "PreInvocation": [{ "harnesses": ["antigravity"], "hooks": [{ "type": "command", "command": "gate", "onFailure": "block" }] }],
        "PostInvocation": [{ "harnesses": ["antigravity"], "hooks": [{ "type": "command", "command": "gate", "onFailure": "block" }] }],
        "Stop": [{ "harnesses": ["codex", "antigravity"], "hooks": [{ "type": "command", "command": "gate", "onFailure": "block" }] }],
        "SessionStart": [{ "harnesses": ["codex", "antigravity"], "hooks": [{ "type": "command", "command": "context", "onFailure": "continue" }] }],
        "PostToolUse": [
            { "harnesses": ["codex"], "hooks": [{ "type": "command", "command": "lint", "onFailure": "block" }] },
            { "harnesses": ["antigravity"], "hooks": [{ "type": "command", "command": "lint", "onFailure": "continue" }] }
        ]
    }))?;
    let problems = check_registry(&reg, &Harness::ALL);
    check(
        problems.is_empty(),
        &format!("onFailure must validate on codex and antigravity, got: {problems:?}"),
    )
}

#[test]
fn on_failure_block_is_rejected_where_antigravity_cannot_refuse() -> TestResult {
    let reg = parse_reg(json!({
        "SessionStart": [{ "harnesses": ["antigravity"], "hooks": [{ "type": "command", "command": "context", "onFailure": "block" }] }],
        "PostToolUse": [{ "harnesses": ["antigravity"], "hooks": [{ "type": "command", "command": "lint", "onFailure": "block" }] }]
    }))?;
    let problems = check_registry(&reg, &Harness::ALL);
    let events: Vec<&str> = problems.iter().map(|p| p.event.as_str()).collect();
    check_eq(
        &events,
        &vec!["PostToolUse", "SessionStart"],
        "one problem per event Antigravity cannot refuse",
    )?;
    for problem in &problems {
        check_eq(
            &problem.message,
            &format!(
                "antigravity cannot refuse {}, so onFailure must be continue",
                problem.event
            ),
            "refusal problem message",
        )?;
    }
    Ok(())
}

#[test]
fn on_failure_block_refuses_in_codex_protocol() -> TestResult {
    for (code, timed_out) in [(124, true), (1, false)] {
        let resp = combine(
            Harness::Codex,
            "PreToolUse",
            &[
                allowing_outcome(""),
                failed_outcome(code, timed_out, Some(OnFailure::Block)),
            ],
        );
        check_eq(
            &resp,
            &Response {
                code: BLOCKING_CODE,
                stdout: String::new(),
                stderr: "guard timed out\n".to_owned(),
            },
            &format!("codex PreToolUse exit {code} under block refuses with exit 2"),
        )?;
    }
    let permission = combine(
        Harness::Codex,
        "PermissionRequest",
        &[failed_outcome(124, true, Some(OnFailure::Block))],
    );
    check_eq(
        &permission.code,
        &0,
        "codex PermissionRequest denial exits 0",
    )?;
    check_eq(
        &serde_json::from_str::<Value>(&permission.stdout)?,
        &json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "deny", "message": "guard timed out" } } }),
        "codex PermissionRequest denial shape",
    )
}

#[test]
fn on_failure_block_refuses_in_antigravity_protocol() -> TestResult {
    for (code, timed_out) in [(124, true), (1, false)] {
        let resp = combine(
            Harness::Antigravity,
            "PreToolUse",
            &[
                allowing_outcome(r#"{"decision":"allow"}"#),
                failed_outcome(code, timed_out, Some(OnFailure::Block)),
            ],
        );
        check_eq(
            &resp,
            &Response {
                code: 0,
                stdout: "{\"decision\":\"deny\",\"reason\":\"guard timed out\"}\n".to_owned(),
                stderr: String::new(),
            },
            &format!("antigravity PreToolUse exit {code} under block denies over allow"),
        )?;
    }
    for event in ["PreInvocation", "PostInvocation"] {
        let resp = combine(
            Harness::Antigravity,
            event,
            &[failed_outcome(124, true, Some(OnFailure::Block))],
        );
        check_eq(
            &resp.code,
            &0,
            &format!("antigravity {event} refusal exits 0"),
        )?;
        check_eq(
            &serde_json::from_str::<Value>(&resp.stdout)?,
            &json!({ "injectSteps": [{ "errorMessage": { "userMessage": "guard timed out" } }], "terminationBehavior": "terminate" }),
            &format!("antigravity {event} refusal terminates with an error message"),
        )?;
    }
    let stop = combine(
        Harness::Antigravity,
        "Stop",
        &[failed_outcome(124, true, Some(OnFailure::Block))],
    );
    check_eq(&stop.code, &124, "antigravity Stop stays exempt from block")?;
    check(stop.stdout.is_empty(), "antigravity Stop writes no refusal")
}

#[test]
fn on_failure_continue_and_unset_on_codex_and_antigravity() -> TestResult {
    for harness in [Harness::Codex, Harness::Antigravity] {
        let passed = combine(
            harness,
            "PreToolUse",
            &[failed_outcome(124, true, Some(OnFailure::Continue))],
        );
        check_eq(&passed.code, &0, &format!("{harness} continue exits 0"))?;
        check(
            passed.stdout.is_empty(),
            &format!("{harness} continue writes no decision"),
        )?;

        let unset = combine(harness, "PreToolUse", &[failed_outcome(124, true, None)]);
        check_eq(
            &unset,
            &Response {
                code: 124,
                stdout: String::new(),
                stderr: "guard timed out\n".to_owned(),
            },
            &format!("{harness} without onFailure passes the failure through"),
        )?;
    }
    Ok(())
}
