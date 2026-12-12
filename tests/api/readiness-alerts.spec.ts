import { expect, test } from "@playwright/test";
import { API, RUN_PREFIX, expectStatus, json } from "./helpers";

// ADR 0024: GET /ready, and the polled alert conditions (slot_lag_above, slot_wal_at_risk,
// tunnel_down). Rules created here are disabled and point at an unroutable webhook, so they
// can never send anything; each is deleted again.

test("GET /ready reports every check and matches its status code", async ({ request }) => {
  const res = await request.get("/ready");
  expect([200, 503]).toContain(res.status());
  const body = await json(res);
  expect(body.service).toBe("hyper-cdc-orchestrator");
  expect(body.status).toBe(res.status() === 200 ? "ready" : "not_ready");
  for (const name of ["persistence", "kafka_connect", "watcher"]) {
    expect(["ok", "fail"], name).toContain(body.checks[name]?.status);
    expect(typeof body.checks[name].detail).toBe("string");
  }
  const allOk = Object.values(body.checks).every((c: any) => c.status === "ok");
  expect(allOk).toBe(res.status() === 200);
});

test("GET /ready needs no API key and leaks no URLs", async ({ playwright }) => {
  const anon = await playwright.request.newContext({ baseURL: process.env.ORCH_TEST_BASE_URL ?? "http://localhost:9788" });
  const res = await anon.get("/ready");
  expect([200, 503]).toContain(res.status());
  expect(await res.text()).not.toMatch(/https?:\/\//);
  await anon.dispose();
});

for (const [condition, conditionValue] of [
  ["slot_lag_above", { gb: 2.5, forMinutes: 0 }],
  ["slot_wal_at_risk", null],
  ["tunnel_down", { forMinutes: 3 }],
] as const) {
  test(`alert rule condition ${condition} is accepted and keeps its value (ADR 0024)`, async ({ request }) => {
    const id = `${RUN_PREFIX}-${condition}`;
    const create = await request.post(`${API}/notifications/rules`, {
      data: {
        id,
        name: id,
        conditionType: condition,
        conditionValue,
        connectorFilter: `${RUN_PREFIX}-*`,
        channels: [],
        webhookUrl: "http://127.0.0.1:9/never",
        enabled: false,
      },
    });
    try {
      await expectStatus(create, 200);
      const got = await json(await request.get(`${API}/notifications/rules/${id}`));
      expect(got.conditionType).toBe(condition);
      expect(got.conditionValue ?? null).toEqual(conditionValue);
    } finally {
      await request.delete(`${API}/notifications/rules/${id}`);
    }
  });
}

test("an unknown alert condition is refused with the list of known ones", async ({ request }) => {
  const res = await request.post(`${API}/notifications/rules`, {
    data: {
      id: `${RUN_PREFIX}-bad`,
      name: `${RUN_PREFIX}-bad`,
      conditionType: "slot_lag_sideways",
      connectorFilter: "*",
      channels: [],
      webhookUrl: "http://127.0.0.1:9/never",
      enabled: false,
    },
  });
  await expectStatus(res, 400);
  expect(JSON.stringify(await json(res))).toContain("tunnel_down");
});
