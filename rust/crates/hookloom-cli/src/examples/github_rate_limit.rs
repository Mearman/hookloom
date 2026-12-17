//! Built-in `github-rate-limit` example hook redirecting GraphQL-rate-limited `gh` calls to REST.

use crate::examples::hook::{Answer, command_words, context, shell_command, tool_output};
use hookloom_core::dispatch::payload::Payload;
use regex::Regex;
use std::sync::LazyLock;

const CHECK: &str = "`gh api rate_limit -q '.resources|{core,graphql,search}'`";

static RATE_LIMIT_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)API rate limit (?:already )?exceeded|secondary rate limit|rate limit exceeded")
        .ok()
});

static GRAPHQL_REFUSAL_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)GraphQL:[^\n]*?rate limit").ok());

/// Identified rate-limited `gh` command metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimited {
    /// Primary `gh` subcommand (or `"api"`).
    pub subcommand: String,
    /// `true` when failure hit a REST route rather than GraphQL.
    pub rest: bool,
}

fn is_gh_program(word: &str) -> bool {
    word.split('/').next_back() == Some("gh")
}

/// Inspects `command` and `output` for a `gh` rate-limit refusal.
#[must_use]
pub fn rate_limited(command: &str, output: &str) -> Option<RateLimited> {
    if !RATE_LIMIT_RE.as_ref().is_some_and(|re| re.is_match(output)) {
        return None;
    }
    let words_list = command_words(command);
    let calls: Vec<&Vec<String>> = words_list
        .iter()
        .filter(|words| words.first().is_some_and(|w| is_gh_program(w)))
        .collect();
    let call = calls.first()?;
    let graphql = calls.iter().any(|words| {
        words.get(1).map(String::as_str) == Some("api")
            && words.get(2).map(String::as_str) == Some("graphql")
    });
    let subcommand = call.get(1)?.clone();
    let rest = !GRAPHQL_REFUSAL_RE
        .as_ref()
        .is_some_and(|re| re.is_match(output))
        && subcommand == "api"
        && !graphql;
    Some(RateLimited { subcommand, rest })
}

/// Builds actionable rate-limit guidance for `subcommand`.
#[must_use]
pub fn advice(subcommand: &str, rest: bool) -> String {
    if rest {
        return format!(
            "`gh api` hit a rate limit on a REST route. Read the budgets and reset times with {CHECK}; when `core` is spent, wait for its `reset` rather than retrying in a loop, and do independent work meanwhile."
        );
    }
    let which = if subcommand == "api" {
        "the GraphQL query that `gh api graphql` sends".to_owned()
    } else {
        format!("`gh {subcommand}`")
    };
    format!(
        "{which} was refused for a rate limit. The REST core budget is separate from GraphQL, so retry the same operation through a REST endpoint with `gh api` now instead of waiting or repeating the failing command: first read the budgets with {CHECK}. Typical routes: issue or pull request read `gh api repos/OWNER/REPO/issues/N` or `.../pulls/N`; create `gh api repos/OWNER/REPO/issues -f title=... -F body=@file`; comments `gh api repos/OWNER/REPO/issues/N/comments`; checks `gh api repos/OWNER/REPO/commits/SHA/check-runs`; list `gh api 'repos/OWNER/REPO/pulls?state=open' -q '.[].number'`. Operations only GraphQL offers (sub-issues, issue fields, review-thread resolution, Projects) have no REST route: for those wait for the GraphQL `reset` and do other work meanwhile."
    )
}

/// Evaluates `github-rate-limit` against `input`.
#[must_use]
pub fn run(input: &Payload) -> Answer {
    let command = shell_command(input)?;
    let normalized = tool_output(input).replace("\\n", "\n");
    let found = rate_limited(command, &normalized)?;
    context("PostToolUse", &advice(&found.subcommand, found.rest))
}
