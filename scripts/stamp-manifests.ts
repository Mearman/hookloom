/* Writes each harness's plugin manifest from its template, carrying the package version, which is how every harness notices an update. */
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = new URL("../", import.meta.url);

function read(path: string): object {
  const value: unknown = JSON.parse(readFileSync(new URL(path, root), "utf8"));
  if (typeof value !== "object" || value === null) throw new TypeError(`${path} is not an object`);

  return value;
}

const manifest = read("package.json");
if (!("version" in manifest) || typeof manifest.version !== "string") throw new TypeError("package.json has no version");

for (const harness of ["claude", "codex", "antigravity"]) {
  const target = new URL(`.${harness}-plugin/plugin.json`, root);
  mkdirSync(dirname(fileURLToPath(target)), { recursive: true });
  writeFileSync(target, `${JSON.stringify({ ...read(`plugin/${harness}.json`), version: manifest.version }, null, 2)}\n`);
}
