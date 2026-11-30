import { describe, expect, it } from "vitest";
import { blocked, hook as blockedFetch } from "./blocked-fetch.ts";
import { advice, hook as rateLimit, rateLimited } from "./github-rate-limit.ts";
import { hook as metadata, repositoryChange } from "./repository-metadata.ts";

const bash = (command: string, stderr: string) => ({ tool_name: "Bash", tool_input: { command }, tool_response: { stdout: "", stderr } });
const GRAPHQL_LIMIT = "GraphQL: API rate limit already exceeded for user ID 1. (graphql)";
const said = (answer: unknown): string => JSON.stringify(answer ?? "");

describe("the GitHub rate-limit nudge", () => {
  it.each([
    ["gh issue create -R O/R --title t", GRAPHQL_LIMIT, { subcommand: "issue", rest: false }],
    ["cd x && gh pr view 4", GRAPHQL_LIMIT, { subcommand: "pr", rest: false }],
    ["GH_TOKEN=x gh search issues foo", GRAPHQL_LIMIT, { subcommand: "search", rest: false }],
    ["gh api repos/O/R/issues", "API rate limit exceeded for user", { subcommand: "api", rest: true }],
    ["gh api graphql -f query=x", GRAPHQL_LIMIT, { subcommand: "api", rest: false }],
    ["gh api rate_limit; gh api graphql -f query=x", "API rate limit exceeded", { subcommand: "api", rest: false }],
    ["gh pr merge 3 --auto", "You have exceeded a secondary rate limit", { subcommand: "pr", rest: false }],
  ])("reads %j", (command, output, expected) => {
    expect(rateLimited(command, output)).toEqual(expected);
  });

  it("judges a chain by the error text, not its first command", () => {
    expect(rateLimited("gh api rate_limit -q x; gh pr ready 7 -R O/R", GRAPHQL_LIMIT)?.rest).toBe(false);
    expect(rateLimited("gh api repos/O/R/issues; gh pr view 1", "gh: API rate limit exceeded for user (HTTP 403)")?.rest).toBe(true);
  });

  it.each([
    ["gh pr view 4", "GraphQL: Could not resolve to a PullRequest"],
    ["curl https://api.github.com/x", GRAPHQL_LIMIT],
    ["echo gh-issue rate limit", GRAPHQL_LIMIT],
  ])("ignores %j", (command, output) => {
    expect(rateLimited(command, output)).toBeUndefined();
  });

  it("tells a porcelain failure to retry over REST and a REST failure to wait", () => {
    expect(advice("issue", false)).toContain("retry the same operation through a REST endpoint");
    expect(advice("api", true)).toContain("reset");
    expect(advice("api", true)).not.toContain("retry the same operation");
  });

  it("answers only a rate limit", async () => {
    expect(said(await rateLimit(bash("gh issue list -R O/R", GRAPHQL_LIMIT), "claude"))).toContain("gh api rate_limit");
    expect(await rateLimit(bash("gh pr view 4", "not found"), "claude")).toBeUndefined();
    expect(await rateLimit({ tool_name: "Read" }, "claude")).toBeUndefined();
  });
});

describe("the blocked-fetch nudge", () => {
  const refusal = "Unable to verify if domain www.example.com is safe to fetch.";

  it.each([
    ["Agent", undefined, `Page 2 failed with: ${refusal}`, true],
    ["WebFetch", undefined, refusal, true],
    ["Bash", "curl -s https://x", "<title>Just a moment...</title>", true],
    ["WebFetch", undefined, "Request failed with status code 403", true],
    ["Bash", "curl -sI https://x", "HTTP/2 403 \n", true],
    ["Agent", undefined, "The reviewer found an endpoint returning 403 Forbidden for viewers.", false],
    ["Bash", "grep -n 'Access Denied' src/auth.ts", "12: throw new Error('Access Denied')", false],
    ["mcp__plugin_playwright_playwright__browser_evaluate", undefined, "Just a moment...", false],
    ["WebFetch", undefined, "# Title\n\nBody text.", false],
  ])("%s %j on %j is %s", (tool, command, output, expected) => {
    expect(blocked(tool, command, output)).toBe(expected);
  });

  it("adds context after the call", async () => {
    expect(said(await blockedFetch({ tool_name: "WebFetch", tool_response: refusal }, "claude"))).toContain("PostToolUse");
    expect(await blockedFetch({ tool_name: "WebFetch", tool_response: "fine" }, "claude")).toBeUndefined();
  });

  it("is silent when nothing was blocked", async () => {
    expect(await blockedFetch({ tool_name: "WebFetch", tool_input: {}, tool_response: "fine" }, "claude")).toBeUndefined();
  });
});

describe("the repository metadata nudge", () => {
  it.each([
    ["gh repo create o/x --public --description d", "https://github.com/o/x\n", { what: "created", repository: "o/x" }],
    ["gh repo fork a/b --clone=false", "https://github.com/me/b", { what: "forked", repository: "me/b" }],
    ["cd x && gh repo rename new -R me/old --yes", "", { what: "renamed", repository: "OWNER/REPO" }],
    ["gh api -X POST repos/o/old/transfer -f new_owner=p", "p/new private", { what: "transferred", repository: "o/old" }],
    ["GH_TOKEN=x /usr/bin/gh repo create o/r --private", "https://github.com/o/r", { what: "created", repository: "o/r" }],
  ])("reads %j", (command, output, expected) => {
    expect(repositoryChange(command, output)).toEqual(expected);
  });

  it.each([
    ["gh repo create o/r --private", "GraphQL: Name already exists on this account (createRepository)"],
    ["gh api -X POST repos/o/r/transfer -f new_owner=x", "gh: Not Found (HTTP 404)"],
    ["cat > note.md <<'EOF'\nrun `gh repo create o/r` first\nEOF", ""],
    ["git commit -m 'document gh repo create and gh repo rename'", ""],
    ["grep -n 'gh repo create' README.md", ""],
    ["gh repo view o/r --json name", "{}"],
    ["gh repo edit o/r --description d", "https://github.com/o/r"],
    ["echo gh repo create o/r", ""],
  ])("ignores %j", (command, output) => {
    expect(repositoryChange(command, output)).toBeUndefined();
  });

  it("gives the exact commands", async () => {
    const answer = said(await metadata({ tool_name: "Bash", tool_input: { command: "gh repo create o/x" }, tool_response: "https://github.com/o/x" }, "claude"));
    expect(answer).toContain("gh repo edit o/x --description");
    expect(answer).toContain("repositoryTopics");
  });

  it("is silent for an unrelated command", async () => {
    expect(await metadata({ tool_name: "Bash", tool_input: { command: "ls" }, tool_response: "" }, "claude")).toBeUndefined();
  });
});
