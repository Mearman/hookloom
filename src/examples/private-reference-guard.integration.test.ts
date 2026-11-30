/* A stand-in `gh` and throwaway git repositories: nothing here reaches GitHub. */
import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import { guard } from "./private-reference-guard.ts";
import { CACHE_MILLISECONDS, type Gh, Lookups, addedPrivateReferences, references, repositoryOfAddress, repositoryWrites } from "./private-references.ts";

const VISIBILITY: Readonly<Record<string, string>> = { "me/public": "false", "me/secret": "true", "me/other-secret": "true", "other/open": "false" };
const OWNERS = ["me", "theorg"];

function setup() {
  const box = sandbox();
  const calls: (readonly string[])[] = [];
  const answer: Gh = (args) => {
    calls.push(args);
    if (args[1] === "user") return "Me\n";
    if (args[1] === "user/orgs") return "TheOrg\n";

    return VISIBILITY[args[1]?.slice("repos/".length) ?? ""];
  };
  let time = 0;
  const lookups = new Lookups(answer, box.path("lookups.json"), () => time);
  const repository = (name: string, origin: string): string => {
    const directory = box.path(name);
    mkdirSync(directory);
    execFileSync("git", ["init", "-q", directory]);
    execFileSync("git", ["-C", directory, "remote", "add", "origin", origin]);

    return directory;
  };

  return {
    box,
    calls,
    lookups,
    repository,
    advance: (milliseconds: number) => {
      time += milliseconds;
    },
  };
}

const denied = (answer: unknown): boolean => JSON.stringify(answer ?? "").includes('"permissionDecision":"deny"');

describe("finding references", () => {
  it("finds URLs, SSH addresses and numbered forms", () => {
    expect(references("see https://github.com/Me/Secret/issues/4, git@github.com:Other/Thing.git and stranger/repo#12.", OWNERS)).toEqual(["me/secret", "other/thing", "stranger/repo"]);
  });

  it("counts a bare pair only for the user's own accounts", () => {
    expect(references("uses Me/secret and and/or and stranger/repo", OWNERS)).toEqual(["me/secret"]);
    expect(references("uses Me/secret", [])).toEqual([]);
  });

  it("ignores paths and trailing punctuation, and lists each repository once", () => {
    expect(references("in /Users/me/Developer/Me/secret and ~/me/secret/x", OWNERS)).toEqual([]);
    expect(references("the Me/secret. Then Me/secret, again", OWNERS)).toEqual(["me/secret"]);
    expect(references("github.com/me/secret.git and github.com/ME/SECRET and me/secret#1", OWNERS)).toEqual(["me/secret"]);
  });
});

describe("reading an origin address", () => {
  it.each(["https://github.com/Me/Public.git", "git@github.com:me/public.git", "git@github.com-443:me/public.git", "ssh://git@github.com/me/public", "ssh://git@ssh.github.com:443/me/public.git"])("reads %s", (address) => {
    expect(repositoryOfAddress(address)).toBe("me/public");
  });

  it.each(["git@example.com:me/public.git", "https://example.com/me/public", "/srv/git/public"])("ignores %s", (address) => {
    expect(repositoryOfAddress(address)).toBeUndefined();
  });
});

describe("looking repositories up", () => {
  it("asks once and remembers until the answer expires", () => {
    const { lookups, calls, advance } = setup();
    expect([lookups.visibility("me/secret"), lookups.visibility("me/secret"), lookups.visibility("me/public")]).toEqual(["private", "private", "public"]);
    expect(calls.filter((call) => call[1] === "repos/me/secret")).toHaveLength(1);
    advance(CACHE_MILLISECONDS);
    lookups.visibility("me/secret");
    expect(calls.filter((call) => call[1] === "repos/me/secret")).toHaveLength(2);
  });

  it("does not remember a repository it cannot see", () => {
    const { lookups, calls } = setup();
    expect([lookups.visibility("nobody/nothing"), lookups.visibility("nobody/nothing")]).toEqual(["unknown", "unknown"]);
    expect(calls).toHaveLength(2);
  });

  it("names the login and organisations in lower case, or nobody", () => {
    const { lookups, box } = setup();
    expect(lookups.owners()).toEqual(OWNERS);
    expect(new Lookups(() => undefined, box.path("empty.json")).owners()).toEqual([]);
  });

  it.each([
    ["builds on https://github.com/me/secret", "", "me/public", ["me/secret"]],
    ["see me/secret#1", "", "me/other-secret", []],
    ["see me/secret#1", "", "nobody/nothing", []],
    ["see other/open#1 and nobody/nothing#2 and me/public#3", "", "me/public", []],
    ["see me/secret#1", "", "me/secret", []],
    ["see me/secret#1 and more", "see me/secret#1", "me/public", []],
    ["see me/secret#1 and me/other-secret#2", "see me/secret#1", "me/public", ["me/other-secret"]],
  ])("finds what %j adds to %j in %s", (added, previous, target, expected) => {
    expect(addedPrivateReferences({ added, previous, target }, setup().lookups)).toEqual(expected);
  });
});

describe("reading commands", () => {
  const targets = (command: string, cwd: string) => repositoryWrites(command, cwd).map((write) => write.target);

  it("names a write's repository by flag, endpoint or directory", () => {
    const { repository, box } = setup();
    const directory = repository("public", "https://github.com/me/public.git");
    expect(targets("gh issue create -R me/public --title t --body b", box.root)).toEqual(["me/public"]);
    expect(targets("gh pr comment 3 --repo=Me/Public -b x", box.root)).toEqual(["me/public"]);
    expect(targets("gh issue create --title t", directory)).toEqual(["me/public"]);
    expect(targets("gh api repos/me/public/issues -f title=t -f body=b", box.root)).toEqual(["me/public"]);
    expect(targets("gh api -X PATCH /repos/me/public/issues/3 -f body=b", box.root)).toEqual(["me/public"]);
  });

  it.each(["gh api repos/me/public/issues", "gh issue view 3 -R me/public", "gh api graphql -f query=x", "gh api -X PATCH repos/$R/issues/3 -f body=b", 'echo "gh issue create -R me/public"'])("does not count %j", (command) => {
    expect(targets(command, setup().box.root)).toEqual([]);
  });

  it("places a commit in its directory or the one -C names", () => {
    const { repository, box } = setup();
    const directory = repository("public", "git@github.com:me/public.git");
    expect(targets("git commit -m x", directory)).toEqual(["me/public"]);
    expect(targets(`git -C ${JSON.stringify(directory)} commit -m x`, box.root)).toEqual(["me/public"]);
  });

  it("lets the escape through", () => {
    const { box } = setup();
    expect(targets("PRIVATE_REF_OK=1 gh issue create -R me/public --title t", box.root)).toEqual([]);
    expect(targets("PRIVATE_REF_OK=0 gh issue create -R me/public --title t", box.root)).toEqual(["me/public"]);
  });

  it("reads the body a command takes from a file", () => {
    const { box } = setup();
    writeFileSync(box.path("body.md"), "builds on me/secret#1");
    expect(repositoryWrites("gh issue create -R me/public -t t -F body.md", box.root)[0]?.files).toContain("me/secret#1");
  });
});

describe("the guard", () => {
  function guarded() {
    const made = setup();
    const publicRepository = made.repository("public", "https://github.com/me/public");
    const privateRepository = made.repository("private", "https://github.com/me/other-secret");
    const bash = (command: string, cwd: string) => guard({ tool_name: "Bash", tool_input: { command }, cwd }, made.lookups);
    const edit = (tool: string, input: Record<string, unknown>) => guard({ tool_name: tool, tool_input: input }, made.lookups);

    return { ...made, publicRepository, privateRepository, bash, edit };
  }

  it("refuses an issue that names a private repository, saying how to allow it", () => {
    const { bash, privateRepository } = guarded();
    const answer = bash("gh issue create -R me/public --title t --body 'builds on me/secret#2'", privateRepository);
    expect(denied(answer)).toBe(true);
    expect(JSON.stringify(answer)).toContain("PRIVATE_REF_OK=1");
  });

  it("allows a reference the command opts out for", () => {
    const { bash, publicRepository } = guarded();
    expect(denied(bash("PRIVATE_REF_OK=1 git commit -m 'port from me/secret#2'", publicRepository))).toBe(false);
  });

  it("scans a heredoc body", () => {
    const { bash, privateRepository } = guarded();
    expect(denied(bash("gh pr create -R me/public --title t --body \"$(cat <<'EOF'\nsee https://github.com/me/secret/pull/9\nEOF\n)\"", privateRepository))).toBe(true);
  });

  it("allows the same text bound for a private repository", () => {
    const { bash, publicRepository, privateRepository } = guarded();
    expect(denied(bash("gh issue create -R me/other-secret --title t --body 'see me/secret#2'", publicRepository))).toBe(false);
    expect(denied(bash("git commit -m 'see me/secret#2'", privateRepository))).toBe(false);
  });

  it("judges a commit by what it names", () => {
    const { bash, publicRepository } = guarded();
    expect(denied(bash("git commit -m 'port from me/secret#2'", publicRepository))).toBe(true);
    expect(denied(bash("git commit -m 'port from other/open#2'", publicRepository))).toBe(false);
    expect(denied(bash("PRIVATE_REF_OK=1 git commit -m 'port from me/secret#2'", publicRepository))).toBe(false);
  });

  it("refuses a write, edit or notebook change that adds a reference to a public repository", () => {
    const { edit, publicRepository } = guarded();
    const path = `${publicRepository}/README.md`;
    expect(denied(edit("Write", { file_path: path, content: "built on https://github.com/me/secret" }))).toBe(true);
    expect(denied(edit("Edit", { file_path: path, old_string: "x", new_string: "see me/secret#1" }))).toBe(true);
    expect(denied(edit("NotebookEdit", { notebook_path: path, new_source: "see me/secret#1" }))).toBe(true);
  });

  it("allows an edit that keeps a reference the file already had", () => {
    const { edit, publicRepository } = guarded();
    const path = `${publicRepository}/README.md`;
    writeFileSync(path, "built on me/secret#1\n");
    expect(denied(edit("Write", { file_path: path, content: "built on me/secret#1\nmore\n" }))).toBe(false);
    expect(denied(edit("Edit", { file_path: path, old_string: "built on me/secret#1", new_string: "built on me/secret#1, more" }))).toBe(false);
  });

  it("allows a file outside any repository or in a private one, and judges a file not yet written by its repository", () => {
    const { edit, box, publicRepository, privateRepository } = guarded();
    expect(denied(edit("Write", { file_path: box.path("notes.md"), content: "me/secret#1" }))).toBe(false);
    expect(denied(edit("Write", { file_path: `${privateRepository}/new/dir/x.md`, content: "me/secret#1" }))).toBe(false);
    expect(denied(edit("Write", { file_path: `${publicRepository}/docs/new/x.md`, content: "me/secret#1" }))).toBe(true);
  });
});
