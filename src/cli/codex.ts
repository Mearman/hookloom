/**
 * Asks Codex which hooks it would run, through the protocol its app server speaks on standard input and output.
 */
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { z } from "zod";
import type { Environment } from "../paths.ts";
import { followInterrupts, stopTree } from "../process-tree.ts";

const RESPONSE_TIMEOUT_MILLISECONDS = 60_000;

const hook = z.object({ key: z.string(), currentHash: z.string(), pluginId: z.string().nullish(), eventName: z.string(), enabled: z.boolean(), trustStatus: z.string() });
const response = z.object({ data: z.array(z.object({ hooks: z.array(hook) })) });
const message = z.object({ id: z.number(), result: z.unknown().optional(), error: z.unknown().optional(), method: z.string().optional() });

export type CodexHook = z.infer<typeof hook>;

export type Request = (method: string, params: Record<string, unknown>) => Promise<unknown>;

export interface Program {
  readonly command: string;
  readonly args: readonly string[];
}

const INITIALISE_ID = 1;

/**
 * Starts Codex's app server, hands `use` a way to send it requests, and stops it afterwards.
 * @throws when the server exits, refuses a request or does not answer.
 */
export async function withAppServer<T>(program: Program, cwd: string, env: Environment, use: (request: Request) => Promise<T>): Promise<T> {
  const server = spawn(program.command, [...program.args, "app-server"], { cwd, env, stdio: ["pipe", "pipe", "ignore"], shell: process.platform === "win32" && /\.(?:cmd|bat)$/iu.test(program.command), detached: process.platform !== "win32" });
  const release = followInterrupts(server);
  const lines = createInterface({ input: server.stdout });
  const waiting = new Map<number, { resolve: (value: unknown) => void; reject: (error: Error) => void }>();
  const failAll = (error: Error): void => {
    for (const request of waiting.values()) request.reject(error);
    waiting.clear();
  };
  server.once("error", failAll);
  server.once("exit", () => {
    failAll(new Error("Codex's app server exited before answering"));
  });
  server.stdin.on("error", failAll);
  lines.on("line", (line) => {
    const reply = message.safeParse(JSON.parse(line));
    if (!reply.success || reply.data.method !== undefined) return;
    const request = waiting.get(reply.data.id);
    waiting.delete(reply.data.id);
    if (reply.data.error === undefined) request?.resolve(reply.data.result);
    else request?.reject(new Error(`Codex refused the request: ${JSON.stringify(reply.data.error)}`));
  });
  const send = (body: Record<string, unknown>): void => {
    server.stdin.write(`${JSON.stringify(body)}\n`);
  };
  let sent = INITIALISE_ID;
  const ask = async (id: number, method: string, params: Record<string, unknown>): Promise<unknown> => {
    let timer: NodeJS.Timeout | undefined;
    try {
      return await new Promise((resolve, reject) => {
        timer = setTimeout(() => {
          reject(new Error("Codex's app server did not answer"));
        }, RESPONSE_TIMEOUT_MILLISECONDS);
        waiting.set(id, { resolve, reject });
        send({ id, method, params });
      });
    } finally {
      clearTimeout(timer);
    }
  };
  try {
    await ask(INITIALISE_ID, "initialize", { clientInfo: { name: "hookloom", version: "1" } });
    send({ method: "initialized" });

    return await use(async (method, params) => {
      sent += 1;

      return ask(sent, method, params);
    });
  } finally {
    server.removeAllListeners("exit");
    release();
    /* The program may be a launcher that starts the server as a process of its own. */
    if (server.pid !== undefined) stopTree(server.pid);
    lines.close();
  }
}

/**
 * The hooks Codex lists for a working directory.
 * @throws when the app server does not answer.
 */
export async function listHooks(program: Program, cwd: string, env: Environment): Promise<readonly CodexHook[]> {
  return withAppServer(program, cwd, env, async (request) => response.parse(await request("hooks/list", { cwds: [cwd] })).data.flatMap((entry) => entry.hooks));
}
