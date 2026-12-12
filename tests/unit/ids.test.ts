import { test } from "node:test"
import assert from "node:assert/strict"
import { domId, randomId } from "../../cdc-native-ui/utils/ids.ts"

const UUID_V4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/

test("randomId returns an RFC 4122 version 4 UUID", () => {
  for (let i = 0; i < 200; i++) assert.match(randomId(), UUID_V4)
})

test("randomId does not repeat", () => {
  const seen = new Set(Array.from({ length: 1000 }, () => randomId()))
  assert.equal(seen.size, 1000)
})

test("randomId works where crypto.randomUUID is missing (plain-HTTP origin)", () => {
  const original = globalThis.crypto.randomUUID
  Object.defineProperty(globalThis.crypto, "randomUUID", { value: undefined, configurable: true })
  try {
    assert.match(randomId(), UUID_V4)
  } finally {
    Object.defineProperty(globalThis.crypto, "randomUUID", { value: original, configurable: true })
  }
})

test("domId keeps the prefix and adds 8 hex chars", () => {
  assert.match(domId("combo"), /^combo-[0-9a-f]{8}$/)
})
