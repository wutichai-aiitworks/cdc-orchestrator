// Pure parts of the UI regression walk (scripts/ui-walk): choosing pipelines, normalising what the
// page shows, and comparing two runs. No browser, no I/O — unit-tested in tests/unit/uiWalk.test.ts.

/** Names the walk gives the drafts it creates; never picked for editing, and safe to clean up. */
export const DRAFT_PREFIX = "ui-walk-"

/**
 * Digits become `#` (counts, sizes, versions, times) and whitespace collapses, so two runs on the
 * same data compare equal while every word, label and control still counts.
 */
export const normalize = (s) => String(s ?? "").replace(/\d+/g, "#").replace(/\s+/g, " ").trim()

/** True for a URL whose host is this machine — the only place the walk is allowed to write. */
export const isLoopback = (url) => {
  try {
    const { hostname } = new URL(url)
    return hostname === "127.0.0.1" || hostname === "localhost" || hostname === "[::1]" || hostname === "::1"
  } catch {
    return false
  }
}

const sourceTypeOf = (p) => String(p?.source?.source_type || p?.source?.type || "unknown").toLowerCase()

/**
 * Which pipelines to open in the wizard.
 * - `requested` (names) wins; unknown names are reported, not guessed.
 * - Otherwise, sorted by name: the first draft, then the first non-draft of each source type, up
 *   to `max`. The same data always gives the same choice, so two runs compare like for like.
 */
export function pickPipelines(profiles, requested = [], max = 3) {
  const list = (profiles ?? []).filter((p) => p?.name && !p.name.startsWith(DRAFT_PREFIX))
  if (requested.length) {
    const found = requested.map((n) => list.find((p) => p.name === n)).filter(Boolean)
    const missing = requested.filter((n) => !list.some((p) => p.name === n))
    return { picked: found, missing }
  }
  const sorted = [...list].sort((a, b) => a.name.localeCompare(b.name))
  const picked = []
  const draft = sorted.find((p) => p.status === "draft")
  if (draft) picked.push(draft)
  const seenTypes = new Set()
  for (const p of sorted) {
    if (picked.length >= max) break
    if (p.status === "draft" || seenTypes.has(sourceTypeOf(p))) continue
    seenTypes.add(sourceTypeOf(p))
    picked.push(p)
  }
  return { picked: picked.slice(0, max), missing: [] }
}

/** Line-level diff of two string lists (LCS); returns only the changes, in order. */
export function diffLines(a, b) {
  const n = a.length, m = b.length
  const dp = Array.from({ length: n + 1 }, () => new Array(m + 1).fill(0))
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--) dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1])
  const out = []
  let i = 0, j = 0
  while (i < n && j < m) {
    if (a[i] === b[j]) { i++; j++ }
    else if (dp[i + 1][j] >= dp[i][j + 1]) out.push(`- ${a[i++]}`)
    else out.push(`+ ${b[j++]}`)
  }
  while (i < n) out.push(`- ${a[i++]}`)
  while (j < m) out.push(`+ ${b[j++]}`)
  return out
}

/** Where two texts first differ, with some context either side. */
export function firstTextDifference(a, b, context = 60) {
  if (a === b) return null
  let i = 0
  while (i < a.length && i < b.length && a[i] === b[i]) i++
  let ea = a.length, eb = b.length
  while (ea > i && eb > i && a[ea - 1] === b[eb - 1]) { ea--; eb-- }
  const from = Math.max(0, i - context)
  return { before: a.slice(from, ea + context), after: b.slice(from, eb + context) }
}

/**
 * Compares two runs ({ snaps: { label: { text, controls } }, errors: [] }).
 * `same` is true only when both have the same snapshots, identical content and no errors.
 */
export function compareRuns(base, next) {
  const a = base?.snaps ?? {}, b = next?.snaps ?? {}
  const onlyBase = Object.keys(a).filter((k) => !(k in b))
  const onlyNext = Object.keys(b).filter((k) => !(k in a))
  const changed = []
  let identical = 0
  for (const k of Object.keys(a)) {
    if (!(k in b)) continue
    const text = firstTextDifference(a[k].text ?? "", b[k].text ?? "")
    const controls = diffLines(a[k].controls ?? [], b[k].controls ?? [])
    if (!text && !controls.length) identical++
    else changed.push({ label: k, text, controls })
  }
  const errors = { base: base?.errors ?? [], next: next?.errors ?? [] }
  const same = !onlyBase.length && !onlyNext.length && !changed.length && !errors.base.length && !errors.next.length
  return { same, identical, total: Object.keys(a).length, onlyBase, onlyNext, changed, errors }
}

/** Human-readable report of compareRuns(). */
export function formatComparison(r, maxControlLines = 20) {
  const out = []
  if (r.errors.base.length) out.push(`Errors in base run:\n  ${r.errors.base.join("\n  ")}`)
  if (r.errors.next.length) out.push(`Errors in new run:\n  ${r.errors.next.join("\n  ")}`)
  if (r.onlyBase.length) out.push(`Only in base: ${r.onlyBase.join(", ")}`)
  if (r.onlyNext.length) out.push(`Only in new: ${r.onlyNext.join(", ")}`)
  for (const c of r.changed) {
    out.push(`== ${c.label}`)
    if (c.text) out.push(`  text before: …${c.text.before}…`, `  text after:  …${c.text.after}…`)
    for (const l of c.controls.slice(0, maxControlLines)) out.push(`  control ${l}`)
    if (c.controls.length > maxControlLines) out.push(`  … ${c.controls.length - maxControlLines} more control changes`)
  }
  out.push(`${r.identical}/${r.total} snapshots identical — ${r.same ? "SAME" : "DIFFERENT"}`)
  return out.join("\n")
}
