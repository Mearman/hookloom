//! Writes planned native hook migrations after persisting a full rollback journal, and undoes them safely.

use crate::migrate::plan::{ANTIGRAVITY_GROUP_EVENTS, HarnessPlan, Moved, plan_import};
use hookloom_core::dispatch::state::sha256_hex;
use hookloom_core::error::HookloomError;
use hookloom_core::events::Harness;
use hookloom_core::files::atomic_write;
use hookloom_core::lock::with_lock;
use hookloom_core::registry::check::check_registry;
use hookloom_core::registry::schema::parse_registry;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Canonical raw GitHub URL of the `hookloom` registry JSON Schema.
pub const REGISTRY_SCHEMA_URL: &str =
    "https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/registry.schema.json";

/// Empty registry file template emitted by `hookloom setup` and initial migrations.
pub const EMPTY_REGISTRY: &str = "{\n  \"$schema\": \"https://raw.githubusercontent.com/Mearman/hookloom/main/schemas/registry.schema.json\",\n  \"hooks\": {}\n}\n";

/// Paths coordinated during migration and rollback.
#[derive(Debug, Clone)]
pub struct Locations {
    /// Directory storing advisory lock and backup journals.
    pub state: PathBuf,
    /// Path to `hookloom` registry JSON.
    pub registry: PathBuf,
    /// Per-harness native hook file paths (`settings.json` / `hooks.json`).
    pub native: BTreeMap<Harness, PathBuf>,
}

/// Result of planning migrations across a set of harnesses.
#[derive(Debug, Clone)]
pub struct Migration {
    /// Per-harness migration plan paired with its target harness.
    pub plans: Vec<(Harness, HarnessPlan)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupFile {
    path: String,
    before: Option<String>,
    after_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MovedRecord {
    harness: Harness,
    event: String,
    group: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupRecord {
    rolled_back: bool,
    files: Vec<BackupFile>,
    moved: Vec<MovedRecord>,
}

/// How an individual file was handled during rollback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreKind {
    /// File already matched its pre-migration state.
    RestoredUnchanged,
    /// File restored byte-for-byte from backup (or removed if newly created).
    Restored,
    /// File changed after migration: later edits preserved while reversing moved entries.
    Merged,
}

impl RestoreKind {
    /// Human label matching `src/migrate/apply.ts` (`untouched` / `restored` / `merged`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RestoredUnchanged => "untouched",
            Self::Restored => "restored",
            Self::Merged => "merged",
        }
    }
}

/// Summary of one restored file returned by [`rollback`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    /// Target file path.
    pub path: PathBuf,
    /// Restoration mode applied.
    pub how: RestoreKind,
}

fn read_opt(path: &Path) -> Result<Option<String>, HookloomError> {
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(fs::read_to_string(path)?))
}

fn content_hash(content: Option<&str>) -> String {
    match content {
        None => String::new(),
        Some(text) => sha256_hex(text.as_bytes()),
    }
}

fn parse_object_doc(path: &Path, content: &str) -> Result<Map<String, Value>, HookloomError> {
    let val: Value = serde_json::from_str(content).map_err(|err| {
        HookloomError::Registry(format!("{}: invalid JSON: {err}", path.display()))
    })?;
    match val {
        Value::Object(map) => Ok(map),
        _ => Err(HookloomError::Registry(format!(
            "{} does not hold a JSON object",
            path.display()
        ))),
    }
}

fn serialise_pretty(value: &Value) -> Result<String, HookloomError> {
    let s = serde_json::to_string_pretty(value)
        .map_err(|err| HookloomError::InvalidPayload(format!("failed serializing JSON: {err}")))?;
    Ok(format!("{s}\n"))
}

fn native_hooks_map(
    harness: Harness,
    path: &Path,
    content: Option<&str>,
) -> Result<Map<String, Value>, HookloomError> {
    let Some(raw) = content else {
        return Ok(Map::new());
    };
    let parsed = parse_object_doc(path, raw)?;
    if harness == Harness::Antigravity {
        return Ok(parsed);
    }
    match parsed.get("hooks") {
        None => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map.clone()),
        Some(_) => Err(HookloomError::Registry(format!(
            "{}: hooks is not an object",
            path.display()
        ))),
    }
}

fn native_path(locations: &Locations, harness: Harness) -> Result<&PathBuf, HookloomError> {
    locations.native.get(&harness).ok_or_else(|| {
        HookloomError::Registry(format!("missing native hook location for {harness}"))
    })
}

/// Computes migration plans across `selected` harnesses without modifying files on disk.
pub fn plan(locations: &Locations, selected: &[Harness]) -> Result<Migration, HookloomError> {
    let mut plans = Vec::with_capacity(selected.len());
    for &harness in selected {
        let path = native_path(locations, harness)?;
        let content = read_opt(path)?;
        let hooks = native_hooks_map(harness, path, content.as_deref())?;
        let planned = plan_import(harness, &hooks)?;
        plans.push((harness, planned));
    }
    Ok(Migration { plans })
}

fn events_of(registry: &Map<String, Value>) -> Map<String, Value> {
    match registry.get("hooks").and_then(Value::as_object) {
        Some(hooks) => hooks.clone(),
        None => registry.clone(),
    }
}

fn with_registry(
    mut registry: Map<String, Value>,
    change: impl FnOnce(&Map<String, Value>) -> Map<String, Value>,
) -> Map<String, Value> {
    if let Some(Value::Object(hooks)) = registry.get("hooks") {
        let next = change(hooks);
        registry.insert("hooks".to_owned(), Value::Object(next));
        registry
    } else {
        change(&registry)
    }
}

fn add_missing(mut events: Map<String, Value>, additions: &[Moved]) -> Map<String, Value> {
    for addition in additions {
        let existing = events
            .get(&addition.event)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if existing.iter().any(|item| item == &addition.group) {
            continue;
        }
        let mut next = existing;
        next.push(addition.group.clone());
        events.insert(addition.event.clone(), Value::Array(next));
    }
    events
}

fn backups_dir(state: &Path) -> PathBuf {
    state.join("backups")
}

/// Formats UNIX epoch milliseconds as filesystem-safe UTC `YYYY-MM-DDTHH-MM-SS.mmmZ`.
#[must_use]
pub fn format_backup_timestamp(now_ms: u64) -> String {
    let total_secs = now_ms / 1_000;
    let millis = now_ms % 1_000;
    let secs_of_day = total_secs % 86_400;
    let days = i64::try_from(total_secs / 86_400).unwrap_or(0);

    // Howard Hinnant's civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;
    format!("{year:04}-{m:02}-{d:02}T{hour:02}-{minute:02}-{second:02}.{millis:03}Z")
}

struct PlannedChange {
    path: PathBuf,
    before: Option<String>,
    after: String,
}

/// Applies planned hook migrations atomically after capturing a full rollback backup,
/// returning `Some(backup_name)` or `None` when nothing needed to move.
pub fn apply(
    locations: &Locations,
    selected: &[Harness],
    now_ms: u64,
) -> Result<Option<String>, HookloomError> {
    with_lock(
        &locations.state.join("lock"),
        || -> Result<Option<String>, HookloomError> {
            let registry_before = read_opt(&locations.registry)?;
            let mut native_before = BTreeMap::new();
            for &harness in selected {
                let path = native_path(locations, harness)?;
                native_before.insert(harness, read_opt(path)?);
            }
            let migration = plan(locations, selected)?;
            let mut moved_entries = Vec::new();
            for (harness, hp) in &migration.plans {
                for m in &hp.moved {
                    moved_entries.push((*harness, m.clone()));
                }
            }
            if moved_entries.is_empty() {
                return Ok(None);
            }

            let moved_only: Vec<Moved> = moved_entries.iter().map(|(_, m)| m.clone()).collect();
            let registry_doc = parse_object_doc(
                &locations.registry,
                registry_before.as_deref().unwrap_or(EMPTY_REGISTRY),
            )?;
            let updated_registry = Value::Object(with_registry(registry_doc, |events| {
                add_missing(events.clone(), &moved_only)
            }));
            let registry_after = serialise_pretty(&updated_registry)?;

            let parsed = parse_registry(&updated_registry)?;
            let problems = check_registry(&parsed, &Harness::ALL);
            if !problems.is_empty() {
                let detail = problems
                    .iter()
                    .map(|p| format!("{}: {}", p.event, p.message))
                    .collect::<Vec<_>>()
                    .join("; ");
                return Err(HookloomError::Registry(format!(
                    "the registry would not run: {detail}"
                )));
            }

            let mut changes = vec![PlannedChange {
                path: locations.registry.clone(),
                before: registry_before.clone(),
                after: registry_after,
            }];

            for (harness, hp) in &migration.plans {
                if hp.moved.is_empty() {
                    continue;
                }
                let path = native_path(locations, *harness)?.clone();
                let Some(before) = native_before.get(harness).and_then(|o| o.clone()) else {
                    continue;
                };
                let after_val = if *harness == Harness::Antigravity {
                    Value::Object(hp.remaining.clone())
                } else {
                    let mut doc = parse_object_doc(&path, &before)?;
                    doc.insert("hooks".to_owned(), Value::Object(hp.remaining.clone()));
                    Value::Object(doc)
                };
                changes.push(PlannedChange {
                    path,
                    before: Some(before),
                    after: serialise_pretty(&after_val)?,
                });
            }

            let mut name = format_backup_timestamp(now_ms);
            let backups_root = backups_dir(&locations.state);
            if backups_root.join(&name).exists() {
                let mut suffix = 1u32;
                while backups_root.join(format!("{name}-{suffix}")).exists() {
                    suffix += 1;
                }
                name = format!("{name}-{suffix}");
            }

            let backup_dir = backups_root.join(&name);
            fs::create_dir_all(&backup_dir)?;

            let backup = BackupRecord {
                rolled_back: false,
                files: changes
                    .iter()
                    .map(|c| BackupFile {
                        path: c.path.to_string_lossy().into_owned(),
                        before: c.before.clone(),
                        after_hash: content_hash(Some(&c.after)),
                    })
                    .collect(),
                moved: moved_entries
                    .into_iter()
                    .filter_map(|(harness, m)| {
                        m.group.as_object().map(|group| MovedRecord {
                            harness,
                            event: m.event,
                            group: group.clone(),
                        })
                    })
                    .collect(),
            };
            let backup_json = serialise_pretty(&serde_json::to_value(&backup).map_err(|err| {
                HookloomError::InvalidPayload(format!("failed encoding backup record: {err}"))
            })?)?;
            atomic_write(&backup_dir.join("backup.json"), &backup_json)?;

            for change in &changes {
                if read_opt(&change.path)? != change.before {
                    return Err(HookloomError::Registry(format!(
                        "{} changed while the migration was being prepared; run it again",
                        change.path.display()
                    )));
                }
            }
            // Write registry first so hooks never disappear from both places simultaneously.
            for change in &changes {
                atomic_write(&change.path, &change.after)?;
            }
            Ok(Some(name))
        },
    )?
}

fn load_backup(state: &Path, name: &str) -> Result<BackupRecord, HookloomError> {
    let path = backups_dir(state).join(name).join("backup.json");
    let raw = fs::read_to_string(&path)?;
    serde_json::from_str::<BackupRecord>(&raw).map_err(|err| {
        HookloomError::Registry(format!("{}: invalid backup record: {err}", path.display()))
    })
}

fn latest_backup_name(state: &Path) -> Result<Option<String>, HookloomError> {
    let root = backups_dir(state);
    if !root.exists() {
        return Ok(None);
    }
    let mut names: Vec<String> = fs::read_dir(&root)?
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect();
    names.sort();
    names.reverse();
    for name in names {
        if let Ok(record) = load_backup(state, &name)
            && !record.rolled_back
        {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

fn strip_harnesses_field(group: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    for (k, v) in group {
        if k != "harnesses" {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

fn with_antigravity_returning(
    mut parsed: Map<String, Value>,
    returning: &[Moved],
) -> Map<String, Value> {
    let key = "hookloom-restored";
    let base = parsed
        .get(key)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut items = Vec::new();
    for entry in returning {
        if ANTIGRAVITY_GROUP_EVENTS.contains(&entry.event.as_str()) {
            items.push(entry.clone());
        } else if let Some(handlers) = entry
            .group
            .as_object()
            .and_then(|o| o.get("hooks"))
            .and_then(Value::as_array)
        {
            for handler in handlers {
                if handler.is_object() {
                    items.push(Moved {
                        event: entry.event.clone(),
                        group: handler.clone(),
                    });
                }
            }
        }
    }
    parsed.insert(key.to_owned(), Value::Object(add_missing(base, &items)));
    parsed
}

/// Undoes `requested` migration (or the newest un-reverted migration when `None`).
pub fn rollback(
    locations: &Locations,
    requested: Option<&str>,
) -> Result<(String, Vec<Restored>), HookloomError> {
    with_lock(
        &locations.state.join("lock"),
        || -> Result<(String, Vec<Restored>), HookloomError> {
            let name = match requested {
                Some(explicit) => explicit.to_owned(),
                None => latest_backup_name(&locations.state)?.ok_or_else(|| {
                    HookloomError::Registry("there is no migration to roll back".to_owned())
                })?,
            };
            let mut backup = load_backup(&locations.state, &name)?;
            if backup.rolled_back {
                return Err(HookloomError::Registry(format!(
                    "{name} has already been rolled back"
                )));
            }

            let mut results = Vec::with_capacity(backup.files.len());
            for entry in &backup.files {
                let path = PathBuf::from(&entry.path);
                let current = read_opt(&path)?;
                if current.as_deref() == entry.before.as_deref() {
                    results.push(Restored {
                        path,
                        how: RestoreKind::RestoredUnchanged,
                    });
                    continue;
                }
                if content_hash(current.as_deref()) == entry.after_hash || current.is_none() {
                    match &entry.before {
                        None => {
                            let _ = fs::remove_file(&path);
                        }
                        Some(prev) => atomic_write(&path, prev)?,
                    }
                    results.push(Restored {
                        path,
                        how: RestoreKind::Restored,
                    });
                    continue;
                }

                let current_str = current.unwrap_or_default();
                let parsed = parse_object_doc(&path, &current_str)?;
                if path == locations.registry {
                    let moved = &backup.moved;
                    let updated = Value::Object(with_registry(parsed, |events| {
                        let mut out = Map::new();
                        for (event, groups_val) in events {
                            let Some(groups) = groups_val.as_array() else {
                                out.insert(event.clone(), groups_val.clone());
                                continue;
                            };
                            let filtered: Vec<Value> = groups
                                .iter()
                                .filter(|g| {
                                    !moved.iter().any(|m| {
                                        &m.event == event && g.as_object() == Some(&m.group)
                                    })
                                })
                                .cloned()
                                .collect();
                            out.insert(event.clone(), Value::Array(filtered));
                        }
                        out
                    }));
                    atomic_write(&path, &serialise_pretty(&updated)?)?;
                } else {
                    let harness = Harness::ALL
                        .into_iter()
                        .find(|h| locations.native.get(h) == Some(&path));
                    let returning: Vec<Moved> = backup
                        .moved
                        .iter()
                        .filter(|m| Some(m.harness) == harness)
                        .map(|m| Moved {
                            event: m.event.clone(),
                            group: strip_harnesses_field(&m.group),
                        })
                        .collect();
                    if harness == Some(Harness::Antigravity) {
                        let updated = Value::Object(with_antigravity_returning(parsed, &returning));
                        atomic_write(&path, &serialise_pretty(&updated)?)?;
                    } else {
                        let mut next = parsed.clone();
                        let existing_hooks = native_hooks_map(
                            harness.unwrap_or(Harness::Claude),
                            &path,
                            Some(&current_str),
                        )?;
                        let merged = add_missing(
                            events_of(&Map::from_iter([(
                                "hooks".to_owned(),
                                Value::Object(existing_hooks),
                            )])),
                            &returning,
                        );
                        next.insert("hooks".to_owned(), Value::Object(merged));
                        atomic_write(&path, &serialise_pretty(&Value::Object(next))?)?;
                    }
                }

                results.push(Restored {
                    path,
                    how: RestoreKind::Merged,
                });
            }

            backup.rolled_back = true;
            let updated_backup =
                serialise_pretty(&serde_json::to_value(&backup).map_err(|err| {
                    HookloomError::InvalidPayload(format!("failed encoding backup state: {err}"))
                })?)?;
            atomic_write(
                &backups_dir(&locations.state)
                    .join(&name)
                    .join("backup.json"),
                &updated_backup,
            )?;
            Ok((name, results))
        },
    )?
}
