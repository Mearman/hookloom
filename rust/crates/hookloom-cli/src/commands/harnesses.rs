//! Per-harness plugin installation commands, listing parsers, and native hook file discovery.

use crate::commands::programs::{find_program, run_program};
use hookloom_core::error::HookloomError;
use hookloom_core::events::Harness;
use hookloom_core::paths::{EnvMap, claude_directory, home_dir};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Canonical marketplace identifier for the `hookloom` plugin.
pub const PLUGIN_ID: &str = "hookloom@hookloom";

/// The marketplace half of [`PLUGIN_ID`].
const MARKETPLACE: &str = "hookloom";

static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

/// Metadata for an installed & enabled `hookloom` plugin reported by a harness CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPlugin {
    /// Installed plugin version string (`"unknown"` when omitted by Antigravity).
    pub version: String,
    /// Directory where the harness stores/runs the plugin files.
    pub directory: PathBuf,
}

/// Staged Antigravity plugin source cleaned up automatically when dropped.
#[derive(Debug)]
pub struct PreparedSource {
    /// Source argument passed to `agy plugin install`.
    pub target: String,
    temp_dir: Option<PathBuf>,
}

impl Drop for PreparedSource {
    fn drop(&mut self) {
        if let Some(ref dir) = self.temp_dir {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Executable CLI binary name for `harness` on `PATH`.
#[must_use]
pub const fn program_name(harness: Harness) -> &'static str {
    match harness {
        Harness::Claude => "claude",
        Harness::Codex => "codex",
        Harness::Antigravity => "agy",
    }
}

/// Codex home directory (`CODEX_HOME` or `~/.codex`).
#[must_use]
pub fn codex_directory(env: &EnvMap) -> PathBuf {
    match env.get("CODEX_HOME").filter(|s| !s.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => home_dir(env).join(".codex"),
    }
}

/// Antigravity config directory (`ANTIGRAVITY_CONFIG_DIR`, `$GEMINI_HOME/config`, or `~/.gemini/config`).
#[must_use]
pub fn antigravity_directory(env: &EnvMap) -> PathBuf {
    if let Some(dir) = env.get("ANTIGRAVITY_CONFIG_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(home) = env.get("GEMINI_HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(home).join("config");
    }
    home_dir(env).join(".gemini").join("config")
}

/// Native user hook configuration file path for every supported harness.
#[must_use]
pub fn native_hook_files(env: &EnvMap) -> BTreeMap<Harness, PathBuf> {
    let mut map = BTreeMap::new();
    map.insert(Harness::Claude, claude_directory(env).join("settings.json"));
    map.insert(Harness::Codex, codex_directory(env).join("hooks.json"));
    map.insert(
        Harness::Antigravity,
        antigravity_directory(env).join("hooks.json"),
    );
    map
}

fn is_antigravity_plugin_source(source: &str) -> bool {
    if source.starts_with("https://") {
        return true;
    }
    let root = Path::new(source);
    root.join("plugin.json").exists()
        || root.join(".antigravity-plugin/plugin.json").exists()
        || root.join(".gemini-plugin/plugin.json").exists()
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), HookloomError> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Stages a minimal Antigravity plugin folder when installing from a source tree containing `.git`/`node_modules`.
pub fn prepare_antigravity_source(
    source: &str,
    package_root: &Path,
) -> Result<PreparedSource, HookloomError> {
    if is_antigravity_plugin_source(source) {
        return Ok(PreparedSource {
            target: source.to_owned(),
            temp_dir: None,
        });
    }
    if !package_root.join("node_modules").exists() && !package_root.join(".git").exists() {
        return Ok(PreparedSource {
            target: package_root.to_string_lossy().into_owned(),
            temp_dir: None,
        });
    }

    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let staged = std::env::temp_dir().join(format!("hookloom-agy-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&staged);
    fs::create_dir_all(&staged)?;

    for folder in [".antigravity-plugin", "hooks", "bin"] {
        let src_dir = package_root.join(folder);
        if src_dir.exists() {
            copy_dir_recursive(&src_dir, &staged.join(folder))?;
        }
    }
    for file in ["hooks.json", "LICENSE", "README.md"] {
        let src_file = package_root.join(file);
        if src_file.is_file() {
            fs::copy(&src_file, staged.join(file))?;
        }
    }

    Ok(PreparedSource {
        target: staged.to_string_lossy().into_owned(),
        temp_dir: Some(staged),
    })
}

/// The file, relative to a package root, that makes a released `hookloom` package a plugin marketplace of its own.
pub const LOCAL_MARKETPLACE: &str = ".claude-plugin/marketplace.json";

/// The marketplace `setup` installs Claude Code's and Codex's plugin from: `explicit` when given; else the package
/// root of the running release when it carries [`LOCAL_MARKETPLACE`], so each harness runs exactly the release that
/// ran `setup`; else `fallback`. A local marketplace is what keeps Codex on that release: Codex re-fetches Git
/// marketplaces on its own and then reinstalls the plugin from whatever npm resolves, which revokes the hooks' trust
/// and can install an older release under a minimum release age.
#[must_use]
pub fn marketplace_source(explicit: Option<&str>, package_root: &Path, fallback: &str) -> String {
    if let Some(source) = explicit {
        return source.to_owned();
    }
    if package_root.join(LOCAL_MARKETPLACE).is_file() {
        return package_root.to_string_lossy().into_owned();
    }
    fallback.to_owned()
}

/// Whether Codex's `plugin marketplace list --json` output names a `hookloom` marketplace added from a source other
/// than `source`. Codex refuses to add the marketplace again from another source until that one is removed; removing
/// it keeps the installed plugin. Paths compare after resolving symlinks, as Codex records them resolved.
#[must_use]
pub fn codex_marketplace_elsewhere(listing: &Value, source: &str) -> bool {
    let resolved = |text: &str| fs::canonicalize(text).unwrap_or_else(|_| PathBuf::from(text));
    listing
        .get("marketplaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("name").and_then(Value::as_str) == Some("hookloom"))
        .filter_map(|m| {
            m.pointer("/marketplaceSource/source")
                .and_then(Value::as_str)
        })
        .any(|recorded| resolved(recorded) != resolved(source))
}

/// Whether `settings` (Claude Code's user `settings.json`) declares a `hookloom` marketplace.
#[must_use]
pub fn claude_user_declares_hookloom(settings: &Value) -> bool {
    settings
        .pointer("/extraKnownMarketplaces/hookloom")
        .is_some()
}

/// Whether `source` names a marketplace on this machine's disk, whose path differs between machines.
#[must_use]
pub fn is_local_source(source: &str) -> bool {
    Path::new(source).is_dir()
}

/// Builds the CLI subcommand sequences installing `hookloom` from `source` on `harness`. Claude Code's ends with an
/// update, because installing a plugin that is already installed keeps its recorded version. Claude Code records a
/// marketplace declaration in a settings file, and its user `settings.json` is commonly shared between machines, so
/// a local source is declared in local scope instead: `setup` runs the commands in hookloom's own configuration
/// directory, whose `.claude/settings.local.json` then holds the machine-specific path, and enables the plugin in
/// user scope, which names no path.
#[must_use]
pub fn install_commands(harness: Harness, source: &str, package_root: &Path) -> Vec<Vec<String>> {
    match harness {
        Harness::Claude => {
            let mut add = ["plugin", "marketplace", "add", source]
                .map(str::to_owned)
                .to_vec();
            if is_local_source(source) {
                add.extend(["--scope", "local"].map(str::to_owned));
            }
            vec![
                add,
                ["plugin", "install", PLUGIN_ID, "--scope", "user"]
                    .map(str::to_owned)
                    .to_vec(),
                ["plugin", "update", PLUGIN_ID, "--scope", "user"]
                    .map(str::to_owned)
                    .to_vec(),
            ]
        }
        Harness::Codex => vec![
            vec![
                "plugin".to_owned(),
                "marketplace".to_owned(),
                "add".to_owned(),
                source.to_owned(),
            ],
            vec!["plugin".to_owned(), "add".to_owned(), PLUGIN_ID.to_owned()],
        ],
        Harness::Antigravity => {
            let target = if is_antigravity_plugin_source(source) {
                source.to_owned()
            } else {
                package_root.to_string_lossy().into_owned()
            };
            vec![vec!["plugin".to_owned(), "install".to_owned(), target]]
        }
    }
}

/// Extracts the enabled `hookloom` plugin entry from a harness's `plugin list --json` output.
pub fn listed_plugin(
    harness: Harness,
    listing: &Value,
    env: &EnvMap,
) -> Result<Option<InstalledPlugin>, HookloomError> {
    match harness {
        Harness::Claude => {
            let arr = listing.as_array().ok_or_else(|| {
                HookloomError::Registry("claude plugin list must be a JSON array".to_owned())
            })?;
            for item in arr {
                let obj = item.as_object().ok_or_else(|| {
                    HookloomError::Registry("claude plugin entry must be a JSON object".to_owned())
                })?;
                if obj.get("id").and_then(Value::as_str) != Some(PLUGIN_ID) {
                    continue;
                }
                let version = obj.get("version").and_then(Value::as_str).ok_or_else(|| {
                    HookloomError::Registry("claude plugin entry missing string version".to_owned())
                })?;
                let install_path =
                    obj.get("installPath")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            HookloomError::Registry(
                                "claude plugin entry missing string installPath".to_owned(),
                            )
                        })?;
                let enabled = obj.get("enabled").and_then(Value::as_bool).ok_or_else(|| {
                    HookloomError::Registry("claude plugin entry missing bool enabled".to_owned())
                })?;
                if enabled {
                    return Ok(Some(InstalledPlugin {
                        version: version.to_owned(),
                        directory: PathBuf::from(install_path),
                    }));
                }
            }
            Ok(None)
        }
        Harness::Antigravity => {
            let arr = listing.as_array().ok_or_else(|| {
                HookloomError::Registry("antigravity plugin list must be a JSON array".to_owned())
            })?;
            for item in arr {
                let obj = item.as_object().ok_or_else(|| {
                    HookloomError::Registry(
                        "antigravity plugin entry must be a JSON object".to_owned(),
                    )
                })?;
                if obj.get("name").and_then(Value::as_str) != Some("hookloom") {
                    continue;
                }
                let version = obj
                    .get("version")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let path = obj.get("path").and_then(Value::as_str).ok_or_else(|| {
                    HookloomError::Registry(
                        "antigravity plugin entry missing string path".to_owned(),
                    )
                })?;
                let enabled = obj.get("enabled").and_then(Value::as_bool).ok_or_else(|| {
                    HookloomError::Registry(
                        "antigravity plugin entry missing bool enabled".to_owned(),
                    )
                })?;
                if enabled {
                    return Ok(Some(InstalledPlugin {
                        version: version.to_owned(),
                        directory: PathBuf::from(path),
                    }));
                }
            }
            Ok(None)
        }
        Harness::Codex => {
            let arr = listing
                .get("installed")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    HookloomError::Registry("codex plugin list missing installed array".to_owned())
                })?;
            for item in arr {
                let obj = item.as_object().ok_or_else(|| {
                    HookloomError::Registry("codex plugin entry must be a JSON object".to_owned())
                })?;
                if obj.get("pluginId").and_then(Value::as_str) != Some(PLUGIN_ID) {
                    continue;
                }
                let version = obj.get("version").and_then(Value::as_str).ok_or_else(|| {
                    HookloomError::Registry("codex plugin entry missing string version".to_owned())
                })?;
                let enabled = obj.get("enabled").and_then(Value::as_bool).ok_or_else(|| {
                    HookloomError::Registry("codex plugin entry missing bool enabled".to_owned())
                })?;
                if enabled {
                    let directory = codex_directory(env)
                        .join("plugins")
                        .join("cache")
                        .join("hookloom")
                        .join("hookloom")
                        .join(version);
                    return Ok(Some(InstalledPlugin {
                        version: version.to_owned(),
                        directory,
                    }));
                }
            }
            Ok(None)
        }
    }
}

/// Queries `harness plugin list --json` on the live harness binary.
pub fn installed_plugin(
    harness: Harness,
    env: &EnvMap,
) -> Result<Option<InstalledPlugin>, HookloomError> {
    let binary = program_name(harness);
    let program = find_program(binary, env)
        .ok_or_else(|| HookloomError::Registry(format!("{binary} is not on the PATH")))?;
    let mut args = vec!["plugin", "list", "--json"];
    if harness == Harness::Codex {
        // Unfiltered, Codex also queries its remote marketplaces, so the listing waits on the network.
        args.extend(["--marketplace", MARKETPLACE]);
    }
    let listed = run_program(&program, &args, env, None)?;
    if listed.code != 0 {
        return Err(HookloomError::Registry(format!(
            "{binary} could not list its plugins: {}",
            listed.stderr.trim()
        )));
    }
    let val: Value = serde_json::from_str(&listed.stdout).map_err(|err| {
        HookloomError::InvalidPayload(format!("{binary} returned invalid plugin JSON: {err}"))
    })?;
    listed_plugin(harness, &val, env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_release_with_its_own_marketplace_installs_from_itself() {
        let root = std::env::temp_dir().join(format!("hookloom-market-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(
            marketplace_source(None, &root, "Mearman/hookloom"),
            "Mearman/hookloom"
        );
        assert!(fs::create_dir_all(root.join(".claude-plugin")).is_ok());
        assert!(fs::write(root.join(LOCAL_MARKETPLACE), "{}").is_ok());
        assert_eq!(
            marketplace_source(None, &root, "Mearman/hookloom"),
            root.to_string_lossy()
        );
        assert_eq!(
            marketplace_source(Some("me/fork"), &root, "Mearman/hookloom"),
            "me/fork"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_must_drop_a_hookloom_marketplace_from_another_source() {
        let listing = |source: &str| {
            json!({ "marketplaces": [
                { "name": "other", "marketplaceSource": { "sourceType": "git", "source": "https://example.com/x.git" } },
                { "name": "hookloom", "marketplaceSource": { "sourceType": "git", "source": source } }
            ] })
        };
        assert!(codex_marketplace_elsewhere(
            &listing("https://github.com/Mearman/hookloom.git"),
            "/opt/hookloom"
        ));
        assert!(!codex_marketplace_elsewhere(
            &listing("/opt/hookloom"),
            "/opt/hookloom"
        ));
        assert!(!codex_marketplace_elsewhere(
            &json!({ "marketplaces": [] }),
            "/opt/hookloom"
        ));
    }

    #[test]
    fn claude_code_updates_an_install_it_already_has() {
        let commands = install_commands(
            Harness::Claude,
            "Mearman/hookloom",
            Path::new("/opt/hookloom"),
        );
        assert_eq!(
            commands.last(),
            Some(
                &["plugin", "update", PLUGIN_ID, "--scope", "user"]
                    .map(str::to_owned)
                    .to_vec()
            )
        );
    }

    #[test]
    fn claude_code_declares_a_local_marketplace_outside_its_shared_user_settings() {
        let root =
            std::env::temp_dir().join(format!("hookloom-local-scope-{}", std::process::id()));
        assert!(fs::create_dir_all(&root).is_ok());
        let source = root.to_string_lossy().into_owned();
        let local = install_commands(Harness::Claude, &source, &root);
        assert_eq!(
            local[0],
            [
                "plugin",
                "marketplace",
                "add",
                source.as_str(),
                "--scope",
                "local"
            ]
            .map(str::to_owned)
            .to_vec()
        );
        let remote = install_commands(Harness::Claude, "Mearman/hookloom", &root);
        assert_eq!(
            remote[0],
            ["plugin", "marketplace", "add", "Mearman/hookloom"]
                .map(str::to_owned)
                .to_vec()
        );
        assert!(claude_user_declares_hookloom(
            &json!({ "extraKnownMarketplaces": { "hookloom": {} } })
        ));
        assert!(!claude_user_declares_hookloom(
            &json!({ "extraKnownMarketplaces": {} })
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn antigravity_directory_honours_config_dir_then_gemini_home_then_home() {
        let mut env = EnvMap::new();
        env.insert("HOME".to_owned(), "/tmp/hookloom-home".to_owned());
        assert_eq!(
            antigravity_directory(&env),
            PathBuf::from("/tmp/hookloom-home")
                .join(".gemini")
                .join("config")
        );

        env.insert("GEMINI_HOME".to_owned(), String::new());
        assert_eq!(
            antigravity_directory(&env),
            PathBuf::from("/tmp/hookloom-home")
                .join(".gemini")
                .join("config")
        );

        env.insert("GEMINI_HOME".to_owned(), "/tmp/t3-agy".to_owned());
        assert_eq!(
            antigravity_directory(&env),
            PathBuf::from("/tmp/t3-agy").join("config")
        );

        env.insert(
            "ANTIGRAVITY_CONFIG_DIR".to_owned(),
            "/tmp/custom-agy-config".to_owned(),
        );
        assert_eq!(
            antigravity_directory(&env),
            PathBuf::from("/tmp/custom-agy-config")
        );
    }

    #[cfg(unix)]
    #[test]
    fn codex_is_asked_only_for_the_hookloom_marketplace() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("hookloom-listing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(fs::create_dir_all(&root).is_ok());
        // Stands in for Codex, whose unfiltered listing also waits on remote marketplaces.
        let script = root.join("codex");
        assert!(
            fs::write(
                &script,
                r#"#!/bin/sh
[ "$*" = "plugin list --json --marketplace hookloom" ] || { echo "would query remote marketplaces: $*" >&2; exit 1; }
echo '{"installed":[{"pluginId":"hookloom@hookloom","version":"1.0.0","enabled":true}]}'
"#,
            )
            .is_ok()
        );
        assert!(fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).is_ok());
        let env = EnvMap::from([("PATH".to_owned(), root.display().to_string())]);

        let found = installed_plugin(Harness::Codex, &env);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            found
                .map(|plugin| plugin.map(|p| p.version))
                .map_err(|err| err.to_string()),
            Ok(Some("1.0.0".to_owned()))
        );
    }
}
