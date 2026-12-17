//! On user prompts, warns when the GitHub default branch has failing CI, scaled by urgency pressure.

use crate::commands::programs::{find_program, run_program};
use crate::examples::hook::{Answer, context};
use crate::examples::pressure::{Limits, Notice, Told, age_pressure, due, elapsed};
use crate::examples::private_references::origin_repository;
use hookloom_core::dispatch::payload::{Payload, string_field};
use hookloom_core::dispatch::state::{digest, now_millis, read_record, write_record};
use hookloom_core::error::HookloomError;
use hookloom_core::lock::with_lock;
use hookloom_core::paths::{EnvMap, cache_directory, current_env};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Minimum interval (`5 minutes` in ms) between remote CI queries for the same repository.
pub const QUERY_INTERVAL_MILLISECONDS: u64 = 300_000;
const ROUTINE_INTERVAL_MILLISECONDS: u64 = 1_800_000;
const SAME_FINDINGS_FLOOR_MILLISECONDS: u64 = 3_600_000;
const LOOKUP_TIMEOUT_MS: u64 = 4_000;
const RUNS_PER_PAGE: usize = 100;
const URGENT_PRESSURE: f64 = 0.5;

/// Minimal GitHub Actions workflow run shape needed by [`assess`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// Workflow definition identifier.
    pub workflow_id: u64,
    /// Human-readable workflow name.
    pub name: String,
    /// Web URL to the workflow run.
    pub html_url: String,
    /// Numeric workflow run identifier.
    pub id: u64,
    /// Target commit SHA.
    pub head_sha: String,
    /// ISO-8601 / RFC-3339 creation timestamp.
    pub created_at: String,
    /// Workflow completion conclusion (`"success"`, `"failure"`, `"timed_out"`, `"startup_failure"`, ...).
    pub conclusion: String,
}

/// Aggregated red-branch assessment for the longest currently failing workflow.
#[derive(Debug, Clone, PartialEq)]
pub struct Health {
    /// Name of the workflow red for longest.
    pub workflow: String,
    /// Latest failing run ID for log inspection.
    pub run: u64,
    /// Duration in milliseconds since the failing streak began.
    pub red_for: u64,
    /// True when no earlier success run appeared inside the inspected page.
    pub at_least: bool,
    /// Derived urgency pressure in `[0.0, 1.0]`.
    pub pressure: f64,
    /// Count of distinct commit SHAs seen while red.
    pub commits_on_red: usize,
    /// Total count of workflows whose latest decisive run failed.
    pub red_workflows: usize,
}

/// World dependencies passed cleanly into [`warning`] for deterministic tests.
pub struct World<'a> {
    /// Synchronous JSON reader over GitHub REST paths (`repos/<owner>/<repo>...`).
    pub api: &'a dyn Fn(&str) -> Result<Value, String>,
    /// State cache directory holding lock, repo cache JSON, and session notice markers.
    pub directory: PathBuf,
    /// Current UNIX epoch milliseconds.
    pub now_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedState {
    fetched_at: u64,
    branch: String,
    runs: Vec<Run>,
}

fn is_red(conclusion: &str) -> bool {
    matches!(conclusion, "failure" | "timed_out" | "startup_failure")
}

fn parse_iso8601_millis(ts: &str) -> Option<u64> {
    let ts = ts.trim();
    let (date_part, time_tz) = ts.split_once('T').or_else(|| ts.split_once(' '))?;
    let mut d_parts = date_part.split('-');
    let year: i64 = d_parts.next()?.parse().ok()?;
    let month: i64 = d_parts.next()?.parse().ok()?;
    let day: i64 = d_parts.next()?.parse().ok()?;
    if d_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    let (time_part, offset_secs) = if let Some(bare) = time_tz.strip_suffix('Z') {
        (bare, 0i64)
    } else if let Some(idx) = time_tz.rfind(['+', '-']) {
        let (t, off) = time_tz.split_at(idx);
        let sign = if off.starts_with('-') { -1i64 } else { 1i64 };
        let (oh, om) = off[1..].split_once(':')?;
        let oh: i64 = oh.parse().ok()?;
        let om: i64 = om.parse().ok()?;
        (t, sign * (oh * 3_600 + om * 60))
    } else {
        (time_tz, 0i64)
    };

    let (hms, millis) = match time_part.split_once('.') {
        Some((hms, frac)) => {
            let mut ms_chars = String::with_capacity(3);
            for c in frac.chars().take(3) {
                if !c.is_ascii_digit() {
                    break;
                }
                ms_chars.push(c);
            }
            while ms_chars.len() < 3 {
                ms_chars.push('0');
            }
            (hms, ms_chars.parse::<i64>().ok()?)
        }
        None => (time_part, 0i64),
    };
    let mut t_parts = hms.split(':');
    let hour: i64 = t_parts.next()?.parse().ok()?;
    let minute: i64 = t_parts.next()?.parse().ok()?;
    let second: i64 = t_parts.next()?.parse().ok()?;
    if t_parts.next().is_some() {
        return None;
    }

    // Howard Hinnant days-from-civil algorithm
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;

    let total_secs = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_secs;
    u64::try_from(total_secs * 1_000 + millis).ok()
}

struct Streak<'a> {
    newest: &'a Run,
    since_ms: u64,
    at_least: bool,
}

fn red_streaks(runs: &[Run]) -> Vec<Streak<'_>> {
    let mut by_workflow: BTreeMap<u64, Vec<&Run>> = BTreeMap::new();
    for r in runs {
        by_workflow.entry(r.workflow_id).or_default().push(r);
    }
    let mut out = Vec::new();
    for of_wf in by_workflow.into_values() {
        let decisive: Vec<&Run> = of_wf
            .into_iter()
            .filter(|r| r.conclusion == "success" || is_red(&r.conclusion))
            .collect();
        let green_idx = decisive.iter().position(|r| r.conclusion == "success");
        let streak = match green_idx {
            Some(idx) => &decisive[..idx],
            None => &decisive[..],
        };
        let (Some(&newest), Some(&oldest)) = (streak.first(), streak.last()) else {
            continue;
        };
        let Some(since_ms) = parse_iso8601_millis(&oldest.created_at) else {
            continue;
        };
        out.push(Streak {
            newest,
            since_ms,
            at_least: green_idx.is_none(),
        });
    }
    out
}

fn typical_gap(runs: &[Run], fallback_ms: f64) -> f64 {
    let mut landed: BTreeMap<&str, u64> = BTreeMap::new();
    for r in runs.iter().rev() {
        if let Some(ts) = parse_iso8601_millis(&r.created_at) {
            landed.insert(r.head_sha.as_str(), ts);
        }
    }
    let mut times: Vec<u64> = landed.into_values().collect();
    times.sort_unstable();
    let mut gaps: Vec<u64> = times
        .windows(2)
        .filter_map(|w| w[1].checked_sub(w[0]).filter(|&g| g > 0))
        .collect();
    gaps.sort_unstable();
    if gaps.is_empty() {
        return fallback_ms;
    }
    let lo = gaps[(gaps.len() - 1) / 2] as f64;
    let hi = gaps[gaps.len() / 2] as f64;
    (lo + hi) / 2.0
}

/// Evaluates failing workflow runs against `now_ms` and returns the worst red [`Health`], if any.
#[must_use]
pub fn assess(runs: &[Run], now_ms: u64) -> Option<Health> {
    let mut streaks = red_streaks(runs);
    streaks.sort_by_key(|s| s.since_ms);
    let red_workflows = streaks.len();
    let worst = streaks.first()?;
    let red_for = now_ms.saturating_sub(worst.since_ms);
    let landed: BTreeSet<&str> = runs
        .iter()
        .filter(|r| parse_iso8601_millis(&r.created_at).is_some_and(|ts| ts >= worst.since_ms))
        .map(|r| r.head_sha.as_str())
        .collect();
    let red_for_f = red_for as f64;
    let pressure = age_pressure(red_for_f, typical_gap(runs, red_for_f));
    Some(Health {
        workflow: worst.newest.name.clone(),
        run: worst.newest.id,
        red_for,
        at_least: worst.at_least,
        pressure,
        commits_on_red: landed.len(),
        red_workflows,
    })
}

/// Formats actionable branch-health warning message scaled by `health.pressure`.
#[must_use]
pub fn notice(repository: &str, branch: &str, health: &Health) -> String {
    let urgent = if health.commits_on_red > 1 {
        "URGENT: other work is landing on a red base, so fix it before continuing."
    } else {
        "URGENT: it has been red longer than this repository usually goes between commits, so fix it before continuing."
    };
    let tier = if health.pressure < URGENT_PRESSURE {
        "Fix it before building on it."
    } else {
        urgent
    };
    let stacked = if health.commits_on_red > 1 {
        format!(", {} commits landed since", health.commits_on_red)
    } else {
        String::new()
    };
    let more = if health.red_workflows > 1 {
        format!(" ({} workflows red, longest shown)", health.red_workflows)
    } else {
        String::new()
    };
    let percent = format!("{}%", (health.pressure * 100.0).round() as i64);
    let at_least_str = if health.at_least { "at least " } else { "" };
    format!(
        "Default branch {repository}@{branch} is red: {} has failed for {at_least_str}{}{stacked}, pressure {percent}{more}. {tier} Check for an existing fix first (`gh pr list --repo {repository} --state open`), read the failure with `gh run view {} --repo {repository} --log-failed`, and fix it through the normal pull request cycle in a worktree. If the repository is not yours to change, tell the user instead.",
        health.workflow,
        elapsed(health.red_for),
        health.run
    )
}

/// Executes `gh api <path>` synchronously with a 4-second timeout and parses JSON stdout.
pub fn call_gh_api(path: &str) -> Result<Value, String> {
    let env = current_env();
    let program = find_program("gh", &env).ok_or_else(|| "gh is not on the PATH".to_owned())?;
    let finished = run_program(&program, &["api", path], &env, Some(LOOKUP_TIMEOUT_MS))
        .map_err(|e| e.to_string())?;
    if finished.code != 0 {
        return Err(finished.stderr.trim().to_owned());
    }
    serde_json::from_str(&finished.stdout).map_err(|e| e.to_string())
}

fn query_repo(
    repository: &str,
    api: &dyn Fn(&str) -> Result<Value, String>,
    now_ms: u64,
) -> Result<ListedState, String> {
    let repo_doc = api(&format!("repos/{repository}"))?;
    let branch = repo_doc
        .get("default_branch")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing default_branch".to_owned())?
        .to_owned();
    let mut encoded_branch = String::with_capacity(branch.len());
    for b in branch.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            encoded_branch.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded_branch, "%{b:02X}");
        }
    }
    let listing = api(&format!(
        "repos/{repository}/actions/runs?branch={encoded_branch}&event=push&status=completed&per_page={RUNS_PER_PAGE}"
    ))?;
    let raw_runs = listing
        .get("workflow_runs")
        .ok_or_else(|| "missing workflow_runs".to_owned())?;
    let runs: Vec<Run> = serde_json::from_value(raw_runs.clone()).map_err(|e| e.to_string())?;
    Ok(ListedState {
        fetched_at: now_ms,
        branch,
        runs,
    })
}

fn read_state(
    repository: &str,
    api: &dyn Fn(&str) -> Result<Value, String>,
    file: &Path,
    now_ms: u64,
) -> Result<ListedState, HookloomError> {
    if let Some(rec) = read_record(file) {
        let val = Value::Object(rec);
        let fetched_at = val.get("fetchedAt").and_then(Value::as_u64).unwrap_or(0);
        if now_ms.saturating_sub(fetched_at) < QUERY_INTERVAL_MILLISECONDS {
            if let Some(err) = val.get("error").and_then(Value::as_str) {
                return Err(HookloomError::Registry(format!(
                    "could not read CI state for {repository}: {err}"
                )));
            }
            if let Ok(listed) = serde_json::from_value::<ListedState>(val) {
                return Ok(listed);
            }
        }
    }

    match query_repo(repository, api, now_ms) {
        Ok(listed) => {
            if let Ok(Value::Object(obj)) = serde_json::to_value(&listed) {
                write_record(file, &obj);
            }
            Ok(listed)
        }
        Err(err_msg) => {
            let mut err_obj = Map::new();
            err_obj.insert("fetchedAt".to_owned(), json!(now_ms));
            err_obj.insert("error".to_owned(), json!(err_msg));
            write_record(file, &err_obj);
            Err(HookloomError::Registry(format!(
                "could not read CI state for {repository}: {err_msg}"
            )))
        }
    }
}

/// Evaluates whether a branch-health context notice is due for `input` under `world`.
pub fn warning(input: &Payload, world: &World<'_>) -> Result<Answer, HookloomError> {
    let Some(session) = string_field(input, "session_id") else {
        return Ok(None);
    };
    let Some(cwd_str) = string_field(input, "cwd") else {
        return Ok(None);
    };
    let Some(repository) = origin_repository(Path::new(cwd_str)) else {
        return Ok(None);
    };
    let repo_key = digest(&json!(repository));
    let state = read_state(
        &repository,
        world.api,
        &world.directory.join(format!("{repo_key}.json")),
        world.now_ms,
    )?;
    let Some(health) = assess(&state.runs, world.now_ms) else {
        return Ok(None);
    };
    let told_key = digest(&json!([session, repository]));
    let told_path = world.directory.join(format!("{told_key}.json"));
    let prev = read_record(&told_path).and_then(|map| {
        let at_ms = map.get("at")?.as_u64()?;
        let fingerprint = map.get("fingerprint")?.as_str()?.to_owned();
        Some(Told { at_ms, fingerprint })
    });
    let fingerprint = format!("{}|{}", health.workflow, health.run);
    let current = Notice {
        fingerprint: &fingerprint,
        pressure: health.pressure,
        now_ms: world.now_ms,
    };
    let limits = Limits {
        shortest_ms: QUERY_INTERVAL_MILLISECONDS,
        longest_ms: ROUTINE_INTERVAL_MILLISECONDS,
        same_findings_floor_ms: SAME_FINDINGS_FLOOR_MILLISECONDS,
    };
    if !due(prev.as_ref(), &current, limits) {
        return Ok(None);
    }
    let mut rec = Map::new();
    rec.insert("at".to_owned(), json!(world.now_ms));
    rec.insert("fingerprint".to_owned(), json!(fingerprint));
    write_record(&told_path, &rec);
    Ok(context(
        "UserPromptSubmit",
        &notice(&repository, &state.branch, &health),
    ))
}

/// Evaluates `default-branch-health` under exclusive cache lock, skipping quietly if contended.
pub fn run(input: &Payload, env: &EnvMap) -> Result<Answer, HookloomError> {
    let directory = cache_directory(env)
        .join("examples")
        .join("default-branch-health");
    match with_lock(&directory.join("lock"), || {
        warning(
            input,
            &World {
                api: &call_gh_api,
                directory: directory.clone(),
                now_ms: now_millis(),
            },
        )
    }) {
        Ok(res) => res,
        Err(HookloomError::Locked(_)) => Ok(None),
        Err(err) => Err(err),
    }
}
