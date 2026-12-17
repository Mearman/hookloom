//! Handler execution outcome representation.

/// Exit status and streams returned by executing one hook handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookResult {
    /// Exit status (`0` on HTTP success, `1` on HTTP failure, `2` for blocking hook exit).
    pub code: i32,
    /// Captured standard output.
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
    /// True when execution could not start, timed out, or failed its HTTP check.
    pub failed: bool,
    /// True specifically when execution exceeded its configured timeout.
    pub timed_out: bool,
}

impl Default for HookResult {
    fn default() -> Self {
        Self::silent()
    }
}

impl HookResult {
    /// Silent zero-exit success result.
    #[must_use]
    pub const fn silent() -> Self {
        Self {
            code: 0,
            stdout: String::new(),
            stderr: String::new(),
            failed: false,
            timed_out: false,
        }
    }
}

/// Exit status with which a command handler blocks an action.
pub const BLOCKING_CODE: i32 = 2;
