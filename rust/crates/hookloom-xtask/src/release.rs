//! Release tasks: stamping the release version into the workspace, assembling the npm package that carries one
//! `hookloom` binary per supported platform, and proving an assembled package works on the machine it runs on.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use hookloom_core::events::Harness;
use serde_json::{Value, json};

/// The workspace members whose versions `Cargo.lock` records, rewritten with the workspace version so
/// `cargo build --locked` still succeeds after `set-version`.
const WORKSPACE_MEMBERS: [&str; 3] = ["hookloom-core", "hookloom-cli", "hookloom-xtask"];

/// One platform the npm package carries a binary for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// The Rust target triple the binary is built for.
    pub triple: &'static str,
    /// The file name the binary has under the package's `bin/` directory.
    pub file: &'static str,
}

/// Every platform the npm package carries a binary for. The Unix binaries sit beside the `bin/hookloom` launcher,
/// which picks one by `uname`; the Windows binary is `bin/hookloom.exe` itself, the name the generated Windows
/// hook commands look for. All of them sit directly in `bin/` because `hookloom setup` takes the package root to
/// be the parent of the directory holding the running binary.
pub const TARGETS: [Target; 5] = [
    Target {
        triple: "aarch64-apple-darwin",
        file: "hookloom-darwin-arm64",
    },
    Target {
        triple: "x86_64-apple-darwin",
        file: "hookloom-darwin-x64",
    },
    Target {
        triple: "aarch64-unknown-linux-gnu",
        file: "hookloom-linux-arm64",
    },
    Target {
        triple: "x86_64-unknown-linux-gnu",
        file: "hookloom-linux-x64",
    },
    Target {
        triple: "x86_64-pc-windows-msvc",
        file: "hookloom.exe",
    },
];

/// The POSIX launcher at `bin/hookloom`: npm links it as the `hookloom` command, and the Claude Code, Codex and
/// Antigravity hook commands fall back to it when no binary is recorded. It follows symbolic links to find the
/// package's own `bin/` directory, then replaces itself with the binary built for this machine, so the binary
/// sees its real path and `hookloom setup` records that path rather than the launcher's. Every path it handles
/// is absolute or starts with a directory name, never with `-`, so no option terminator is needed.
pub const LAUNCHER: &str = r#"#!/bin/sh
# Starts the hookloom binary built for this machine, kept beside this launcher in the npm package.
self=$0
while [ -L "$self" ]; do
  link=$(readlink "$self") || exit 1
  case $link in
    /*) self=$link ;;
    *) self=$(dirname "$self")/$link ;;
  esac
done
dir=$(CDPATH='' cd "$(dirname "$self")" && pwd -P) || exit 1
case $(uname -s) in
  Darwin) os=darwin ;;
  Linux) os=linux ;;
  *) echo "hookloom: no binary is published for $(uname -s)" >&2; exit 1 ;;
esac
case $(uname -m) in
  arm64 | aarch64) arch=arm64 ;;
  x86_64 | amd64) arch=x64 ;;
  *) echo "hookloom: no binary is published for $(uname -m)" >&2; exit 1 ;;
esac
exec "$dir/hookloom-$os-$arch" "$@"
"#;

fn is_release_version(version: &str) -> bool {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Rewrites `[workspace.package].version` in `Cargo.toml` text.
///
/// # Errors
/// Fails when the table or its `version` key is missing.
pub fn set_manifest_version(manifest: &str, version: &str) -> Result<String, String> {
    let mut in_pkg = false;
    let mut done = false;
    let mut out = Vec::new();
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_pkg = trimmed == "[workspace.package]";
        } else if in_pkg && !done && trimmed.starts_with("version") && trimmed.contains('=') {
            out.push(format!("version = \"{version}\""));
            done = true;
            continue;
        }
        out.push(line.to_owned());
    }
    if !done {
        return Err("no [workspace.package].version in Cargo.toml".to_owned());
    }
    Ok(out.join("\n") + "\n")
}

/// Rewrites the `version` of every workspace member in `Cargo.lock` text.
///
/// # Errors
/// Fails when a workspace member is missing from the lock file.
pub fn set_lock_version(lock: &str, version: &str) -> Result<String, String> {
    let mut out = Vec::new();
    let mut pending: Option<&str> = None;
    let mut seen = Vec::new();
    for line in lock.lines() {
        if let Some(name) = line
            .strip_prefix("name = \"")
            .and_then(|rest| rest.strip_suffix('"'))
        {
            pending = WORKSPACE_MEMBERS.iter().copied().find(|m| *m == name);
        } else if line.starts_with("version = \"")
            && let Some(name) = pending.take()
        {
            out.push(format!("version = \"{version}\""));
            seen.push(name);
            continue;
        }
        out.push(line.to_owned());
    }
    for member in WORKSPACE_MEMBERS {
        if !seen.contains(&member) {
            return Err(format!("{member} is not in Cargo.lock"));
        }
    }
    Ok(out.join("\n") + "\n")
}

/// Stamps `version` into the workspace manifest and lock file under `root`.
///
/// # Errors
/// Fails on an invalid version or an unreadable or unexpected manifest or lock file.
pub fn set_version(root: &Path, version: &str) -> Result<(), String> {
    if !is_release_version(version) {
        return Err(format!("`{version}` is not a semantic version"));
    }
    let manifest_path = root.join("rust").join("Cargo.toml");
    let lock_path = root.join("rust").join("Cargo.lock");
    let manifest = fs::read_to_string(&manifest_path).map_err(|e| e.to_string())?;
    let lock = fs::read_to_string(&lock_path).map_err(|e| e.to_string())?;
    fs::write(&manifest_path, set_manifest_version(&manifest, version)?)
        .map_err(|e| e.to_string())?;
    fs::write(&lock_path, set_lock_version(&lock, version)?).map_err(|e| e.to_string())
}

/// The `package.json` of the npm package for `version`.
#[must_use]
pub fn package_json(version: &str) -> Value {
    json!({
        "name": "hookloom",
        "version": version,
        "description": "One hook registry for Claude Code, Codex and Antigravity: a plugin that dispatches every lifecycle event to your hooks, with a CLI to set up, migrate and roll back",
        "author": "Joseph Mearman <joseph@mearman.co.uk>",
        "license": "MIT",
        "homepage": "https://github.com/Mearman/hookloom",
        "repository": { "type": "git", "url": "git+https://github.com/Mearman/hookloom.git" },
        "keywords": ["antigravity", "claude-code", "codex", "hooks", "plugin"],
        "bin": { "hookloom": "bin/hookloom" },
        "files": [
            "bin",
            "hooks",
            "hooks.json",
            ".claude-plugin/plugin.json",
            ".codex-plugin",
            ".antigravity-plugin"
        ],
        "publishConfig": { "access": "public", "provenance": true }
    })
}

fn copy_dir(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = dst.join(entry.file_name());
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Assembles the npm package in `out` from the repository at `root`, the binaries in `binaries` (one file per
/// [`TARGETS`] entry, named as its `file`) and the plugin manifest templates stamped with `version`.
///
/// # Errors
/// Fails when a binary is missing, `out` already exists, or a file cannot be read or written.
pub fn assemble(root: &Path, binaries: &Path, out: &Path, version: &str) -> Result<(), String> {
    if out.exists() {
        return Err(format!("{} already exists", out.display()));
    }
    let missing: Vec<&str> = TARGETS
        .iter()
        .filter(|t| !binaries.join(t.file).is_file())
        .map(|t| t.file)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "missing binaries in {}: {}",
            binaries.display(),
            missing.join(", ")
        ));
    }
    let bin = out.join("bin");
    fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    for target in TARGETS {
        let dest = bin.join(target.file);
        fs::copy(binaries.join(target.file), &dest).map_err(|e| e.to_string())?;
        make_executable(&dest)?;
    }
    let launcher = bin.join("hookloom");
    fs::write(&launcher, LAUNCHER).map_err(|e| e.to_string())?;
    make_executable(&launcher)?;

    copy_dir(&root.join("hooks"), &out.join("hooks"))?;
    for file in ["hooks.json", "LICENSE", "README.md"] {
        fs::copy(root.join(file), out.join(file)).map_err(|e| format!("{file}: {e}"))?;
    }
    crate::stamp_plugin_manifests_into(root, out, version)?;
    let rendered = crate::render_pretty(&package_json(version))?;
    fs::write(out.join("package.json"), rendered).map_err(|e| e.to_string())
}

/// What a proof run of one hook command must answer.
enum Expect {
    /// Exit status 2 with the timeout on stderr, the refusal Claude Code and Codex read.
    Exit2,
    /// Exit status 0 with Antigravity's deny decision on stdout.
    AntigravityDeny,
}

struct Proof {
    label: &'static str,
    program: PathBuf,
    args: Vec<String>,
    cwd: PathBuf,
    input: Value,
    expect: Expect,
}

fn run_proof(proof: &Proof, env: &[(String, String)]) -> Result<(), String> {
    let mut child = Command::new(&proof.program)
        .args(&proof.args)
        .current_dir(&proof.cwd)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!(
                "{}: cannot start {}: {e}",
                proof.label,
                proof.program.display()
            )
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        stdin
            .write_all(proof.input.to_string().as_bytes())
            .map_err(|e| format!("{}: {e}", proof.label))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("{}: {e}", proof.label))?;
    let code = output.status.code();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let ok = match proof.expect {
        Expect::Exit2 => code == Some(2) && stderr.contains("timed out"),
        Expect::AntigravityDeny => {
            code == Some(0)
                && serde_json::from_str::<Value>(stdout.trim())
                    .ok()
                    .and_then(|v| v.get("decision").and_then(Value::as_str).map(str::to_owned))
                    .as_deref()
                    == Some("deny")
        }
    };
    if ok {
        println!("ok: {}", proof.label);
        Ok(())
    } else {
        Err(format!(
            "{}: exit {code:?}, stdout {stdout:?}, stderr {stderr:?}",
            proof.label
        ))
    }
}

/// The first `event` hook command a harness manifest registers.
fn hook_command(path: &Path, event: &str, harness: Harness) -> Result<String, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let parsed: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let top = if harness == Harness::Antigravity {
        "hookloom"
    } else {
        "hooks"
    };
    let first = parsed
        .get(top)
        .and_then(|h| h.get(event))
        .and_then(Value::as_array)
        .and_then(|entries| entries.first())
        .ok_or_else(|| format!("{} has no {event} entry", path.display()))?;
    first
        .get("hooks")
        .and_then(Value::as_array)
        .and_then(|hooks| hooks.first())
        .unwrap_or(first)
        .get("command")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{} has no {event} command", path.display()))
}

/// A registry whose only guards cannot finish inside their timeout and are set to refuse on failure. Each sleeps
/// in the shell its harness runs commands with: `/bin/sh` on Unix; on Windows Git Bash for Claude Code,
/// PowerShell (`commandWindows`) for Codex and `cmd.exe` for Antigravity.
fn timeout_registry(windows: bool) -> Value {
    let guard = |command: &str| json!({ "type": "command", "command": command, "timeout": 0.5, "onFailure": "block" });
    let mut codex = guard("sleep 5");
    if windows {
        codex["commandWindows"] = json!("Start-Sleep 5");
    }
    let antigravity = guard(if windows {
        "ping -n 6 127.0.0.1 >nul"
    } else {
        "sleep 5"
    });
    json!({
        "PreToolUse": [
            { "harnesses": ["claude"], "matcher": "Bash", "hooks": [guard("sleep 5")] },
            { "harnesses": ["codex"], "matcher": "Bash", "hooks": [codex] },
            { "harnesses": ["antigravity"], "matcher": "run_command", "hooks": [antigravity] }
        ]
    })
}

/// Proves the assembled package in `package` runs on this machine: its binary reports `version`, and a guard
/// that times out under `onFailure: "block"` refuses the call on every harness. On Unix each harness is reached
/// through the hook command the package's own manifest registers, with no recorded binary, so the plugin-root
/// fallback to `bin/hookloom` is what runs.
///
/// # Errors
/// Fails with the first proof that did not hold.
pub fn smoke(package: &Path, version: &str) -> Result<(), String> {
    let package = fs::canonicalize(package).map_err(|e| format!("{}: {e}", package.display()))?;
    let windows = cfg!(windows);
    let binary = package
        .join("bin")
        .join(if windows { "hookloom.exe" } else { "hookloom" });
    let reported = Command::new(&binary)
        .arg("--version")
        .output()
        .map_err(|e| format!("cannot start {}: {e}", binary.display()))?;
    let reported_text = String::from_utf8_lossy(&reported.stdout);
    if !reported.status.success() || reported_text.trim() != version {
        return Err(format!(
            "{} --version answered {reported_text:?} (exit {:?}), expected {version}",
            binary.display(),
            reported.status.code()
        ));
    }
    println!("ok: {} --version is {version}", binary.display());

    let scratch = std::env::temp_dir().join(format!("hookloom-smoke-{}", std::process::id()));
    if scratch.exists() {
        fs::remove_dir_all(&scratch).map_err(|e| e.to_string())?;
    }
    let config = scratch.join("config");
    fs::create_dir_all(&config).map_err(|e| e.to_string())?;
    let registry = scratch.join("registry.json");
    fs::write(&registry, timeout_registry(windows).to_string()).map_err(|e| e.to_string())?;

    let path = std::env::var("PATH").map_err(|e| format!("PATH: {e}"))?;
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let mut env = vec![
        ("PATH".to_owned(), path),
        ("HOME".to_owned(), text(&scratch)),
        ("USERPROFILE".to_owned(), text(&scratch)),
        ("XDG_CONFIG_HOME".to_owned(), text(&config)),
        ("APPDATA".to_owned(), text(&config)),
        ("HOOKLOOM_REGISTRY".to_owned(), text(&registry)),
        (
            "HOOKLOOM_CACHE_DIR".to_owned(),
            text(&scratch.join("cache")),
        ),
        ("CLAUDE_PLUGIN_ROOT".to_owned(), text(&package)),
        ("PLUGIN_ROOT".to_owned(), text(&package)),
    ];
    for key in [
        "SYSTEMROOT",
        "SystemRoot",
        "COMSPEC",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Ok(value) = std::env::var(key) {
            env.push((key.to_owned(), value));
        }
    }

    let tool_input = json!({ "hook_event_name": "PreToolUse", "session_id": "smoke", "tool_name": "Bash", "tool_input": { "command": "true" } });
    let agy_input = json!({ "hookEventName": "PreToolUse", "conversationId": "smoke", "toolCall": { "id": "t1", "name": "run_command", "args": {} } });
    let proofs = if windows {
        let dispatch = |harness: &str| vec!["dispatch".to_owned(), harness.to_owned()];
        vec![
            Proof {
                label: "claude dispatch",
                program: binary.clone(),
                args: dispatch("claude"),
                cwd: scratch.clone(),
                input: tool_input.clone(),
                expect: Expect::Exit2,
            },
            Proof {
                label: "codex dispatch",
                program: binary.clone(),
                args: dispatch("codex"),
                cwd: scratch.clone(),
                input: tool_input,
                expect: Expect::Exit2,
            },
            Proof {
                label: "antigravity dispatch",
                program: binary,
                args: dispatch("antigravity"),
                cwd: package.clone(),
                input: agy_input,
                expect: Expect::AntigravityDeny,
            },
        ]
    } else {
        let sh = PathBuf::from("/bin/sh");
        let hooks = package.join("hooks");
        let claude = hook_command(&hooks.join("hooks.json"), "PreToolUse", Harness::Claude)?;
        let codex = hook_command(&hooks.join("codex.json"), "PreToolUse", Harness::Codex)?;
        let agy = hook_command(
            &package.join("hooks.json"),
            "PreToolUse",
            Harness::Antigravity,
        )?;
        vec![
            Proof {
                label: "claude hook command",
                program: sh.clone(),
                args: vec!["-c".to_owned(), claude],
                cwd: scratch.clone(),
                input: tool_input.clone(),
                expect: Expect::Exit2,
            },
            Proof {
                label: "codex hook command",
                program: sh.clone(),
                args: vec!["-c".to_owned(), codex],
                cwd: scratch.clone(),
                input: tool_input,
                expect: Expect::Exit2,
            },
            Proof {
                label: "antigravity hook command",
                program: sh,
                args: vec!["-c".to_owned(), agy],
                cwd: package.clone(),
                input: agy_input,
                expect: Expect::AntigravityDeny,
            },
        ]
    };
    let result = proofs.iter().try_for_each(|proof| run_proof(proof, &env));
    fs::remove_dir_all(&scratch).map_err(|e| e.to_string())?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\nversion_like = { version = \"1\" }\n";

    #[test]
    fn set_manifest_version_rewrites_only_the_workspace_version() {
        assert_eq!(
            set_manifest_version(MANIFEST, "1.7.0"),
            Ok(MANIFEST.replace("version = \"0.0.0\"", "version = \"1.7.0\""))
        );
    }

    #[test]
    fn set_manifest_version_fails_without_the_table() {
        assert!(set_manifest_version("[package]\nversion = \"1\"\n", "1.7.0").is_err());
    }

    #[test]
    fn set_lock_version_rewrites_every_member_and_nothing_else() {
        let lock = "[[package]]\nname = \"hookloom-cli\"\nversion = \"0.0.0\"\n\n[[package]]\nname = \"hookloom-core\"\nversion = \"0.0.0\"\n\n[[package]]\nname = \"hookloom-xtask\"\nversion = \"0.0.0\"\n\n[[package]]\nname = \"regex\"\nversion = \"0.0.0\"\n";
        assert_eq!(
            set_lock_version(lock, "1.7.0"),
            Ok(lock.replacen("version = \"0.0.0\"", "version = \"1.7.0\"", 3))
        );
    }

    #[test]
    fn set_lock_version_fails_when_a_member_is_absent() {
        let lock = "[[package]]\nname = \"hookloom-cli\"\nversion = \"0.0.0\"\n";
        assert!(set_lock_version(lock, "1.7.0").is_err());
    }

    #[test]
    fn the_committed_lock_file_carries_every_member() {
        assert!(set_lock_version(include_str!("../../../Cargo.lock"), "1.7.0").is_ok());
    }

    #[test]
    fn only_a_semantic_version_is_accepted() {
        assert!(!is_release_version("v1.7.0"));
        assert!(!is_release_version("1.7"));
        assert!(is_release_version("1.7.0"));
        assert!(is_release_version("2.0.0-rc.1"));
    }

    #[test]
    fn package_json_links_the_launcher_and_ships_every_plugin_file() {
        let pkg = package_json("1.7.0");
        assert_eq!(pkg["name"], "hookloom");
        assert_eq!(pkg["version"], "1.7.0");
        assert_eq!(pkg["bin"]["hookloom"], "bin/hookloom");
        assert_eq!(
            pkg.get("scripts"),
            None,
            "hosts install with ignore-scripts"
        );
        let files: Vec<&str> = pkg["files"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        for needed in [
            "bin",
            "hooks",
            "hooks.json",
            ".claude-plugin/plugin.json",
            ".codex-plugin",
            ".antigravity-plugin",
        ] {
            assert!(files.contains(&needed), "{needed} missing from files");
        }
    }

    #[test]
    fn every_unix_target_is_reachable_through_the_launcher() {
        for target in TARGETS {
            if target.triple.contains("windows") {
                assert_eq!(target.file, "hookloom.exe");
                continue;
            }
            let os = if target.triple.contains("apple") {
                "darwin"
            } else {
                "linux"
            };
            let arch = if target.triple.starts_with("aarch64") {
                "arm64"
            } else {
                "x64"
            };
            assert_eq!(target.file, format!("hookloom-{os}-{arch}"));
            assert!(LAUNCHER.contains(&format!("os={os} ;;")));
            assert!(LAUNCHER.contains(&format!("arch={arch} ;;")));
        }
        assert!(LAUNCHER.contains("exec \"$dir/hookloom-$os-$arch\" \"$@\""));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hookloom-xtask-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn assemble_refuses_missing_binaries() {
        let bins = scratch("missing-bins");
        let out = scratch("missing-out");
        assert!(fs::create_dir_all(&bins).is_ok());
        let result = assemble(&crate::repo_root(), &bins, &out, "1.7.0");
        assert!(result.is_err_and(|e| e.contains("hookloom-darwin-arm64")));
        assert!(!out.exists());
        let _ = fs::remove_dir_all(&bins);
    }

    #[test]
    fn assemble_lays_out_the_plugin_root() {
        let bins = scratch("layout-bins");
        let out = scratch("layout-out");
        assert!(fs::create_dir_all(&bins).is_ok());
        for target in TARGETS {
            assert!(fs::write(bins.join(target.file), target.triple).is_ok());
        }
        assert_eq!(assemble(&crate::repo_root(), &bins, &out, "1.7.0"), Ok(()));
        for path in [
            "bin/hookloom",
            "bin/hookloom.exe",
            "bin/hookloom-darwin-arm64",
            "bin/hookloom-darwin-x64",
            "bin/hookloom-linux-arm64",
            "bin/hookloom-linux-x64",
            "hooks/hooks.json",
            "hooks/codex.json",
            "hooks.json",
            "package.json",
            "LICENSE",
            "README.md",
        ] {
            assert!(out.join(path).is_file(), "{path} missing");
        }
        for harness in Harness::ALL {
            let manifest = fs::read_to_string(
                out.join(format!(".{}-plugin", harness.as_str()))
                    .join("plugin.json"),
            );
            let parsed: Option<Value> = manifest.ok().and_then(|m| serde_json::from_str(&m).ok());
            assert_eq!(
                parsed
                    .as_ref()
                    .and_then(|p| p.get("version"))
                    .and_then(Value::as_str),
                Some("1.7.0"),
                "{harness:?} manifest version"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in ["bin/hookloom", "bin/hookloom-linux-x64"] {
                let mode = fs::metadata(out.join(path)).map(|m| m.permissions().mode() & 0o111);
                assert_eq!(mode.ok(), Some(0o111), "{path} is not executable");
            }
        }
        let _ = fs::remove_dir_all(&bins);
        let _ = fs::remove_dir_all(&out);
    }

    #[cfg(unix)]
    #[test]
    fn the_launcher_runs_this_machines_binary_through_a_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = scratch("launcher");
        let bin = root.join("pkg").join("bin");
        assert!(fs::create_dir_all(&bin).is_ok());
        let launcher = bin.join("hookloom");
        assert!(fs::write(&launcher, LAUNCHER).is_ok());
        let os = if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux"
        };
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        let fake = bin.join(format!("hookloom-{os}-{arch}"));
        assert!(fs::write(&fake, "#!/bin/sh\necho \"ran $0 $*\"\n").is_ok());
        for path in [&launcher, &fake] {
            assert!(fs::set_permissions(path, fs::Permissions::from_mode(0o755)).is_ok());
        }
        let dot_bin = root.join("node_modules").join(".bin");
        assert!(fs::create_dir_all(&dot_bin).is_ok());
        assert!(symlink("../../pkg/bin/hookloom", dot_bin.join("hookloom")).is_ok());
        let output = Command::new(dot_bin.join("hookloom"))
            .args(["a", "b"])
            .output();
        let real_bin = fs::canonicalize(&bin).unwrap_or(bin);
        let expected = format!("ran {}/hookloom-{os}-{arch} a b\n", real_bin.display());
        assert_eq!(
            output
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned()),
            Some(expected)
        );
        let _ = fs::remove_dir_all(&root);
    }
}
