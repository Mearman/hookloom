/* Writes the registry's JSON Schema beside the bundles, from the same definition the dispatcher validates with, for editors to read. */
import { writeFileSync } from "node:fs";
import { z } from "zod";
import { registryDocument } from "../src/registry/schema.ts";

writeFileSync(new URL("../dist/registry.schema.json", import.meta.url), `${JSON.stringify(z.toJSONSchema(registryDocument, { io: "input" }), null, 2)}\n`);
