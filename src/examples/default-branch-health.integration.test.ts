import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { sandbox } from "../../test/support/sandbox.ts";
import { type Api, type Health, QUERY_INTERVAL_MILLISECONDS, type Run, assess, notice, warning } from "./default-branch-health.ts";
import { agePressure, elapsed } from "./pressure.ts";

const HOUR = 3_600_000;
/* How long before now a run happened, in milliseconds. */
const AGO = { instant: 1, hour: HOUR, two: 7_200_000, three: 10_800_000, five: 18_000_000, nine: 32_400_000, ten: 36_000_000 };
/* Hours since a failure, from the moment of it to long after. */
const AGES = { none: 0, one: HOUR, three: 10_800_000, long: 360_000_000 };
const QUARTER_HOUR = 900_000;
const FOUR_HOURS = 14_400_000;
const NEXT_RUN = 8;
const HALF = 0.5;
/* Each query reads the repository and then its runs. */
const TWO_QUERIES = 4;
const NOW = Date.parse("2000-06-01T12:00:00Z");
/* Bytes that are not UTF-8 text. */
const NOT_TEXT = Buffer.from("fffe", "hex");
const ROUTINE = 1_800_000;
const LONG_AFTER = 9_000_000;

function run(conclusion: string, ago: number, sha: string, { workflow = 1, id = 1 }: { workflow?: number; id?: number } = {}): Run {
  return { workflow_id: workflow, name: `wf${String(workflow)}`, conclusion, created_at: new Date(NOW - ago).toISOString(), head_sha: sha, html_url: `https://example.com/runs/${String(id)}`, id };
}

describe("judging the branch", () => {
  it("is green when the newest run succeeded", () => {
    expect(assess([run("success", 1, "b"), run("failure", AGO.two, "a")], NOW)).toBeUndefined();
  });

  it("starts the streak at the oldest failure after the last success", () => {
    const health = assess([run("failure", HOUR, "c"), run("failure", AGO.three, "b"), run("success", AGO.five, "a"), run("failure", AGO.nine, "z")], NOW);
    expect(health).toMatchObject({ redFor: AGO.three, atLeast: false });
  });

  it("neither ends nor hides a streak at a cancelled run", () => {
    expect(assess([run("cancelled", 1, "d"), run("failure", HOUR, "c"), run("cancelled", AGO.two, "b"), run("failure", AGO.three, "a")], NOW)?.redFor).toBe(AGO.three);
  });

  it("calls a streak with no success in range a lower bound", () => {
    expect(assess([run("failure", HOUR, "a")], NOW)?.atLeast).toBe(true);
  });

  it("judges workflows apart", () => {
    expect(assess([run("success", 1, "b"), run("failure", HOUR, "a", { workflow: 2, id: 2 })], NOW)).toMatchObject({ workflow: "wf2", redWorkflows: 1 });
  });

  it("measures pressure against the median gap between commits", () => {
    const health = assess([run("failure", 0, "d"), run("failure", HOUR, "c"), run("failure", AGO.two, "b"), run("success", AGO.ten, "a")], NOW);
    expect(health?.pressure).toBeCloseTo(agePressure(AGO.two, HOUR));
  });

  it("reads one failing commit as half pressure", () => {
    expect(assess([run("failure", HOUR, "a")], NOW)?.pressure).toBe(HALF);
  });

  it("raises pressure with age, sooner for a faster repository", () => {
    const levels = Object.values(AGES).map((age) => agePressure(age, HOUR));
    expect(levels).toEqual(levels.toSorted((left, right) => left - right));
    expect(levels.at(-1)).toBeLessThan(1);
    expect(agePressure(HOUR, QUARTER_HOUR)).toBeGreaterThan(agePressure(HOUR, FOUR_HOURS));
  });

  it("counts the commits landed since the streak began", () => {
    expect(assess([run("failure", HOUR, "c"), run("failure", AGO.two, "b"), run("failure", AGO.three, "a"), run("success", AGO.nine, "z")], NOW)).toMatchObject({ commitsOnRed: 3, redFor: AGO.three });
  });

  it("escalates the wording and names the failure", () => {
    const quiet: Health = { workflow: "CI", run: 7, redFor: 60_000, atLeast: false, pressure: 0.1, commitsOnRed: 1, redWorkflows: 1 };
    expect(notice("o/r", "main", quiet)).not.toContain("URGENT");
    const loud = notice("o/r", "main", { ...quiet, pressure: 0.9, commitsOnRed: 4 });
    expect(loud).toMatch(/URGENT: other work is landing/u);
    expect(loud).toContain("4 commits landed since");
    expect(loud).toContain("gh run view 7 --repo o/r --log-failed");
    expect(notice("o/r", "main", { ...quiet, pressure: 0.9 })).not.toContain("other work is landing");
  });

  it.each(Object.entries({ "59m": 3_540_000, "1h05m": 3_900_000, "47h00m": 169_200_000, "2d01h": 176_400_000 }))("writes %s", (text, milliseconds) => {
    expect(elapsed(milliseconds)).toBe(text);
  });
});

describe("telling a session", () => {
  function world() {
    const box = sandbox();
    const cwd = box.path("repository");
    mkdirSync(cwd);
    execFileSync("git", ["init", "-q", cwd]);
    execFileSync("git", ["-C", cwd, "remote", "add", "origin", "https://github.com/o/r.git"]);
    const calls: string[] = [];
    let failing = 7;
    const api: Api = (path) => {
      calls.push(path);

      return path === "repos/o/r" ? { default_branch: "main" } : { workflow_runs: [run("failure", HOUR, "a", { id: failing })] };
    };
    const directory = box.path("state");
    const at = (now: number, { session = "s", read = api }: { session?: string; read?: Api } = {}) => JSON.stringify(warning({ session_id: session, cwd }, { api: read, directory, now }) ?? "");

    return {
      calls,
      at,
      directory,
      fail: (id: number) => {
        failing = id;
      },
    };
  }

  it("asks GitHub once per interval however many sessions there are", () => {
    const { at, calls } = world();
    at(NOW);
    at(NOW + QUERY_INTERVAL_MILLISECONDS - 1, { session: "other" });
    expect(calls).toHaveLength(2);
    at(NOW + QUERY_INTERVAL_MILLISECONDS);
    expect(calls).toHaveLength(TWO_QUERIES);
  });

  it("reports a failed query and does not retry it within the interval", () => {
    const { at } = world();
    let attempts = 0;
    const broken: Api = () => {
      attempts += 1;
      throw new Error("boom");
    };
    expect(() => at(NOW, { read: broken })).toThrow("boom");
    expect(() => at(NOW + 1, { read: broken })).toThrow("boom");
    expect(attempts).toBe(1);
  });

  it("tells again when its record of what was told cannot be read", () => {
    const { at, directory } = world();
    at(NOW);
    for (const name of readdirSync(directory)) {
      if (readFileSync(join(directory, name), "utf8").includes("fingerprint")) writeFileSync(join(directory, name), NOT_TEXT);
    }
    expect(at(NOW + 1)).toContain("is red");
  });

  it("tells the same red run once an hour at most, and a new failing run as soon as the pressure allows", () => {
    const { at, fail } = world();
    expect(at(NOW)).toContain("is red");
    expect(at(NOW + ROUTINE + 1)).toBe('""');
    fail(NEXT_RUN);
    expect(at(NOW + ROUTINE + QUERY_INTERVAL_MILLISECONDS + 1)).toContain("is red");
    expect(at(NOW + LONG_AFTER)).toContain("is red");
  });
});
