/**
 * On a prompt, warns the agent when the default branch of the GitHub repository it is working in is red, with urgency set by how long it has been red against how often commits usually land there.
 */
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { z } from "zod";
import { digest, readRecord, writeRecord } from "../dispatch/state.ts";
import { type Payload, stringField } from "../dispatch/payload.ts";
import { LockedError, withLock } from "../lock.ts";
import { cacheDirectory } from "../paths.ts";
import { type Answer, type Hook, context, main } from "./hook.ts";
import { agePressure, due, elapsed } from "./pressure.ts";
import { originRepository } from "./private-references.ts";

/**
 * GitHub is asked about a repository at most this often, whatever the number of sessions, and a session at full pressure is told no more often.
 */
export const QUERY_INTERVAL_MILLISECONDS = 300_000;
const ROUTINE_INTERVAL_MILLISECONDS = 1_800_000;
const SAME_FINDINGS_FLOOR_MILLISECONDS = 3_600_000;
/* Two lookups must fit inside the time the registry gives this hook. */
const LOOKUP_TIMEOUT_MILLISECONDS = 4000;
/* The most one page of the API holds. */
const RUNS_PER_PAGE = 100;
/* Pressure at which the wording escalates: red for as long as the repository usually takes to land another commit. */
const URGENT_PRESSURE = 0.5;
/* Only these conclusions say anything about the code; cancelled, skipped and neutral runs do not. */
const RED: ReadonlySet<string> = new Set(["failure", "timed_out", "startup_failure"]);
const GREEN = "success";

const run = z.object({ workflow_id: z.number(), name: z.string(), html_url: z.string(), id: z.number(), head_sha: z.string(), created_at: z.string(), conclusion: z.string() });
export type Run = z.infer<typeof run>;

export interface Health {
  readonly workflow: string;
  readonly run: number;
  readonly redFor: number;
  /** Whether the failing streak is at least this long, because no success is among the runs read. */
  readonly atLeast: boolean;
  readonly pressure: number;
  readonly commitsOnRed: number;
  readonly redWorkflows: number;
}

interface Streak {
  readonly newest: Run;
  readonly since: number;
  readonly atLeast: boolean;
}

/* Each workflow whose newest decisive run failed, with where its failing streak began. Runs arrive newest first. */
function redStreaks(runs: readonly Run[]): readonly Streak[] {
  const workflows = new Map<number, Run[]>();
  for (const entry of runs) workflows.set(entry.workflow_id, [...(workflows.get(entry.workflow_id) ?? []), entry]);

  return [...workflows.values()].flatMap((ofWorkflow) => {
    const decisive = ofWorkflow.filter(({ conclusion }) => conclusion === GREEN || RED.has(conclusion));
    const green = decisive.findIndex(({ conclusion }) => conclusion === GREEN);
    const streak = green === -1 ? decisive : decisive.slice(0, green);
    const [newest] = streak;
    const oldest = streak.at(-1);

    return newest === undefined || oldest === undefined ? [] : [{ newest, since: Date.parse(oldest.created_at), atLeast: green === -1 }];
  });
}

/* The median gap between distinct commits landing on the branch, or `fallback` when fewer than two are known, which makes a first failure read as half pressure. */
function typicalGap(runs: readonly Run[], fallback: number): number {
  const landed = new Map(runs.toReversed().map((entry) => [entry.head_sha, Date.parse(entry.created_at)]));
  const times = [...landed.values()].toSorted((left, right) => left - right);
  const gaps = times.slice(1).flatMap((time, index) => {
    const gap = time - (times[index] ?? time);

    return gap > 0 ? [gap] : [];
  });
  const sorted = gaps.toSorted((left, right) => left - right);
  const lower = sorted[Math.floor((sorted.length - 1) / 2)];
  const upper = sorted[Math.ceil((sorted.length - 1) / 2)];

  return lower === undefined || upper === undefined ? fallback : (lower + upper) / 2;
}

/** The workflow that has been red longest, with its pressure, or `undefined` when the branch is green. */
export function assess(runs: readonly Run[], now: number): Health | undefined {
  const streaks = redStreaks(runs);
  const [worst] = streaks.toSorted((left, right) => left.since - right.since);
  if (worst === undefined) return undefined;
  const redFor = Math.max(0, now - worst.since);
  const landed = new Set(runs.filter((entry) => Date.parse(entry.created_at) >= worst.since).map((entry) => entry.head_sha));

  return { workflow: worst.newest.name, run: worst.newest.id, redFor, atLeast: worst.atLeast, pressure: agePressure(redFor, typicalGap(runs, redFor)), commitsOnRed: landed.size, redWorkflows: streaks.length };
}

export function notice(repository: string, branch: string, health: Health): string {
  const { pressure, commitsOnRed, redWorkflows } = health;
  const urgent = commitsOnRed > 1 ? "URGENT: other work is landing on a red base, so fix it before continuing." : "URGENT: it has been red longer than this repository usually goes between commits, so fix it before continuing.";
  const tier = pressure < URGENT_PRESSURE ? "Fix it before building on it." : urgent;
  const stacked = commitsOnRed > 1 ? `, ${String(commitsOnRed)} commits landed since` : "";
  const more = redWorkflows > 1 ? ` (${String(redWorkflows)} workflows red, longest shown)` : "";
  const percent = new Intl.NumberFormat("en-GB", { style: "percent" }).format(pressure);

  return `Default branch ${repository}@${branch} is red: ${health.workflow} has failed for ${health.atLeast ? "at least " : ""}${elapsed(health.redFor)}${stacked}, pressure ${percent}${more}. ${tier} Check for an existing fix first (\`gh pr list --repo ${repository} --state open\`), read the failure with \`gh run view ${String(health.run)} --repo ${repository} --log-failed\`, and fix it through the normal pull request cycle in a worktree. If the repository is not yours to change, tell the user instead.`;
}

/** Reads a REST path through `gh`. */
export type Api = (path: string) => unknown;

export const api: Api = (path) => JSON.parse(execFileSync("gh", ["api", path], { encoding: "utf8", timeout: LOOKUP_TIMEOUT_MILLISECONDS, stdio: ["ignore", "pipe", "pipe"] }));

const listed = z.object({ fetchedAt: z.number(), branch: z.string(), runs: z.array(run) });
const stored = z.union([listed, z.object({ fetchedAt: z.number(), error: z.string() })]);

function query(repository: string, read: Api, now: number): z.infer<typeof listed> {
  const { default_branch: branch } = z.object({ default_branch: z.string() }).parse(read(`repos/${repository}`));
  const listing = read(`repos/${repository}/actions/runs?branch=${encodeURIComponent(branch)}&event=push&status=completed&per_page=${String(RUNS_PER_PAGE)}`);

  return { fetchedAt: now, branch, runs: z.object({ workflow_runs: z.array(run) }).parse(listing).workflow_runs };
}

/* One query per repository per interval, shared by every session; a failure is remembered for the interval too, so it is not retried on every prompt. */
function readState(repository: string, read: Api, file: string, now: number): z.infer<typeof listed> {
  const cached = stored.safeParse(readRecord(file));
  let state = cached.success && now - cached.data.fetchedAt < QUERY_INTERVAL_MILLISECONDS ? cached.data : undefined;
  if (state === undefined) {
    try {
      state = query(repository, read, now);
    } catch (error) {
      state = { fetchedAt: now, error: error instanceof Error ? error.message : String(error) };
    }
    writeRecord(file, state);
  }
  if ("error" in state) throw new Error(`could not read CI state for ${repository}: ${state.error}`);

  return state;
}

export interface World {
  readonly api: Api;
  readonly directory: string;
  readonly now: number;
}

/** The warning due to this session about the repository it is working in, if any. */
export function warning(input: Payload, world: World): Answer {
  const session = stringField(input, "session_id");
  const cwd = stringField(input, "cwd");
  const repository = cwd === undefined ? undefined : originRepository(cwd);
  if (session === undefined || repository === undefined) return undefined;
  const key = digest(repository);
  const { branch, runs } = readState(repository, world.api, join(world.directory, `${key}.json`), world.now);
  const health = assess(runs, world.now);
  if (health === undefined) return undefined;
  const told = join(world.directory, `${digest([session, repository])}.json`);
  const previous = z.object({ at: z.number(), fingerprint: z.string() }).safeParse(readRecord(told));
  const current = { fingerprint: `${health.workflow}|${String(health.run)}`, pressure: health.pressure, now: world.now };
  const limits = { shortest: QUERY_INTERVAL_MILLISECONDS, longest: ROUTINE_INTERVAL_MILLISECONDS, sameFindingsFloor: SAME_FINDINGS_FLOOR_MILLISECONDS };
  if (!due(previous.success ? previous.data : undefined, current, limits)) return undefined;
  writeRecord(told, { at: world.now, fingerprint: current.fingerprint });

  return context("UserPromptSubmit", notice(repository, branch, health));
}

export const hook: Hook = (input) => {
  const directory = join(cacheDirectory(process.env), "examples", "default-branch-health");
  try {
    return withLock(join(directory, "lock"), () => warning(input, { api, directory, now: Date.now() }));
  } catch (error) {
    /* Another session is asking about a repository this moment; this one hears on a later prompt. */
    if (error instanceof LockedError) return undefined;
    throw error;
  }
};

if (import.meta.main) await main(hook);
