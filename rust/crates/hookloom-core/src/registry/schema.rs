//! Hookloom registry schema types and strict validator.

use crate::error::HookloomError;
use crate::events::{Harness, all_known_events};
use fluent_uri::Uri;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

static ENV_NAME_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").ok());

/// Failure handling policy for a failing hook handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnFailure {
    /// Block the triggering tool call / turn when supported.
    Block,
    /// Ignore failure and continue silently.
    Continue,
}

/// Explicit shell selector for Claude command handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShellKind {
    /// POSIX / Git Bash shell.
    Bash,
    /// Windows PowerShell shell.
    Powershell,
}

/// Payload regex guard that skips spawning a handler unless matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhenFilter {
    /// Payload or tool-argument field name.
    pub field: String,
    /// Regular expression pattern validated at parse time.
    pub pattern: String,
}

/// Result caching configuration for non-deciding handlers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheConfig {
    /// Cache window in seconds (strictly positive).
    pub ttl: f64,
    /// Payload field names forming the cache key (defaults to `["cwd"]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Vec<String>>,
    /// Input file globs hashed into the cache key (supports `{chain}/` and `~/`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<String>>,
    /// Re-emit cached stdout/stderr instead of answering silently on hit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replay: Option<bool>,
}

/// Repeat suppression configuration for advisory output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepeatConfig {
    /// Suppression window in seconds (strictly positive).
    pub window_seconds: f64,
    /// Normalize digits to `#` before comparing text when `true`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_digits: Option<bool>,
}

/// Fields common to both command and HTTP handlers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CommonHandlerFields {
    /// Explicit timeout override in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<f64>,
    /// Optional status message passed through in config.
    #[serde(
        rename = "statusMessage",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub status_message: Option<String>,
    /// Permission-rule filter evaluated on supported tool events.
    #[serde(rename = "if", default, skip_serializing_if = "Option::is_none")]
    pub if_rule: Option<String>,
    /// Failure handling policy override.
    #[serde(rename = "onFailure", default, skip_serializing_if = "Option::is_none")]
    pub on_failure: Option<OnFailure>,
    /// Handler-specific environment variables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    /// Regex filter against a named payload or tool-input field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<WhenFilter>,
    /// TTL + input-glob response caching settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheConfig>,
    /// Advisory output repeat suppression settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<RepeatConfig>,
}

/// External process hook handler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandHandler {
    /// Executable path or shell command line.
    pub command: String,
    /// Direct argv invocation bypassing shell interpretation when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// Windows-specific command override.
    #[serde(
        rename = "commandWindows",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub command_windows: Option<String>,
    /// Explicit shell selection for Claude Code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<ShellKind>,
    /// Detached background execution flag.
    #[serde(rename = "async", default, skip_serializing_if = "Option::is_none")]
    pub async_mode: Option<bool>,
    /// Async rewake execution flag.
    #[serde(
        rename = "asyncRewake",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub async_rewake: Option<bool>,
    /// Additional context character cap.
    #[serde(
        rename = "additionalContextLimit",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub additional_context_limit: Option<u64>,
    /// Shared handler configuration.
    #[serde(flatten)]
    pub common: CommonHandlerFields,
}

/// HTTP webhook handler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HttpHandler {
    /// HTTP or HTTPS webhook endpoint URL.
    pub url: String,
    /// Additional request headers (may reference `${VAR}` listed in `allowed_env_vars`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    /// Environment variable names permitted to expand inside `headers`.
    #[serde(
        rename = "allowedEnvVars",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub allowed_env_vars: Option<Vec<String>>,
    /// Shared handler configuration.
    #[serde(flatten)]
    pub common: CommonHandlerFields,
}

/// Concrete hook handler entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Handler {
    /// External command or program handler.
    Command(CommandHandler),
    /// HTTP POST webhook handler.
    Http(HttpHandler),
}

impl Handler {
    /// Borrows common handler metadata shared by command and HTTP handlers.
    #[must_use]
    pub const fn common(&self) -> &CommonHandlerFields {
        match self {
            Self::Command(cmd) => &cmd.common,
            Self::Http(http) => &http.common,
        }
    }
}

/// Matcher group selecting one or more handlers (or shorthand command) for specific harnesses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Group {
    /// Explicit multi-handler matcher group.
    Handlers {
        /// Selected target harnesses (at least one, no duplicates).
        harnesses: Vec<Harness>,
        /// Optional tool/source/trigger matcher.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matcher: Option<String>,
        /// Group-level environment variables.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<BTreeMap<String, String>>,
        /// Non-empty handler list executed concurrently.
        hooks: Vec<Handler>,
    },
    /// Single-command shorthand matcher group.
    Shorthand {
        /// Selected target harnesses (at least one, no duplicates).
        harnesses: Vec<Harness>,
        /// Optional tool/source/trigger matcher.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        matcher: Option<String>,
        /// Group-level environment variables.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        env: Option<BTreeMap<String, String>>,
        /// Command line to invoke.
        command: String,
        /// Optional timeout in seconds.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout: Option<f64>,
    },
}

impl Group {
    /// Harnesses targeted by this matcher group.
    #[must_use]
    pub fn harnesses(&self) -> &[Harness] {
        match self {
            Self::Handlers { harnesses, .. } | Self::Shorthand { harnesses, .. } => harnesses,
        }
    }

    /// Optional matcher expression.
    #[must_use]
    pub fn matcher(&self) -> Option<&str> {
        match self {
            Self::Handlers { matcher, .. } | Self::Shorthand { matcher, .. } => matcher.as_deref(),
        }
    }

    /// Group-level environment variable overrides.
    #[must_use]
    pub fn env(&self) -> Option<&BTreeMap<String, String>> {
        match self {
            Self::Handlers { env, .. } | Self::Shorthand { env, .. } => env.as_ref(),
        }
    }
}

/// Normalized validated `hookloom` registry document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Registry {
    /// Matcher groups keyed by lifecycle event name.
    pub events: BTreeMap<String, Vec<Group>>,
    /// Top-level shared environment variables inherited by every handler.
    pub env: BTreeMap<String, String>,
}

/// Expands a [`Group`] into concrete [`Handler`]s, expanding single-command shorthand.
#[must_use]
pub fn handlers_of(entry: &Group) -> Vec<Handler> {
    match entry {
        Group::Handlers { hooks, .. } => hooks.clone(),
        Group::Shorthand {
            command, timeout, ..
        } => vec![Handler::Command(CommandHandler {
            command: command.clone(),
            args: None,
            command_windows: None,
            shell: None,
            async_mode: None,
            async_rewake: None,
            additional_context_limit: None,
            common: CommonHandlerFields {
                timeout: *timeout,
                ..CommonHandlerFields::default()
            },
        })],
    }
}

fn as_object<'a>(val: &'a Value, ctx: &str) -> Result<&'a Map<String, Value>, HookloomError> {
    val.as_object()
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: expected JSON object")))
}

fn reject_unknown_keys(
    obj: &Map<String, Value>,
    allowed: &[&str],
    ctx: &str,
) -> Result<(), HookloomError> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(HookloomError::Registry(format!(
                "{ctx}: unrecognized key `{key}`"
            )));
        }
    }
    Ok(())
}

fn parse_string<'a>(val: &'a Value, ctx: &str) -> Result<&'a str, HookloomError> {
    val.as_str()
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: expected string")))
}

fn parse_nonempty_string(val: &Value, ctx: &str) -> Result<String, HookloomError> {
    let s = parse_string(val, ctx)?;
    if s.is_empty() {
        return Err(HookloomError::Registry(format!(
            "{ctx}: expected non-empty string"
        )));
    }
    Ok(s.to_owned())
}

fn parse_positive_f64(val: &Value, ctx: &str) -> Result<f64, HookloomError> {
    let n = val
        .as_f64()
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: expected positive number")))?;
    if !n.is_finite() || n <= 0.0 {
        return Err(HookloomError::Registry(format!(
            "{ctx}: expected number greater than 0"
        )));
    }
    Ok(n)
}

fn parse_bool(val: &Value, ctx: &str) -> Result<bool, HookloomError> {
    val.as_bool()
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: expected boolean")))
}

fn parse_string_array(val: &Value, ctx: &str) -> Result<Vec<String>, HookloomError> {
    let arr = val
        .as_array()
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: expected array")))?;
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        out.push(parse_string(item, &format!("{ctx}[{i}]"))?.to_owned());
    }
    Ok(out)
}

fn parse_environment(val: &Value, ctx: &str) -> Result<BTreeMap<String, String>, HookloomError> {
    let obj = as_object(val, ctx)?;
    let mut out = BTreeMap::new();
    for (k, v) in obj {
        let valid_name = ENV_NAME_RE.as_ref().is_some_and(|re| re.is_match(k));
        if !valid_name {
            return Err(HookloomError::Registry(format!(
                "{ctx}: invalid environment variable name `{k}`"
            )));
        }
        let s = parse_string(v, &format!("{ctx}.{k}"))?;
        if s.contains('\0') {
            return Err(HookloomError::Registry(format!(
                "{ctx}.{k}: environment value cannot contain NUL bytes"
            )));
        }
        out.insert(k.clone(), s.to_owned());
    }
    Ok(out)
}

fn parse_when(val: &Value, ctx: &str) -> Result<WhenFilter, HookloomError> {
    let obj = as_object(val, ctx)?;
    reject_unknown_keys(obj, &["field", "pattern"], ctx)?;
    let field = obj
        .get("field")
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `field`")))?;
    let pattern = obj
        .get("pattern")
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `pattern`")))?;
    let field = parse_string(field, &format!("{ctx}.field"))?.to_owned();
    let pattern = parse_string(pattern, &format!("{ctx}.pattern"))?.to_owned();
    if let Err(err) = Regex::new(&pattern) {
        return Err(HookloomError::Registry(format!(
            "{ctx}.pattern: is not a valid regular expression: {err}"
        )));
    }
    Ok(WhenFilter { field, pattern })
}

fn parse_cache(val: &Value, ctx: &str) -> Result<CacheConfig, HookloomError> {
    let obj = as_object(val, ctx)?;
    reject_unknown_keys(obj, &["ttl", "key", "inputs", "replay"], ctx)?;
    let ttl_val = obj
        .get("ttl")
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `ttl`")))?;
    let ttl = parse_positive_f64(ttl_val, &format!("{ctx}.ttl"))?;
    let key = obj
        .get("key")
        .map(|v| parse_string_array(v, &format!("{ctx}.key")))
        .transpose()?;
    let inputs = obj
        .get("inputs")
        .map(|v| parse_string_array(v, &format!("{ctx}.inputs")))
        .transpose()?;
    let replay = obj
        .get("replay")
        .map(|v| parse_bool(v, &format!("{ctx}.replay")))
        .transpose()?;
    Ok(CacheConfig {
        ttl,
        key,
        inputs,
        replay,
    })
}

fn parse_repeat(val: &Value, ctx: &str) -> Result<RepeatConfig, HookloomError> {
    let obj = as_object(val, ctx)?;
    reject_unknown_keys(obj, &["window_seconds", "ignore_digits"], ctx)?;
    let ws_val = obj
        .get("window_seconds")
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `window_seconds`")))?;
    let window_seconds = parse_positive_f64(ws_val, &format!("{ctx}.window_seconds"))?;
    let ignore_digits = obj
        .get("ignore_digits")
        .map(|v| parse_bool(v, &format!("{ctx}.ignore_digits")))
        .transpose()?;
    Ok(RepeatConfig {
        window_seconds,
        ignore_digits,
    })
}

fn parse_common_fields(
    obj: &Map<String, Value>,
    ctx: &str,
) -> Result<CommonHandlerFields, HookloomError> {
    let timeout = obj
        .get("timeout")
        .map(|v| parse_positive_f64(v, &format!("{ctx}.timeout")))
        .transpose()?;
    let status_message = obj
        .get("statusMessage")
        .map(|v| parse_string(v, &format!("{ctx}.statusMessage")).map(str::to_owned))
        .transpose()?;
    let if_rule = obj
        .get("if")
        .map(|v| parse_string(v, &format!("{ctx}.if")).map(str::to_owned))
        .transpose()?;
    let on_failure = obj
        .get("onFailure")
        .map(|v| match parse_string(v, &format!("{ctx}.onFailure"))? {
            "block" => Ok(OnFailure::Block),
            "continue" => Ok(OnFailure::Continue),
            other => Err(HookloomError::Registry(format!(
                "{ctx}.onFailure: invalid failure policy `{other}`"
            ))),
        })
        .transpose()?;
    let env = obj
        .get("env")
        .map(|v| parse_environment(v, &format!("{ctx}.env")))
        .transpose()?;
    let when = obj
        .get("when")
        .map(|v| parse_when(v, &format!("{ctx}.when")))
        .transpose()?;
    let cache = obj
        .get("cache")
        .map(|v| parse_cache(v, &format!("{ctx}.cache")))
        .transpose()?;
    let repeat = obj
        .get("repeat")
        .map(|v| parse_repeat(v, &format!("{ctx}.repeat")))
        .transpose()?;
    Ok(CommonHandlerFields {
        timeout,
        status_message,
        if_rule,
        on_failure,
        env,
        when,
        cache,
        repeat,
    })
}

fn parse_handler(val: &Value, ctx: &str) -> Result<Handler, HookloomError> {
    let obj = as_object(val, ctx)?;
    let kind = obj
        .get("type")
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `type`")))?;
    let kind = parse_string(kind, &format!("{ctx}.type"))?;
    match kind {
        "command" => {
            reject_unknown_keys(
                obj,
                &[
                    "type",
                    "command",
                    "args",
                    "commandWindows",
                    "shell",
                    "async",
                    "asyncRewake",
                    "additionalContextLimit",
                    "timeout",
                    "statusMessage",
                    "if",
                    "onFailure",
                    "env",
                    "when",
                    "cache",
                    "repeat",
                ],
                ctx,
            )?;
            let cmd_val = obj
                .get("command")
                .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `command`")))?;
            let command = parse_nonempty_string(cmd_val, &format!("{ctx}.command"))?;
            let args = obj
                .get("args")
                .map(|v| parse_string_array(v, &format!("{ctx}.args")))
                .transpose()?;
            let command_windows = obj
                .get("commandWindows")
                .map(|v| parse_nonempty_string(v, &format!("{ctx}.commandWindows")))
                .transpose()?;
            let shell = obj
                .get("shell")
                .map(|v| match parse_string(v, &format!("{ctx}.shell"))? {
                    "bash" => Ok(ShellKind::Bash),
                    "powershell" => Ok(ShellKind::Powershell),
                    other => Err(HookloomError::Registry(format!(
                        "{ctx}.shell: invalid shell `{other}`"
                    ))),
                })
                .transpose()?;
            let async_mode = obj
                .get("async")
                .map(|v| parse_bool(v, &format!("{ctx}.async")))
                .transpose()?;
            let async_rewake = obj
                .get("asyncRewake")
                .map(|v| parse_bool(v, &format!("{ctx}.asyncRewake")))
                .transpose()?;
            let additional_context_limit = obj
                .get("additionalContextLimit")
                .map(|v| {
                    v.as_u64().ok_or_else(|| {
                        HookloomError::Registry(format!(
                            "{ctx}.additionalContextLimit: expected non-negative integer"
                        ))
                    })
                })
                .transpose()?;
            let common = parse_common_fields(obj, ctx)?;
            Ok(Handler::Command(CommandHandler {
                command,
                args,
                command_windows,
                shell,
                async_mode,
                async_rewake,
                additional_context_limit,
                common,
            }))
        }
        "http" => {
            reject_unknown_keys(
                obj,
                &[
                    "type",
                    "url",
                    "headers",
                    "allowedEnvVars",
                    "timeout",
                    "statusMessage",
                    "if",
                    "onFailure",
                    "env",
                    "when",
                    "cache",
                    "repeat",
                ],
                ctx,
            )?;
            let url_val = obj
                .get("url")
                .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `url`")))?;
            let url = parse_string(url_val, &format!("{ctx}.url"))?;
            let parsed_uri = Uri::parse(url).map_err(|err| {
                HookloomError::Registry(format!("{ctx}.url: invalid URL `{url}`: {err}"))
            })?;
            let scheme = parsed_uri.scheme().as_str();
            if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
                || parsed_uri.authority().is_none_or(|a| a.host().is_empty())
            {
                return Err(HookloomError::Registry(format!(
                    "{ctx}.url: expected http or https URL with host"
                )));
            }
            let headers = obj
                .get("headers")
                .map(|v| {
                    let hobj = as_object(v, &format!("{ctx}.headers"))?;
                    let mut map = BTreeMap::new();
                    for (hk, hv) in hobj {
                        let hs = parse_string(hv, &format!("{ctx}.headers.{hk}"))?;
                        map.insert(hk.clone(), hs.to_owned());
                    }
                    Ok::<_, HookloomError>(map)
                })
                .transpose()?;
            let allowed_env_vars = obj
                .get("allowedEnvVars")
                .map(|v| {
                    let names = parse_string_array(v, &format!("{ctx}.allowedEnvVars"))?;
                    let unique: BTreeSet<&str> = names.iter().map(String::as_str).collect();
                    if unique.len() != names.len() {
                        return Err(HookloomError::Registry(format!(
                            "{ctx}.allowedEnvVars: repeats a name"
                        )));
                    }
                    Ok::<_, HookloomError>(names)
                })
                .transpose()?;
            let common = parse_common_fields(obj, ctx)?;
            Ok(Handler::Http(HttpHandler {
                url: url.to_owned(),
                headers,
                allowed_env_vars,
                common,
            }))
        }
        other => Err(HookloomError::Registry(format!(
            "{ctx}.type: expected `command` or `http`, got `{other}`"
        ))),
    }
}

fn parse_harnesses(val: &Value, ctx: &str) -> Result<Vec<Harness>, HookloomError> {
    let arr = val
        .as_array()
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: expected array")))?;
    if arr.is_empty() {
        return Err(HookloomError::Registry(format!(
            "{ctx}: expected at least one harness"
        )));
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let name = parse_string(item, &format!("{ctx}[{i}]"))?;
        let harness = Harness::parse(name).ok_or_else(|| {
            HookloomError::Registry(format!("{ctx}[{i}]: unknown harness `{name}`"))
        })?;
        if !seen.insert(harness) {
            return Err(HookloomError::Registry(format!(
                "{ctx}: repeats a harness `{name}`"
            )));
        }
        out.push(harness);
    }
    Ok(out)
}

fn parse_group(val: &Value, ctx: &str) -> Result<Group, HookloomError> {
    let obj = as_object(val, ctx)?;
    let harnesses_val = obj
        .get("harnesses")
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `harnesses`")))?;
    let harnesses = parse_harnesses(harnesses_val, &format!("{ctx}.harnesses"))?;
    let matcher = obj
        .get("matcher")
        .map(|v| parse_string(v, &format!("{ctx}.matcher")).map(str::to_owned))
        .transpose()?;
    let env = obj
        .get("env")
        .map(|v| parse_environment(v, &format!("{ctx}.env")))
        .transpose()?;

    if let Some(hooks_val) = obj.get("hooks") {
        reject_unknown_keys(obj, &["harnesses", "matcher", "env", "hooks"], ctx)?;
        let hooks_arr = hooks_val
            .as_array()
            .ok_or_else(|| HookloomError::Registry(format!("{ctx}.hooks: expected array")))?;
        if hooks_arr.is_empty() {
            return Err(HookloomError::Registry(format!(
                "{ctx}.hooks: expected at least one handler"
            )));
        }
        let mut hooks = Vec::with_capacity(hooks_arr.len());
        for (i, h) in hooks_arr.iter().enumerate() {
            hooks.push(parse_handler(h, &format!("{ctx}.hooks[{i}]"))?);
        }
        return Ok(Group::Handlers {
            harnesses,
            matcher,
            env,
            hooks,
        });
    }

    reject_unknown_keys(
        obj,
        &["harnesses", "matcher", "env", "command", "timeout"],
        ctx,
    )?;
    let cmd_val = obj
        .get("command")
        .ok_or_else(|| HookloomError::Registry(format!("{ctx}: missing `hooks` or `command`")))?;
    let command = parse_nonempty_string(cmd_val, &format!("{ctx}.command"))?;
    let timeout = obj
        .get("timeout")
        .map(|v| parse_positive_f64(v, &format!("{ctx}.timeout")))
        .transpose()?;
    Ok(Group::Shorthand {
        harnesses,
        matcher,
        env,
        command,
        timeout,
    })
}

fn parse_events_map(
    obj: &Map<String, Value>,
    ctx: &str,
) -> Result<BTreeMap<String, Vec<Group>>, HookloomError> {
    let known = all_known_events();
    let mut events = BTreeMap::new();
    for (event, groups_val) in obj {
        if !known.contains(event.as_str()) {
            return Err(HookloomError::Registry(format!(
                "{ctx}: unknown event `{event}`"
            )));
        }
        let arr = groups_val.as_array().ok_or_else(|| {
            HookloomError::Registry(format!("{ctx}.{event}: expected array of groups"))
        })?;
        let mut groups = Vec::with_capacity(arr.len());
        for (i, g) in arr.iter().enumerate() {
            groups.push(parse_group(g, &format!("{ctx}.{event}[{i}]"))?);
        }
        events.insert(event.clone(), groups);
    }
    Ok(events)
}

/// Validates and parses a JSON registry document into normalized [`Registry`].
pub fn parse_registry(value: &Value) -> Result<Registry, HookloomError> {
    let root = as_object(value, "registry")?;
    if let Some(schema_val) = root.get("$schema") {
        parse_string(schema_val, "registry.$schema")?;
    }

    if let Some(hooks_val) = root.get("hooks") {
        reject_unknown_keys(root, &["$schema", "config", "hooks"], "registry")?;
        let env = if let Some(cfg_val) = root.get("config") {
            let cfg_obj = as_object(cfg_val, "registry.config")?;
            reject_unknown_keys(cfg_obj, &["env"], "registry.config")?;
            cfg_obj
                .get("env")
                .map(|v| parse_environment(v, "registry.config.env"))
                .transpose()?
                .unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        let hooks_obj = as_object(hooks_val, "registry.hooks")?;
        let events = parse_events_map(hooks_obj, "registry.hooks")?;
        return Ok(Registry { events, env });
    }

    let env = root
        .get("env")
        .map(|v| parse_environment(v, "registry.env"))
        .transpose()?
        .unwrap_or_default();
    let mut events_obj = Map::new();
    for (k, v) in root {
        if k == "$schema" || k == "env" {
            continue;
        }
        events_obj.insert(k.clone(), v.clone());
    }
    let events = parse_events_map(&events_obj, "registry")?;
    Ok(Registry { events, env })
}
