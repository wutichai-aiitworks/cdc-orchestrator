import { existsSync, readFileSync } from "node:fs";
import { defineConfig } from "@playwright/test";

const baseURL = process.env.ORCH_TEST_BASE_URL ?? "http://localhost:9788";

// ORCH_TEST_TOKEN wins; otherwise use the local dev stack's API token secret (ADR 0023),
// so `npm run test:api` works against docker/dev without exporting anything.
const devTokenFile = "docker/dev/secrets/dev/orch_api_token";
const token =
  process.env.ORCH_TEST_TOKEN?.trim() ||
  (existsSync(devTokenFile) ? readFileSync(devTokenFile, "utf8").trim() : "");

export default defineConfig({
  testDir: "./tests/api",
  timeout: 60_000,
  expect: {
    timeout: 10_000,
  },
  use: {
    baseURL,
    extraHTTPHeaders: token ? { Authorization: `Bearer ${token}` } : {},
  },
  reporter: [["list"], ["html", { open: "never" }]],
});
