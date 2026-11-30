/**
 * Asks Codex which hooks it would run, through the protocol its app server speaks on standard input and output.
 */
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { z } from "zod";
import type { Environment } from "../paths.ts";

const RESPONSE_TIMEOUT_MILLISECONDS = 60_000;

const hook = z.object({ pluginId: z.string().nullish(), eventName: z.string(), enabled: z.boolean(), trustStatus: z.string() });
const response = z.object({ data: z.array(z.object({ hooks: z.array(hook) })) });
const message = z.object({ id: z.number(), result: z.unknown().optional(), error: z.unknown().optional(), method: z.string().optional() });

export type CodexHook = z.infer<typeof hook>;

/**
 * The hooks Codex lists for a working directory.
 * @throws when the app server does not answer.
 */
export async function listHooks(program: { readonly command: string; readonly args: readonly string[] }, cwd: string, env: Environment): Promise<readonly CodexHook[]> {
  const server = spawn(program.command, [...program.args, "app-server"], { cwd, env, stdio: ["pipe", "pipe", "ignore"], shell: process.platform === "win32" && /\.(?:cmd|bat)$/iu.test(program.command) });
  const lines = createInterface({ input: server.stdout });
  const send = (body: Record<string, unknown>): void => {
    server.stdin.write(`${JSON.stringify(body)}\n`);
  };
  try {
    return await new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        reject(new Error("Codex's app server did not answer"));
      }, RESPONSE_TIMEOUT_MILLISECONDS);
      const fail = (error: Error): void => {
        clearTimeout(timer);
        reject(error);
      };
      server.once("error", fail);
      server.once("exit", () => {
        fail(new Error("Codex's app server exited before answering"));
      });
      server.stdin.once("error", fail);
      const initialise = 1;
      const list = 2;
      lines.on("line", (line) => {
        const reply = message.safeParse(JSON.parse(line));
        if (!reply.success || reply.data.method !== undefined) return;
        if (reply.data.error !== undefined) {
          fail(new Error(`Codex refused the request: ${JSON.stringify(reply.data.error)}`));
        } else if (reply.data.id === initialise) {
          send({ method: "initialized" });
          send({ id: list, method: "hooks/list", params: { cwds: [cwd] } });
        } else if (reply.data.id === list) {
          clearTimeout(timer);
          resolve(response.parse(reply.data.result).data.flatMap((entry) => entry.hooks));
        }
      });
      send({ id: initialise, method: "initialize", params: { clientInfo: { name: "hookloom", version: "1" } } });
    });
  } finally {
    server.removeAllListeners("exit");
    server.kill();
    lines.close();
  }
}
