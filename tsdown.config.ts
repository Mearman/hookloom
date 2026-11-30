import { readFileSync } from "node:fs";
import { defineConfig } from "tsdown";
import { examples } from "./src/examples/catalogue.ts";

const manifest: unknown = JSON.parse(readFileSync(new URL("package.json", import.meta.url), "utf8"));
const version = typeof manifest === "object" && manifest !== null && "version" in manifest ? manifest.version : undefined;

export default defineConfig({
  entry: { dispatcher: "src/dispatcher.ts", cli: "src/cli.ts", ...Object.fromEntries(examples.map(({ name }) => [`examples/${name}`, `src/examples/bin/${name}.ts`])) },
  format: ["esm"],
  platform: "node",
  target: "node22",
  dts: false,
  clean: true,
  /* The package declares no runtime dependencies, so everything it imports is bundled. */
  deps: { alwaysBundle: [/^(?!node:)/u] },
  define: { HOOKLOOM_VERSION: JSON.stringify(version) },
});
