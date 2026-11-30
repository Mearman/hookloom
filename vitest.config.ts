import { defineConfig } from "vitest/config";

/* The end-to-end project installs the built package into real harnesses, so it needs a build first and gives each step minutes. */
const END_TO_END_TIMEOUT_MILLISECONDS = 600_000;

export default defineConfig({
  test: {
    projects: [
      { test: { name: "unit", include: ["src/**/*.unit.test.ts", "test/**/*.unit.test.ts"] } },
      { test: { name: "integration", include: ["src/**/*.integration.test.ts"] } },
      { test: { name: "e2e", include: ["test/e2e/**/*.e2e.test.ts"], testTimeout: END_TO_END_TIMEOUT_MILLISECONDS, hookTimeout: END_TO_END_TIMEOUT_MILLISECONDS, fileParallelism: false } },
    ],
  },
});
