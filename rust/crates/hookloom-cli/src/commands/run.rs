//! High-level `hookloom` CLI commands (`setup`, `status`, `validate`, `import`, `rollback`, `examples`).

use crate::commands::codex::{CodexHook, list_hooks};
use crate::commands::harnesses::{
    InstalledPlugin, PLUGIN_ID, claude_user_declares_hookloom, codex_marketplace_elsewhere,
    install_commands, installed_plugin, is_local_source, marketplace_source, native_hook_files,
    prepare_antigravity_source, program_name,
};
use crate::commands::programs::{find_program, run_program, run_program_in};
use crate::commands::round_trip::round_trip;
use crate::examples::catalogue::{examples, find_example};
use crate::examples::install::{add_example, remove_example};
use crate::migrate::apply::{EMPTY_REGISTRY, Locations, apply, plan, rollback};
use hookloom_core::dispatch::state::now_millis;
use hookloom_core::error::HookloomError;
use hookloom_core::events::Harness;
use hookloom_core::files::atomic_write;
use hookloom_core::paths::{
    EnvMap, claude_directory, configuration_directory, current_env, registry_path,
};
use hookloom_core::registry::check::check_registry;
use hookloom_core::registry::schema::{Group, parse_registry};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_SOURCE: &str = "Mearman/hookloom";
const EXAMPLES_SHOWN: usize = 3;
const APPROVAL_STEPS: &str = "Approve the hooks in Codex before they run: start codex, enter /hooks and trust the hookloom entries. Codex asks again after each plugin update.";

/// Injectable command environment, clock, and output sink for testable CLI execution.
#[derive(Debug, Clone)]
pub struct Io {
    /// Environment variable snapshot.
    pub env: EnvMap,
    /// Working directory of invocation.
    pub cwd: PathBuf,
    /// Clock milliseconds since UNIX epoch (for migration backups).
    pub now_ms: u64,
    /// Captured output lines (also printed when `stream_stdout == true`).
    pub lines: Vec<String>,
    /// Print each output line immediately to stdout.
    pub stream_stdout: bool,
}

impl Io {
    /// Captures live process environment and working directory, printing lines to stdout.
    #[must_use]
    pub fn stdio() -> Self {
        Self {
            env: current_env(),
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            now_ms: now_millis(),
            lines: Vec::new(),
            stream_stdout: true,
        }
    }

    /// Creates a buffered silent `Io` instance for unit & integration tests.
    #[must_use]
    pub fn buffered(env: EnvMap, cwd: PathBuf, now_ms: u64) -> Self {
        Self {
            env,
            cwd,
            now_ms,
            lines: Vec::new(),
            stream_stdout: false,
        }
    }

    /// Appends one output line to `self.lines` and prints to stdout when enabled.
    pub fn say(&mut self, line: impl Into<String>) {
        let s = line.into();
        if self.stream_stdout {
            println!("{s}");
        }
        self.lines.push(s);
    }
}

/// Options accepted by `hookloom setup`.
#[derive(Debug, Clone, Default)]
pub struct SetupOptions {
    /// Explicit harnesses to install into (empty installs into all detected on `PATH`).
    pub harnesses: Vec<Harness>,
    /// Plugin marketplace or directory source (`Mearman/hookloom` by default).
    pub source: Option<String>,
    /// Package root override for local staged installs.
    pub package_root: Option<PathBuf>,
}

/// Options accepted by `hookloom import`.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    /// Harnesses to inspect or migrate (empty inspects all detected on `PATH`).
    pub harnesses: Vec<Harness>,
    /// Perform writes instead of dry-run reporting.
    pub apply: bool,
    /// Confirm harness restarts / reloads were acknowledged.
    pub acknowledge_restart: bool,
    /// Confirm Codex dispatcher review model was acknowledged.
    pub acknowledge_codex_review: bool,
}

fn present(env: &EnvMap) -> Vec<Harness> {
    Harness::ALL
        .into_iter()
        .filter(|h| find_program(program_name(*h), env).is_some())
        .collect()
}

fn chosen(io: &Io, requested: &[Harness]) -> Result<Vec<Harness>, HookloomError> {
    let selected = if requested.is_empty() {
        present(&io.env)
    } else {
        requested.to_vec()
    };
    if selected.is_empty() {
        return Err(HookloomError::Registry(
            "neither claude, codex nor agy is on the PATH".to_owned(),
        ));
    }
    Ok(selected)
}

fn recorded_bin(env: &EnvMap) -> PathBuf {
    configuration_directory(env).join("bin")
}

fn resolve_package_root(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().and_then(|d| d.parent()).map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn install_harness(
    io: &mut Io,
    harness: Harness,
    source: &str,
    package_root: &Path,
) -> Result<(), HookloomError> {
    let binary = program_name(harness);
    let program = find_program(binary, &io.env)
        .ok_or_else(|| HookloomError::Registry(format!("{binary} is not on the PATH")))?;
    let prepared = if harness == Harness::Antigravity {
        Some(prepare_antigravity_source(source, package_root)?)
    } else {
        None
    };
    let effective_source = prepared.as_ref().map_or(source, |p| p.target.as_str());
    if harness == Harness::Codex {
        let listed = run_program(
            &program,
            &["plugin", "marketplace", "list", "--json"],
            &io.env,
            None,
        )?;
        let listing: Value = serde_json::from_str(&listed.stdout).map_err(|err| {
            HookloomError::InvalidPayload(format!(
                "unexpected codex plugin marketplace list output: {err}"
            ))
        })?;
        if codex_marketplace_elsewhere(&listing, effective_source) {
            run_checked(
                &program,
                binary,
                &["plugin", "marketplace", "remove", "hookloom"],
                &io.env,
                None,
            )?;
        }
    }
    // A local Claude Code marketplace is declared in hookloom's own configuration directory, never in the user
    // settings Claude Code shares between machines; an earlier release's user declaration is removed first, which
    // also uninstalls the plugin until the commands below install it again.
    let working_directory = if harness == Harness::Claude && is_local_source(effective_source) {
        let settings = claude_directory(&io.env).join("settings.json");
        let declared = fs::read_to_string(&settings)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .is_some_and(|value| claude_user_declares_hookloom(&value));
        if declared {
            run_checked(
                &program,
                binary,
                &[
                    "plugin",
                    "marketplace",
                    "remove",
                    "hookloom",
                    "--scope",
                    "user",
                ],
                &io.env,
                None,
            )?;
        }
        let directory = configuration_directory(&io.env);
        fs::create_dir_all(&directory)?;
        Some(directory)
    } else {
        None
    };
    for cmd_args in install_commands(harness, effective_source, package_root) {
        let refs: Vec<&str> = cmd_args.iter().map(String::as_str).collect();
        run_checked(
            &program,
            binary,
            &refs,
            &io.env,
            working_directory.as_deref(),
        )?;
    }
    io.say(format!("{harness}: installed {PLUGIN_ID} from {source}"));
    Ok(())
}

/// Runs `program` (named `binary` in errors) with `args`, in `cwd` when given, failing with its output when it exits non-zero.
fn run_checked(
    program: &Path,
    binary: &str,
    args: &[&str],
    env: &EnvMap,
    cwd: Option<&Path>,
) -> Result<(), HookloomError> {
    let finished = run_program_in(program, args, env, None, cwd)?;
    if finished.code == 0 {
        return Ok(());
    }
    let err_text = if finished.stderr.trim().is_empty() {
        finished.stdout.trim()
    } else {
        finished.stderr.trim()
    };
    Err(HookloomError::Registry(format!(
        "{binary} {} failed: {err_text}",
        args.join(" ")
    )))
}

/// Runs `hookloom setup`.
pub fn setup(io: &mut Io, options: &SetupOptions) -> Result<i32, HookloomError> {
    let selected = chosen(io, &options.harnesses)?;
    let pkg_root = resolve_package_root(options.package_root.as_deref());
    for &harness in &selected {
        let source = if harness == Harness::Antigravity {
            options
                .source
                .clone()
                .unwrap_or_else(|| DEFAULT_SOURCE.to_owned())
        } else {
            marketplace_source(options.source.as_deref(), &pkg_root, DEFAULT_SOURCE)
        };
        install_harness(io, harness, &source, &pkg_root)?;
    }

    let reg_path = registry_path(&io.env);
    if reg_path.exists() {
        io.say(format!("registry: kept {}", reg_path.display()));
    } else {
        atomic_write(&reg_path, EMPTY_REGISTRY)?;
        io.say(format!("registry: created {}", reg_path.display()));
    }

    if !cfg!(windows) {
        let exe = std::env::current_exe()
            .ok()
            .or_else(|| find_program("hookloom", &io.env))
            .unwrap_or_else(|| PathBuf::from("hookloom"));
        let bin_str = exe.to_string_lossy().into_owned();
        atomic_write(&recorded_bin(&io.env), &format!("{bin_str}\n"))?;
        io.say(format!("hookloom: recorded {bin_str}"));
    }

    if selected.contains(&Harness::Claude) {
        io.say("Restart open Claude Code sessions, or run /reload-plugins in each.");
    }
    if selected.contains(&Harness::Codex) {
        io.say(format!(
            "{APPROVAL_STEPS} Then restart open Codex sessions."
        ));
    }
    if selected.contains(&Harness::Antigravity) {
        io.say("Restart open Antigravity sessions to load the updated plugin.");
    }
    Ok(0)
}

fn registry_problems(path: &Path) -> Vec<String> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(err) => return vec![err.to_string()],
    };
    let val: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(err) => return vec![err.to_string()],
    };
    let registry = match parse_registry(&val) {
        Ok(r) => r,
        Err(err) => return vec![err.to_string()],
    };
    check_registry(&registry, &Harness::ALL)
        .into_iter()
        .map(|p| format!("{} {}: {}", p.harness, p.event, p.message))
        .collect()
}

/// Runs `hookloom validate [<registry file>]`.
pub fn validate(io: &mut Io, path: Option<&Path>) -> i32 {
    let target = path
        .map(Path::to_path_buf)
        .unwrap_or_else(|| registry_path(&io.env));
    let problems = registry_problems(&target);
    if problems.is_empty() {
        io.say(format!("{}: valid", target.display()));
        0
    } else {
        for problem in problems {
            io.say(format!("{}: {problem}", target.display()));
        }
        1
    }
}

fn unapproved_codex_hooks(io: &Io) -> Result<Vec<String>, HookloomError> {
    let codex_bin = find_program("codex", &io.env)
        .ok_or_else(|| HookloomError::Registry("codex is not on the PATH".to_owned()))?;
    let hooks: Vec<CodexHook> = list_hooks(&codex_bin, &io.cwd, &io.env)?
        .into_iter()
        .filter(|h| h.plugin_id.as_deref() == Some(PLUGIN_ID))
        .collect();
    if hooks.is_empty() {
        return Ok(vec!["Codex lists no hookloom hooks".to_owned()]);
    }
    Ok(hooks
        .into_iter()
        .filter(|h| h.enabled && h.trust_status != "trusted")
        .map(|h| format!("{} is {}", h.event_name, h.trust_status))
        .collect())
}

fn check_harness_status(io: &mut Io, harness: Harness) -> Result<bool, HookloomError> {
    let Some(plugin): Option<InstalledPlugin> = installed_plugin(harness, &io.env)? else {
        io.say(format!("{harness}: the plugin is not installed"));
        return Ok(false);
    };
    io.say(format!("{harness}: installed {}", plugin.version));
    let mut healthy = true;
    if harness == Harness::Codex {
        let waiting = unapproved_codex_hooks(io)?;
        if waiting.is_empty() {
            io.say("codex: hooks approved");
        } else {
            healthy = false;
            let preview: Vec<&str> = waiting
                .iter()
                .take(EXAMPLES_SHOWN)
                .map(String::as_str)
                .collect();
            io.say(format!(
                "codex: {} hooks need approval ({}). {APPROVAL_STEPS}",
                waiting.len(),
                preview.join(", ")
            ));
        }
    }
    match round_trip(harness, &plugin, &io.env) {
        Ok(()) => io.say(format!(
            "{harness}: a test hook ran through the installed plugin"
        )),
        Err(err) => {
            healthy = false;
            io.say(format!(
                "{harness}: the installed plugin did not run a test hook: {err}"
            ));
        }
    }
    Ok(healthy)
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

fn bin_status(io: &mut Io) -> bool {
    if cfg!(windows) {
        return true;
    }
    let file = recorded_bin(&io.env);
    if !file.exists() {
        io.say("hookloom: none recorded, so hooks start only where the harness's PATH has hookloom. Run hookloom setup.");
        return true;
    }
    let Ok(raw) = fs::read_to_string(&file) else {
        io.say("hookloom: could not read recorded path. Run hookloom setup.");
        return false;
    };
    let bin = raw.trim();
    if is_executable_file(Path::new(bin)) {
        io.say(format!("hookloom: {bin}"));
        true
    } else {
        io.say(format!(
            "hookloom: the recorded {bin} cannot be run. Run hookloom setup."
        ));
        false
    }
}

/// Runs `hookloom status`.
pub fn status(io: &mut Io, requested: &[Harness]) -> Result<i32, HookloomError> {
    let mut healthy = bin_status(io);
    let reg_path = registry_path(&io.env);
    if reg_path.exists() {
        let valid = validate(io, Some(&reg_path)) == 0;
        healthy = healthy && valid;
    } else {
        io.say(format!("registry: none at {}", reg_path.display()));
    }
    let selected = chosen(io, requested)?;
    let mut all_ok = true;
    for harness in selected {
        if !check_harness_status(io, harness)? {
            all_ok = false;
        }
    }
    Ok(if healthy && all_ok { 0 } else { 1 })
}

fn locations(env: &EnvMap) -> Locations {
    Locations {
        state: configuration_directory(env),
        registry: registry_path(env),
        native: native_hook_files(env),
    }
}

fn import_preconditions(
    io: &Io,
    selected: &[Harness],
    options: &ImportOptions,
) -> Result<Vec<String>, HookloomError> {
    let mut missing = Vec::new();
    if !options.acknowledge_restart {
        missing.push(
            "pass --acknowledge-restart: reload or restart Claude Code sessions and close Codex sessions first, because a Claude session that has not reloaded loses the moved hooks and an open Codex session runs them twice"
                .to_owned(),
        );
    }
    if selected.contains(&Harness::Codex) && !options.acknowledge_codex_review {
        missing.push(
            "pass --acknowledge-codex-review: Codex approves the dispatcher once, not each hook, so later registry edits run without review"
                .to_owned(),
        );
    }
    for &harness in selected {
        if installed_plugin(harness, &io.env)?.is_none() {
            missing.push(format!(
                "{harness}: the plugin is not installed; run hookloom setup first"
            ));
        } else if harness == Harness::Codex && !unapproved_codex_hooks(io)?.is_empty() {
            missing.push(format!(
                "codex: the plugin's hooks are not all approved. {APPROVAL_STEPS}"
            ));
        }
    }
    Ok(missing)
}

fn codex_inline_hooks(env: &EnvMap) -> bool {
    let Some(codex_hooks) = native_hook_files(env).get(&Harness::Codex).cloned() else {
        return false;
    };
    let Some(parent) = codex_hooks.parent() else {
        return false;
    };
    let config = parent.join("config.toml");
    let Ok(text) = fs::read_to_string(config) else {
        return false;
    };
    text.lines()
        .any(|line| line.trim_start().starts_with("[[hooks."))
}

fn moved_handler_count(group: &Value) -> usize {
    group
        .as_object()
        .and_then(|o| o.get("hooks"))
        .and_then(Value::as_array)
        .map_or(1, Vec::len)
}

/// Runs `hookloom import` (dry-run by default; migrates files when `options.apply == true`).
pub fn import_hooks(io: &mut Io, options: &ImportOptions) -> Result<i32, HookloomError> {
    let selected = chosen(io, &options.harnesses)?;
    let locs = locations(&io.env);
    let migration = plan(&locs, &selected)?;

    for (harness, hp) in &migration.plans {
        let count: usize = hp.moved.iter().map(|m| moved_handler_count(&m.group)).sum();
        let native_path = locs
            .native
            .get(harness)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        io.say(format!(
            "{harness}: {count} hooks would move into the registry, {} stay in {native_path}",
            hp.staying.len()
        ));
        for entry in &hp.staying {
            io.say(format!(
                "  stays: {} {}: {}",
                entry.event, entry.handler, entry.reason
            ));
        }
    }
    if selected.contains(&Harness::Codex) && codex_inline_hooks(&io.env) {
        io.say("codex: hooks written inline in config.toml are not imported and stay there");
    }
    if !options.apply {
        io.say("Nothing was changed. Run again with --apply to migrate.");
        return Ok(0);
    }

    let moving: Vec<Harness> = migration
        .plans
        .iter()
        .filter(|(_, hp)| !hp.moved.is_empty())
        .map(|(h, _)| *h)
        .collect();
    let missing = import_preconditions(io, &moving, options)?;
    if !missing.is_empty() {
        for reason in missing {
            io.say(reason);
        }
        return Ok(1);
    }

    match apply(&locs, &selected, io.now_ms)? {
        None => io.say("There was nothing to move."),
        Some(name) => io.say(format!("Migrated. Undo with: hookloom rollback {name}")),
    }
    let _unused: Option<Group> = None;
    Ok(0)
}

/// Runs `hookloom rollback [<migration>]`.
pub fn rollback_import(io: &mut Io, requested: Option<&str>) -> Result<i32, HookloomError> {
    let locs = locations(&io.env);
    let (name, files) = rollback(&locs, requested)?;
    io.say(format!("Rolled back {name}:"));
    for file in files {
        io.say(format!("  {}: {}", file.how.as_str(), file.path.display()));
    }
    Ok(0)
}

/// Runs `hookloom examples [list | add <name>... | remove <name>...]`.
pub fn manage_examples(
    io: &mut Io,
    action: Option<&str>,
    names: &[String],
) -> Result<i32, HookloomError> {
    match action {
        None | Some("list") => {
            for ex in examples() {
                let tail = if ex.needs.is_empty() {
                    String::new()
                } else {
                    format!(" Needs {}.", ex.needs.join(" and "))
                };
                io.say(format!("{}: {}{tail}", ex.name, ex.summary));
            }
            Ok(0)
        }
        Some(verb @ ("add" | "remove")) => {
            if names.is_empty() {
                return Err(HookloomError::Registry(format!(
                    "name the examples to {verb}; hookloom examples lists them"
                )));
            }
            let mut chosen_examples = Vec::with_capacity(names.len());
            for name in names {
                let ex = find_example(name).ok_or_else(|| {
                    HookloomError::Registry(format!(
                        "there is no example called {name}; hookloom examples lists them"
                    ))
                })?;
                chosen_examples.push(ex);
            }
            let reg_path = registry_path(&io.env);
            let windows = cfg!(windows);
            for ex in chosen_examples {
                if verb == "add" {
                    add_example(&reg_path, ex, windows)?;
                    io.say(format!("Added {} to {}", ex.name, reg_path.display()));
                } else {
                    remove_example(&reg_path, ex.name)?;
                    io.say(format!("Removed {} from {}", ex.name, reg_path.display()));
                }
            }
            Ok(0)
        }
        Some(other) => Err(HookloomError::Registry(format!(
            "unknown examples action {other}; use list, add or remove"
        ))),
    }
}
