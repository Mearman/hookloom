import js from "@eslint/js";
import exadev from "@exadev/eslint-config";
import { defineConfig } from "eslint/config";

export default defineConfig(
  { ignores: ["dist", "coverage", "node_modules", "rust/target", "CHANGELOG.md"] },
  { languageOptions: { parserOptions: { project: ["./tsconfig.json"], tsconfigRootDir: import.meta.dirname } } },
  { ...js.configs.recommended, files: ["**/*.{ts,mts,cts,js,mjs,cjs}"] },
  ...exadev,
);
