/**
 * What the end-to-end tests stand on: the built package packed at chosen versions, a package registry serving it, a stand-in model endpoint and a throwaway user.
 */
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { type Server, createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { isRecord } from "../../src/dispatch/payload.ts";

export const repository = fileURLToPath(new URL("../../", import.meta.url));
export const windows = process.platform === "win32";

const COMMAND_TIMEOUT_MILLISECONDS = 180_000;
const OK = 200;
const NOT_FOUND = 404;
const BAD_REQUEST = 400;
const MILLISECONDS_PER_DAY = 86_400_000;

export interface Finished {
  readonly code: number;
  readonly output: string;
}

export interface RunOptions {
  readonly env: NodeJS.ProcessEnv;
  readonly cwd: string;
  readonly input?: string;
  /** Windows only: pass the arguments to the process exactly as written. */
  readonly verbatim?: boolean;
}

/** Runs a program to completion, returning its status and combined output whether or not it succeeded. */
export async function run(program: string, args: readonly string[], options: RunOptions): Promise<Finished> {
  return new Promise((resolve) => {
    const child = execFile(program, [...args], { env: options.env, cwd: options.cwd, timeout: COMMAND_TIMEOUT_MILLISECONDS, shell: windows && program.endsWith(".cmd"), windowsVerbatimArguments: options.verbatim === true }, (error, stdout, stderr) => {
      const code = error === null ? 0 : typeof error.code === "number" ? error.code : 1;
      resolve({ code, output: `${stdout}${stderr}` });
    });
    /* A program that exits without reading its input closes the pipe, which its status already reports. */
    child.stdin?.once("error", () => undefined);
    child.stdin?.end(options.input ?? "");
  });
}

export function temporaryDirectory(): string {
  return mkdtempSync(join(tmpdir(), "hookloom-e2e-"));
}

export function remove(directory: string): void {
  rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}

function readJson(path: string): Record<string, unknown> {
  const value: unknown = JSON.parse(readFileSync(path, "utf8"));
  if (!isRecord(value)) throw new TypeError(`${path} is not an object`);

  return value;
}

/* Fields of the repository's manifest that would make packing a staged copy run tooling the copy lacks. */
const SOURCE_ONLY: ReadonlySet<string> = new Set(["scripts", "devDependencies", "packageManager"]);

export interface Tarball {
  readonly version: string;
  readonly data: Buffer;
}

/** Packs the built package as if it had been released at `version`. */
export async function pack(version: string, directory: string): Promise<Tarball> {
  const staged = join(directory, `package-${version}`);
  mkdirSync(staged, { recursive: true });
  for (const folder of ["dist", "hooks", "launcher", ".antigravity-plugin", ".claude-plugin", ".codex-plugin"]) cpSync(join(repository, folder), join(staged, folder), { recursive: true });
  rmSync(join(staged, ".claude-plugin", "marketplace.json"));
  for (const file of ["LICENSE", "README.md", "hooks.json"]) copyFileSync(join(repository, file), join(staged, file));
  for (const file of ["package.json", ".antigravity-plugin/plugin.json", ".claude-plugin/plugin.json", ".codex-plugin/plugin.json"]) {
    const source = file === "package.json" ? join(repository, file) : join(staged, file);
    const manifest = Object.fromEntries(Object.entries(readJson(source)).filter(([key]) => !SOURCE_ONLY.has(key)));
    writeFileSync(join(staged, file), JSON.stringify({ ...manifest, version }));
  }
  const packed = await run(windows ? "npm.cmd" : "npm", ["pack", "--silent"], { env: process.env, cwd: staged });
  if (packed.code !== 0) throw new Error(packed.output);

  return { version, data: readFileSync(join(staged, `hookloom-${version}.tgz`)) };
}

async function listen(server: Server): Promise<string> {
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  if (address === null || typeof address === "string") throw new Error("the server has no port");

  return `http://127.0.0.1:${String(address.port)}`;
}

export interface PackageRegistry {
  readonly url: string;
  /** Adds a version that appears to have been published this many days ago, and points `latest` at it. */
  readonly publish: (tarball: Tarball, daysAgo: number) => void;
  readonly clear: () => void;
  readonly close: () => void;
}

export async function packageRegistry(): Promise<PackageRegistry> {
  const published = new Map<string, { readonly tarball: Tarball; readonly time: string }>();
  let latest = "";
  let url = "";
  const server = createServer((request, response) => {
    const path = (request.url ?? "").split("?")[0] ?? "";
    const wanted = /^\/hookloom\/-\/hookloom-(.+)\.tgz$/u.exec(path)?.[1];
    const file = wanted === undefined ? undefined : published.get(wanted);
    if (file !== undefined) {
      response.writeHead(OK).end(file.tarball.data);
    } else if (path === "/hookloom") {
      const versions = Object.fromEntries(
        [...published].map(([version, { tarball }]) => [
          version,
          { name: "hookloom", version, dist: { tarball: `${url}/hookloom/-/hookloom-${version}.tgz`, shasum: createHash("sha1").update(tarball.data).digest("hex"), integrity: `sha512-${createHash("sha512").update(tarball.data).digest("base64")}` } },
        ]),
      );
      const time = Object.fromEntries([...published].map(([version, entry]) => [version, entry.time]));
      response.writeHead(OK, { "content-type": "application/json" }).end(JSON.stringify({ name: "hookloom", "dist-tags": { latest }, versions, time: { ...time, modified: time[latest], created: Object.values(time)[0] } }));
    } else {
      response.writeHead(NOT_FOUND).end("{}");
    }
  });
  url = await listen(server);

  return {
    url,
    publish: (tarball, daysAgo) => {
      published.set(tarball.version, { tarball, time: new Date(Date.now() - daysAgo * MILLISECONDS_PER_DAY).toISOString() });
      latest = tarball.version;
    },
    clear: () => {
      published.clear();
    },
    close: () => {
      server.close();
    },
  };
}

/** A model endpoint that refuses every request and counts those that carried a prompt. */
export async function modelEndpoint(): Promise<{ readonly url: string; readonly prompts: () => number; readonly close: () => void }> {
  let prompts = 0;
  const server = createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on("data", (chunk: Buffer) => {
      chunks.push(chunk);
    });
    request.on("end", () => {
      if (request.method === "POST" && Buffer.concat(chunks).includes("hookloom-e2e-prompt")) prompts += 1;
      response.writeHead(BAD_REQUEST, { "content-type": "application/json" }).end('{"type":"error","error":{"type":"invalid_request_error","message":"stand-in"}}');
    });
  });
  const url = await listen(server);

  return {
    url,
    prompts: () => prompts,
    close: () => {
      server.closeAllConnections();
      server.close();
    },
  };
}

export interface User {
  readonly home: string;
  readonly work: string;
  readonly env: NodeJS.ProcessEnv;
  /** The file a blocking hook writes when it runs. */
  readonly marker: string;
}

/* Settings of the machine running the tests that would reach into the throwaway user. */
const INHERITED = /^(npm_|pnpm_|CLAUDE|ANTHROPIC|CODEX|OPENAI|XDG_|HOOKLOOM|ANTIGRAVITY|GEMINI)/iu;

/** A user with an empty home whose package registry is `registry`, and whose hookloom registry blocks every prompt. */
export function user(root: string, name: string, registry: string, extra: NodeJS.ProcessEnv = {}): User {
  const home = join(root, name);
  const work = join(home, "work");
  const roaming = join(home, "AppData", "Roaming");
  const local = join(home, "AppData", "Local");
  const configuration = windows ? join(roaming, "hookloom") : join(home, ".config", "hookloom");
  for (const directory of [work, roaming, local, configuration, join(home, "claude"), join(home, "codex")]) mkdirSync(directory, { recursive: true });
  const marker = join(home, "hook-ran");
  const script = join(home, "block.mjs");
  writeFileSync(script, `import { writeFileSync } from "node:fs";\nwriteFileSync(${JSON.stringify(marker)}, "ran");\nprocess.stderr.write("blocked by the test hook\\n");\nprocess.exit(2);\n`);
  /* The registry hook is itself run by a shell that may have no Node on its PATH, as any native hook would be, so it names Node outright where a path needs no quoting rules of its own. */
  const program = windows ? "node" : JSON.stringify(process.execPath);
  /* Codex runs a hook through PowerShell on Windows, which reports any failure as 1 unless the command passes the status on; the other shells read the suffix as a plain exit. */
  const suffix = windows ? " ; exit $LASTEXITCODE" : "";
  writeFileSync(join(configuration, "registry.json"), JSON.stringify({ UserPromptSubmit: [{ harnesses: ["claude", "codex"], command: `${program} ${JSON.stringify(script.replaceAll("\\", "/"))}${suffix}` }] }));
  const inherited = Object.fromEntries(Object.entries(process.env).filter(([key]) => !INHERITED.test(key)));

  return {
    home,
    work,
    marker,
    env: { ...inherited, HOME: home, USERPROFILE: home, APPDATA: roaming, LOCALAPPDATA: local, CLAUDE_CONFIG_DIR: join(home, "claude"), CODEX_HOME: join(home, "codex"), npm_config_registry: registry, npm_config_cache: join(home, "npm-cache"), DISABLE_AUTOUPDATER: "1", ...extra },
  };
}

/** A local marketplace holding the repository's own marketplace file. */
export function marketplace(root: string): string {
  const directory = join(root, "marketplace");
  mkdirSync(join(directory, ".claude-plugin"), { recursive: true });
  copyFileSync(join(repository, ".claude-plugin", "marketplace.json"), join(directory, ".claude-plugin", "marketplace.json"));

  return directory;
}

export function hookRan(someone: User): boolean {
  return existsSync(someone.marker);
}

export function forget(someone: User): void {
  rmSync(someone.marker, { force: true });
}
