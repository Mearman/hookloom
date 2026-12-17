//! Adaptive notification throttling driven by derived urgency pressure in `[0.0, 1.0]`.

const MS_PER_MINUTE: u64 = 60_000;
const MINUTES_PER_HOUR: u64 = 60;
const HOURS_PER_DAY: u64 = 24;
const HOURS_SHOWN_AS_HOURS: u64 = 48;

/// Stored notification timestamp paired with its content fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// UNIX epoch milliseconds when the prior notice was emitted.
    pub at_ms: u64,
    /// Stable fingerprint identifying the prior findings.
    pub fingerprint: String,
}

/// Notice metadata evaluated by [`due`].
#[derive(Debug, Clone, PartialEq)]
pub struct Notice<'a> {
    /// Fingerprint of the current findings.
    pub fingerprint: &'a str,
    /// Urgency pressure in `[0.0, 1.0]`.
    pub pressure: f64,
    /// Current UNIX epoch milliseconds.
    pub now_ms: u64,
}

/// Interval caps passed to [`due`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Wait window in milliseconds at pressure `1.0`.
    pub shortest_ms: u64,
    /// Wait window in milliseconds at pressure `0.0`.
    pub longest_ms: u64,
    /// Minimum wait in milliseconds before repeating the exact same findings.
    pub same_findings_floor_ms: u64,
}

/// Wait interval shrinking linearly from `longest` at pressure `0.0` to `shortest` at `1.0`.
#[must_use]
pub fn notice_interval(pressure: f64, shortest: f64, longest: f64) -> f64 {
    shortest + (longest - shortest) * (1.0 - pressure)
}

/// Age-derived urgency rising toward `1.0` against typical gap (`0.5` at one typical gap).
#[must_use]
pub fn age_pressure(age: f64, typical_gap: f64) -> f64 {
    if age + typical_gap > 0.0 {
        age / (age + typical_gap)
    } else {
        0.0
    }
}

/// Compact human duration (`Xm`, `XhXXm`, or `XdXXh`).
#[must_use]
pub fn elapsed(milliseconds: u64) -> String {
    let minutes = milliseconds / MS_PER_MINUTE;
    if minutes < MINUTES_PER_HOUR {
        return format!("{minutes}m");
    }
    let hours = minutes / MINUTES_PER_HOUR;
    if hours < HOURS_SHOWN_AS_HOURS {
        let mins = minutes % MINUTES_PER_HOUR;
        return format!("{hours}h{mins:02}m");
    }
    let days = hours / HOURS_PER_DAY;
    let rem_hours = hours % HOURS_PER_DAY;
    format!("{days}d{rem_hours:02}h")
}

/// Whether `notice` should be emitted given `told` and `limits`.
#[must_use]
pub fn due(told: Option<&Told>, notice: &Notice<'_>, limits: Limits) -> bool {
    let Some(prev) = told else {
        return true;
    };
    let since = notice.now_ms.saturating_sub(prev.at_ms);
    if prev.fingerprint == notice.fingerprint && since < limits.same_findings_floor_ms {
        return false;
    }
    (since as f64)
        >= notice_interval(
            notice.pressure,
            limits.shortest_ms as f64,
            limits.longest_ms as f64,
        )
}
