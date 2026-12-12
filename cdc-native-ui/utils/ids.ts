// Ids for the browser. crypto.randomUUID() exists only in secure contexts (HTTPS or localhost):
// opened over plain HTTP from another machine (CDC_NATIVE_UI_BIND=0.0.0.0) it is undefined, and
// every caller threw. crypto.getRandomValues() works in any context.

/** Random RFC 4122 version-4 UUID, e.g. for a new alert rule or processing pipeline id. */
export function randomId(): string {
  const b = new Uint8Array(16)
  globalThis.crypto.getRandomValues(b)
  b[6] = (b[6] & 0x0f) | 0x40 // version 4
  b[8] = (b[8] & 0x3f) | 0x80 // variant 10
  const h = Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("")
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

/** Short random id for DOM ids and list keys (`prefix-xxxxxxxx`); unique enough within a page. */
export function domId(prefix: string): string {
  return `${prefix}-${randomId().slice(0, 8)}`
}
