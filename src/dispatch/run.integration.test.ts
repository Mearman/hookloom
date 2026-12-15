/* Runs real handler processes through the whole dispatcher. */
import { once } from "node:events";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import { harnesses } from "../events.ts";
import { sandbox } from "../../test/support/sandbox.ts";

const group = (handler: Record<string, unknown>, extra: Record<string, unknown> = {}) => ({ harnesses: ["claude", "codex"], ...extra, hooks: [{ type: "command", ...handler }] });
const claude = (handler: Record<string, unknown>) => ({ harnesses: ["claude"], hooks: [{ type: "command", ...handler }] });

const OK = 200;
const SERVER_ERROR = 500;

describe("running command handlers", () => {
  it.each(harnesses)("gives %s handlers the input and the environment, the handler's value winning, literally", async (harness) => {
    const box = sandbox();
    const value = "spaces '$HOME' $(false); backtick `false`";
    const body =
      harness === "antigravity"
        ? 'process.stdout.write(JSON.stringify({ decision: "continue", reason: `${process.env.VALUE}|${process.env.SHARED}|${process.env.GROUP}|${read()}` }));'
        : 'process.stdout.write(`${process.env.VALUE}|${process.env.SHARED}|${process.env.GROUP}|${read()}`);';
    const command = box.command(body);
    box.write({ env: { VALUE: "shared", SHARED: "s" }, Stop: [{ harnesses: [harness], env: { VALUE: "group", GROUP: "g" }, hooks: [{ type: "command", command, env: { VALUE: value } }] }] });
    const input = harness === "antigravity" ? { hookEventName: "Stop" } : { hook_event_name: "Stop" };
    const response = await box.send(harness, input);
    const actual = harness === "antigravity" ? (JSON.parse(response.stdout) as { reason: string }).reason : response.stdout.trimEnd();
    expect(actual).toBe(`${value}|s|g|${JSON.stringify(input)}`);
  });

  it("dispatches Antigravity PreToolUse payloads and returns strict protojson", async () => {
    const box = sandbox();
    const command = box.command('const payload = JSON.parse(read()); process.stdout.write(JSON.stringify({ decision: "deny", reason: `blocked ${payload.toolCall.args.CommandLine}` }));');
    box.write({ PreToolUse: [{ harnesses: ["antigravity"], matcher: "run_command", hooks: [{ type: "command", command, when: { field: "CommandLine", pattern: "\\brm\\b" } }] }] });
    const denied = await box.send("antigravity", { hookEventName: "PreToolUse", conversationId: "c1", toolCall: { id: "t1", name: "run_command", args: { CommandLine: "rm -rf /tmp/x" } } });
    expect(denied.code).toBe(0);
    expect(JSON.parse(denied.stdout)).toEqual({ decision: "deny", reason: "blocked rm -rf /tmp/x" });
    const allowed = await box.send("antigravity", { hookEventName: "PreToolUse", conversationId: "c1", toolCall: { id: "t2", name: "run_command", args: { CommandLine: "ls -la" } } });
    expect(allowed).toEqual({ code: 0, stdout: "", stderr: "" });
  });

  it("runs a program with arguments and no shell", async () => {
    const box = sandbox();
    box.write({ Stop: [claude({ command: "node", args: ["-e", "process.stdout.write(process.argv[1])", "a b $c"] })] });
    expect((await box.send("claude", { hook_event_name: "Stop" })).stdout).toBe("a b $c\n");
  });

  it("answers nothing for an event with no handlers", async () => {
    const box = sandbox();
    box.write({});
    expect(await box.send("claude", { hook_event_name: "Stop" })).toEqual({ code: 0, stdout: "", stderr: "" });
  });

  it("stops a handler that exceeds its timeout", async () => {
    const box = sandbox();
    box.write({ Stop: [group({ command: box.command("setInterval(() => {}, 1000);"), timeout: 0.5 })] });
    const response = await box.send("claude", { hook_event_name: "Stop" });
    expect(response.code).not.toBe(0);
    expect(response.stderr).toContain("timed out after 0.5 seconds");
  });

  it("does not wait for an async handler, which still receives the input", async () => {
    const box = sandbox();
    const marker = box.path("done");
    box.write({ Stop: [group({ command: box.command(`const input = read(); setTimeout(() => appendFileSync(${JSON.stringify(marker)}, input), 300);`), async: true })] });
    await box.send("claude", { hook_event_name: "Stop" });
    expect(existsSync(marker)).toBe(false);
    await vi.waitFor(() => {
      expect(readFileSync(marker, "utf8")).toContain("Stop");
    }, { timeout: 10_000 });
  });

  it("fails loudly on a registry a harness cannot run", async () => {
    const box = sandbox();
    box.write({ Stop: [group({ command: "x", cache: { ttl: 5 } })] });
    await expect(box.send("claude", { hook_event_name: "Stop" })).rejects.toThrow("deciding event cannot cache");
  });

  it("fails when a named registry is missing", async () => {
    const box = sandbox();
    await expect(box.send("claude", { hook_event_name: "Stop" })).rejects.toThrow("ENOENT");
  });

  it("validates an edited registry afresh and keeps one memo", async () => {
    const box = sandbox();
    const memos = () => readdirSync(box.cache).filter((name) => name.endsWith(".memo"));
    box.write({ Stop: [group({ command: box.command('console.log("one")') })] });
    await box.send("claude", { hook_event_name: "Stop" });
    const first = memos();
    await box.send("claude", { hook_event_name: "Stop" });
    expect(memos()).toEqual(first);
    box.write({ Stop: [group({ command: box.command('console.log("two")') })] });
    expect((await box.send("claude", { hook_event_name: "Stop" })).stdout).toBe("two\n");
    expect(memos()).toHaveLength(1);
    expect(memos()).not.toEqual(first);
  });
});

describe("HTTP handlers", () => {
  async function server(status: number, body: string) {
    const requests: { headers: Record<string, unknown>; body: string }[] = [];
    const listening = createServer((request, response) => {
      const chunks: Buffer[] = [];
      request.on("data", (chunk: Buffer) => {
        chunks.push(chunk);
      });
      request.on("end", () => {
        requests.push({ headers: request.headers, body: Buffer.concat(chunks).toString() });
        response.writeHead(status).end(body);
      });
    });
    listening.listen(0, "127.0.0.1");
    await once(listening, "listening");
    onTestFinished(() => {
      listening.close();
    });
    const address = listening.address();
    if (address === null || typeof address === "string") throw new Error("no port");

    return { url: `http://127.0.0.1:${String(address.port)}/`, requests };
  }

  it("posts the input with only the allowed variables expanded", async () => {
    const box = sandbox();
    const { url, requests } = await server(OK, '{"systemMessage":"hi"}');
    box.write({ env: { ALLOWED: "yes", HIDDEN: "no" }, Stop: [{ harnesses: ["claude"], hooks: [{ type: "http", url, headers: { "X-Test": "$ALLOWED-${HIDDEN}" }, allowedEnvVars: ["ALLOWED"] }] }] });
    const response = await box.send("claude", { hook_event_name: "Stop" });
    expect(response.stdout).toBe('{"systemMessage":"hi"}\n');
    expect(requests[0]?.headers["x-test"]).toBe("yes-");
    expect(requests[0]?.body).toContain("Stop");
  });

  it.each([
    [SERVER_ERROR, "{}"],
    [OK, "not an object"],
  ])("treats status %i with body %j as a failure that can block", async (status, body) => {
    const box = sandbox();
    const { url } = await server(status, body);
    box.write({ PreToolUse: [{ harnesses: ["claude"], hooks: [{ type: "http", url, onFailure: "block" }] }] });
    expect((await box.send("claude", { hook_event_name: "PreToolUse" })).code).toBe(2);
  });
});

describe("caching", () => {
  function counting(cache: Record<string, unknown> | undefined, exit = 0) {
    const box = sandbox();
    const runs = box.path("runs");
    const command = box.command(`appendFileSync(${JSON.stringify(runs)}, "run\\n"); console.log("out"); process.exit(${String(exit)});`);
    box.write({ SessionStart: [group({ command, ...(cache === undefined ? {} : { cache }) })] });

    return {
      box,
      send: async (cwd = "/a") => box.send("claude", { hook_event_name: "SessionStart", cwd }),
      runs: () => (existsSync(runs) ? box.text("runs").trim().split("\n").length : 0),
    };
  }

  it("is silent on a hit and skips the command", async () => {
    const { send, runs } = counting({ ttl: 60 });
    expect((await send()).stdout).toBe("out\n");
    expect((await send()).stdout).toBe("");
    expect(runs()).toBe(1);
  });

  it("re-emits the stored output when told to replay", async () => {
    const { send, runs } = counting({ ttl: 60, replay: true });
    await send();
    expect((await send()).stdout).toBe("out\n");
    expect(runs()).toBe(1);
  });

  it("keys by directory", async () => {
    const { send, runs } = counting({ ttl: 60 });
    await send("/a");
    await send("/b");
    expect(runs()).toBe(2);
  });

  it("runs again once an entry expires, and prunes expired entries", async () => {
    const { box, send, runs } = counting({ ttl: 60 });
    const entries = () => readdirSync(box.cache).filter((name) => name.endsWith(".json"));
    const expire = () => {
      for (const name of entries()) writeFileSync(`${box.cache}/${name}`, JSON.stringify({ expires_at: 0, stdout: "", stderr: "" }));
    };
    await send("/a");
    expire();
    await send("/a");
    expect(runs()).toBe(2);
    expire();
    await send("/b");
    expect(entries()).toHaveLength(1);
  });

  it("does not store a failed run", async () => {
    const { send, runs } = counting({ ttl: 60 }, 1);
    await send();
    await send();
    expect(runs()).toBe(2);
  });

  it("always runs a handler without a cache", async () => {
    const { send, runs } = counting(undefined);
    await send();
    await send();
    expect(runs()).toBe(2);
  });

  it.each([
    ["a named file", (file: string) => file],
    ["a file up the directory chain", () => "{chain}/WATCHED.md"],
  ])("starts a new entry when %s changes", async (_name, pattern) => {
    const box = sandbox();
    const runs = box.path("runs");
    const watched = box.path("WATCHED.md");
    writeFileSync(watched, "one");
    const command = box.command(`appendFileSync(${JSON.stringify(runs)}, "run\\n");`);
    box.write({ SessionStart: [group({ command, cache: { ttl: 60, inputs: [pattern(watched.replaceAll("\\", "/"))] } })] });
    const send = async () => box.send("claude", { hook_event_name: "SessionStart", cwd: box.path("deeper/inner") });
    await send();
    await send();
    expect(box.text("runs")).toBe("run\n");
    writeFileSync(watched, "changed contents");
    await send();
    expect(box.text("runs")).toBe("run\nrun\n");
  });
});
