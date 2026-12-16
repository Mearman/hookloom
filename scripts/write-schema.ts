/* Copies the Rust xtask-generated registry JSON Schema beside the bundles so dist/ and committed schemas/ stay byte-identical before N24. */
import { copyFileSync, mkdirSync } from "node:fs";

mkdirSync(new URL("../dist", import.meta.url), { recursive: true });
copyFileSync(
  new URL("../schemas/registry.schema.json", import.meta.url),
  new URL("../dist/registry.schema.json", import.meta.url),
);
