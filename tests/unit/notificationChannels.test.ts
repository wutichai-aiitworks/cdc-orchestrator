// Alerts page channel form → API payload (cdc-native-ui/utils/notificationChannels.ts), ADR 0015.
import test from "node:test"
import assert from "node:assert/strict"

import {
  REDACTED,
  CONDITIONS,
  channelPayload,
  conditionInputs,
  conditionMeta,
  conditionValuePayload,
  describeConditionValue,
  emptyChannel,
  splitRecipients,
} from "../../cdc-native-ui/utils/notificationChannels.ts"

test("only the chosen type's settings and secrets are sent", () => {
  const form = { ...emptyChannel("line"), name: " Ops LINE ", settings: { lineTo: " Uabc ", url: "https://x", smtpHost: "h" }, secrets: { channelAccessToken: "tok", webhookUrl: "leftover" } }
  const body = channelPayload(form)
  assert.equal(body.name, "Ops LINE")
  assert.deepEqual(body.settings, { lineTo: "Uabc" })
  assert.deepEqual(body.secrets, { channelAccessToken: "tok" })
})

test("a blank secret keeps the stored one, a cleared one is sent empty, a new one replaces it", () => {
  const form = { ...emptyChannel("email"), id: "c1", name: "Mail", settings: { smtpHost: "smtp.x", from: "a@x.com" }, secrets: { smtpPassword: "" } }
  assert.deepEqual(channelPayload(form, { storedSecrets: ["smtpPassword"] }).secrets, { smtpPassword: REDACTED })
  assert.deepEqual(channelPayload(form, { storedSecrets: ["smtpPassword"], clearSecrets: ["smtpPassword"] }).secrets, { smtpPassword: "" })
  assert.deepEqual(channelPayload({ ...form, secrets: { smtpPassword: "new" } }, { storedSecrets: ["smtpPassword"] }).secrets, { smtpPassword: "new" })
  assert.deepEqual(channelPayload(form).secrets, {}, "new channel with a blank secret sends nothing")
})

test("email recipients come from the text box; port blank means the default for the security mode", () => {
  const form = { ...emptyChannel("email"), name: "Mail", settings: { smtpHost: "smtp.x", from: "a@x.com", smtpSecurity: "tls" as const, smtpPort: null } }
  const body = channelPayload(form, { recipients: "ops@x.com; dba@x.com\n\n oncall@x.com " })
  assert.deepEqual(body.settings.to, ["ops@x.com", "dba@x.com", "oncall@x.com"])
  assert.equal(body.settings.smtpPort, null)
  assert.equal(body.settings.smtpSecurity, "tls")
  assert.deepEqual(splitRecipients(""), [])
})

test("conditions: the legacy paused spelling maps to connector_paused; unknown ones still render", () => {
  assert.equal(conditionMeta("connector_paused_N_min").value, "connector_paused")
  assert.equal(conditionMeta("dlq_growth").subject, "topic")
  assert.equal(conditionMeta("something_new").label, "something_new")
})

test("conditions: slot and tunnel rules take their own inputs (ADR 0024)", () => {
  assert.equal(conditionMeta("slot_lag_above").params, "slot_size")
  assert.equal(conditionMeta("slot_wal_at_risk").params, undefined)
  assert.equal(conditionMeta("tunnel_down").subject, "tunnel")
  for (const c of ["slot_lag_above", "slot_wal_at_risk", "tunnel_down"]) {
    assert.ok(CONDITIONS.some((m) => m.value === c), c)
  }
})

test("conditionValue payload per condition kind", () => {
  const i = { minutes: 15, seconds: 30, forMinutes: 4, gb: 2.5 }
  assert.deepEqual(conditionValuePayload("connector_failed_for", i), { minutes: 15 })
  assert.deepEqual(conditionValuePayload("latency_above", i), { seconds: 30, forMinutes: 4 })
  assert.deepEqual(conditionValuePayload("slot_lag_above", i), { gb: 2.5, forMinutes: 4 })
  assert.deepEqual(conditionValuePayload("tunnel_down", i), { forMinutes: 4 })
  assert.equal(conditionValuePayload("slot_wal_at_risk", i), null)
  assert.equal(conditionValuePayload("connector_failed", i), null)
  // Bad input never produces a threshold that alerts on everything.
  assert.deepEqual(conditionValuePayload("slot_lag_above", { ...i, gb: -1, forMinutes: -3 }), { gb: 5, forMinutes: 0 })
})

test("form defaults follow the orchestrator's defaults and stored values", () => {
  assert.equal(conditionInputs("tunnel_down").forMinutes, 3)
  assert.equal(conditionInputs("latency_above").forMinutes, 5)
  assert.equal(conditionInputs("slot_lag_above").forMinutes, 0)
  assert.equal(conditionInputs("slot_lag_above").gb, 5)
  assert.equal(conditionInputs("slot_lag_above", { gb: 20, forMinutes: 0 }).gb, 20)
  assert.equal(conditionInputs("tunnel_down", { forMinutes: 0 }).forMinutes, 0)
})

test("rules table text per condition", () => {
  assert.equal(describeConditionValue("slot_lag_above", { gb: 10 }), "10 GB")
  assert.equal(describeConditionValue("slot_lag_above", { gb: 10, forMinutes: 15 }), "10 GB for 15 min")
  assert.equal(describeConditionValue("tunnel_down", null), "3 min")
  assert.equal(describeConditionValue("tunnel_down", { forMinutes: 0 }), "at once")
  assert.equal(describeConditionValue("latency_above", null), "60 s for 5 min")
  assert.equal(describeConditionValue("connector_failed_for", null), "10 min")
  assert.equal(describeConditionValue("slot_wal_at_risk", null), "")
})
