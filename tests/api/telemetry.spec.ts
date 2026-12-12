import { expect, test } from "@playwright/test";
import { API } from "./helpers";

// ADR 0025: request ids and the operational metrics on /cdc/metrics. Read-only.

test("a caller's x-request-id is echoed back", async ({ request }) => {
  const id = `api-test-${Date.now()}`;
  const res = await request.get("/health", { headers: { "x-request-id": id } });
  expect(res.status()).toBe(200);
  expect(res.headers()["x-request-id"]).toBe(id);
});

test("a request without an id gets a generated UUID", async ({ request }) => {
  const res = await request.get("/ready");
  expect(res.headers()["x-request-id"]).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/);
});

test("/cdc/metrics exposes the ADR 0025 families", async ({ request }) => {
  const res = await request.get(`${API}/metrics`);
  expect(res.status()).toBe(200);
  const text = await res.text();
  for (const family of [
    "cdc_build_info",
    "cdc_http_responses_total",
    "cdc_notifications_total",
    "cdc_auto_recover_attempts_total",
    "cdc_connectors_total",
  ]) {
    expect(text, family).toContain(`# TYPE ${family} `);
  }
  // The request that served this page was counted before it.
  const ok = /cdc_http_responses_total\{class="2xx"\} (\d+)/.exec(text);
  expect(Number(ok?.[1] ?? 0)).toBeGreaterThan(0);
});
