// Error banners (cdc-native-ui/utils/apiError.ts): plain words shown, technical detail folded.
import test from "node:test"
import assert from "node:assert/strict"

import { DETAIL_SEPARATOR, formatApiError, splitErrorMessage } from "../../cdc-native-ui/utils/apiError.ts"

test("a formatted error splits back into summary and detail", () => {
  const msg = formatApiError({ statusCode: 503, data: { message: "Service unavailable" } }, "Failed to load")
  assert.ok(msg.includes(DETAIL_SEPARATOR))
  const { summary, detail } = splitErrorMessage(msg)
  assert.equal(summary.startsWith("The orchestrator is offline or restarting."), true)
  assert.equal(detail, "[503] Service unavailable")
})

test("an orchestrator diagnosis keeps its fix in the summary", () => {
  const err = {
    statusCode: 502,
    data: { message: "connect failed", diagnosis: { area_label: "Source database", title: "wal_level is not logical", fix: "Set wal_level=logical and restart." } },
  }
  const { summary, detail } = splitErrorMessage(formatApiError(err, "x"))
  assert.equal(summary, "Source database: wal_level is not logical. Set wal_level=logical and restart.")
  assert.equal(detail, "[502] connect failed")
})

test("a plain message stays whole", () => {
  assert.deepEqual(splitErrorMessage("  Name is required "), { summary: "Name is required", detail: "" })
  const validation = formatApiError({ statusCode: 400, data: { message: "Name is required" } }, "x")
  assert.deepEqual(splitErrorMessage(validation), { summary: "[400] Name is required", detail: "" })
})
