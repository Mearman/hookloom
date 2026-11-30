import { chmodSync, writeFileSync } from "node:fs";
import { delimiter } from "node:path";
import { describe, expect, it, onTestFinished } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import { type Facts, commentTargets, guard, lookUp, unanswered } from "./issue-comment-guard.ts";

const facts = (extra: Partial<Facts> = {}): Facts => ({ repository: "o/r", number: 4, currentUser: "me", author: "me", pullRequest: false, commenters: [], ...extra });
const call = (command: string) => ({ tool_name: "Bash", tool_input: { command }, cwd: "/work" });

describe("finding comments", () => {
  it.each([
    ["gh issue comment 12 --body hi", [{ number: 12 }]],
    ["gh issue comment 12 -R o/r -b 'two words'", [{ repository: "o/r", number: 12 }]],
    ["gh issue comment --repo=o/r 12 -F body.md", [{ repository: "o/r", number: 12 }]],
    ["gh issue comment https://github.com/o/r/issues/7 -b x", [{ repository: "o/r", number: 7 }]],
    ["cd x && FOO=1 gh issue comment 3 -b x", [{ number: 3 }]],
    ["for n in 1; do gh issue comment 9 -b x; done", [{ number: 9 }]],
    ["gh api repos/o/r/issues/5/comments -f body=x", [{ repository: "o/r", number: 5 }]],
    ["gh api -X POST /repos/o/r/issues/5/comments --input body.json", [{ repository: "o/r", number: 5 }]],
    ["gh api repos/{owner}/{repo}/issues/5/comments -f body=x", [{ number: 5 }]],
    ["ISSUE_COMMENT_OK=0 gh issue comment 5 -b x", [{ number: 5 }]],
  ])("reads %j", (command, targets) => {
    expect(commentTargets(command)).toEqual(targets);
  });

  it.each([
    "gh api repos/o/r/issues/5/comments",
    "gh api repos/o/r/issues/5/comments --jq '.[].id'",
    "gh api repos/o/r/issues/5 -X PATCH -f state=closed",
    "gh issue view 5 --comments",
    "gh issue comment 5 --edit-last -b x",
    "ISSUE_COMMENT_OK=1 gh issue comment 5 -b x",
    'echo "gh issue comment 5 -b x"',
    "cat <<'EOF'\ngh issue comment 5 -b x\nEOF",
    "git status",
  ])("ignores %j", (command) => {
    expect(commentTargets(command)).toEqual([]);
  });
});

describe("deciding", () => {
  it.each([
    ["an own issue with no discussion", facts(), true],
    ["only own comments", facts({ commenters: [{ login: "me", type: "User" }] }), true],
    ["only automated comments", facts({ commenters: [{ login: "ci", type: "Bot" }] }), true],
    ["another person's comment", facts({ commenters: [{ login: "them", type: "User" }] }), false],
    ["someone else's issue", facts({ author: "them" }), false],
    ["a pull request", facts({ pullRequest: true }), false],
  ])("judges %s", (_name, found, expected) => {
    expect(unanswered(found)).toBe(expected);
  });

  it("refuses with the way to put the text in the body", () => {
    const answer = JSON.stringify(guard(call("gh issue comment 4 -b 'a requirement'"), () => facts()));
    expect(answer).toContain("deny");
    expect(answer).toContain("o/r#4");
    expect(answer).toContain("gh issue edit 4 -R o/r --body-file");
    expect(answer).toContain("ISSUE_COMMENT_OK=1");
  });

  it("refuses the API form too", () => {
    expect(JSON.stringify(guard(call("gh api repos/o/r/issues/4/comments -f body=x"), () => facts()))).toContain("deny");
  });

  it("allows discussion, someone else's issue, a pull request and the escape", () => {
    for (const found of [facts({ commenters: [{ login: "them", type: "User" }] }), facts({ author: "them" }), facts({ pullRequest: true })]) {
      expect(guard(call("gh issue comment 4 -b x"), () => found)).toBeUndefined();
    }
    expect(guard(call("ISSUE_COMMENT_OK=1 gh issue comment 4 -b x"), () => facts())).toBeUndefined();
  });

  it("allows what it cannot look up, and unrelated commands", () => {
    expect(guard(call("gh issue comment 4 -b x"), () => undefined)).toBeUndefined();
    expect(guard(call("gh issue view 4 --comments"), () => facts())).toBeUndefined();
    expect(guard({ tool_name: "Read" }, () => facts())).toBeUndefined();
  });
});

describe.runIf(process.platform !== "win32")("looking an issue up through gh", () => {
  function standIn(script: string) {
    const box = sandbox();
    const path = box.path("gh");
    writeFileSync(path, `#!/bin/sh\n${script}\n`);
    chmodSync(path, "755");
    const previous = process.env["PATH"];
    process.env["PATH"] = `${box.root}${delimiter}${previous ?? ""}`;
    onTestFinished(() => {
      process.env["PATH"] = previous;
    });

    return box.root;
  }

  it("reads the author, the user and every commenter", () => {
    const cwd = standIn(`case "$*" in
  "repo view"*) echo o/r ;;
  "api user"*) echo me ;;
  "api --paginate"*) echo '{"login":"them","type":"User"}' ;;
  "api repos/o/r/issues/4 "*) echo '{"login":"me","pr":false}' ;;
  *) exit 2 ;;
esac`);
    expect(lookUp({ number: 4 }, cwd)).toEqual(facts({ commenters: [{ login: "them", type: "User" }] }));
  });

  it("reports nothing when gh fails", () => {
    expect(lookUp({ number: 4 }, standIn("exit 1"))).toBeUndefined();
  });
});
