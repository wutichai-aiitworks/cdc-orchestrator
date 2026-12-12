// UI regression walk (scripts/ui-walk/lib.mjs): pipeline choice, normalising, comparing runs.
import test from "node:test"
import assert from "node:assert/strict"

// @ts-expect-error — plain .mjs module without type declarations
import { DRAFT_PREFIX, compareRuns, diffLines, firstTextDifference, formatComparison, isLoopback, normalize, pickPipelines } from "../../scripts/ui-walk/lib.mjs"

const p = (name: string, status: string, source_type: string) => ({ id: name, name, status, source: { source_type } })

test("digits are masked and whitespace collapsed", () => {
  assert.equal(normalize("  12 pipelines\n\n v5.3.1 "), "# pipelines v#.#.#")
  assert.equal(normalize(null), "")
})

test("the walk only writes to a UI on this machine", () => {
  assert.ok(isLoopback("http://127.0.0.1:47320"))
  assert.ok(isLoopback("http://localhost:4320/pipelines"))
  assert.ok(!isLoopback("http://10.10.102.80:4320"))
  assert.ok(!isLoopback("https://cdc.example.com"))
  assert.ok(!isLoopback("not a url"))
})

test("automatic choice: first draft, then one non-draft per source type, by name", () => {
  const list = [p("b-oracle", "stopped", "oracle"), p("a-pg", "running", "postgres"), p("c-draft", "draft", "oracle"), p("d-pg", "stopped", "postgres"), p(`${DRAFT_PREFIX}1`, "draft", "postgres")]
  const { picked, missing } = pickPipelines(list)
  assert.deepEqual(picked.map((x: { name: string }) => x.name), ["c-draft", "a-pg", "b-oracle"])
  assert.deepEqual(missing, [])
})

test("the choice does not depend on API order", () => {
  const list = [p("z", "stopped", "mysql"), p("a", "stopped", "mysql"), p("m", "draft", "postgres")]
  const one = pickPipelines(list).picked.map((x: { name: string }) => x.name)
  const two = pickPipelines([...list].reverse()).picked.map((x: { name: string }) => x.name)
  assert.deepEqual(one, two)
  assert.deepEqual(one, ["m", "a"])
})

test("requested names win, and unknown names are reported, not guessed", () => {
  const list = [p("A", "stopped", "postgres"), p("B", "draft", "oracle")]
  const { picked, missing } = pickPipelines(list, ["B", "Nope"])
  assert.deepEqual(picked.map((x: { name: string }) => x.name), ["B"])
  assert.deepEqual(missing, ["Nope"])
})

test("line diff reports removals and additions in order", () => {
  assert.deepEqual(diffLines(["a", "b", "c"], ["a", "c", "d"]), ["- b", "+ d"])
  assert.deepEqual(diffLines(["x"], ["x"]), [])
})

test("first text difference trims the common ends", () => {
  assert.equal(firstTextDifference("same", "same"), null)
  const d = firstTextDifference("Replica idle running", "Replica # min running", 3)
  assert.deepEqual(d, { before: "ca idle ru", after: "ca # min ru" })
})

const run = (snaps: Record<string, { text: string; controls: string[] }>, errors: string[] = []) => ({ snaps, errors })

test("identical runs compare as same", () => {
  const a = run({ "list:Table": { text: "x", controls: ["button|Edit||"] } })
  const r = compareRuns(a, structuredClone(a))
  assert.equal(r.same, true)
  assert.match(formatComparison(r), /1\/1 snapshots identical — SAME/)
})

test("a changed control, a missing snapshot or a walk error makes runs different", () => {
  const a = run({ s1: { text: "x", controls: ["button|Edit||"] }, s2: { text: "y", controls: [] } })
  const changed = compareRuns(a, run({ s1: { text: "x", controls: ["button|Edit||disabled"] }, s2: { text: "y", controls: [] } }))
  assert.equal(changed.same, false)
  assert.deepEqual(changed.changed[0].controls, ["- button|Edit||", "+ button|Edit||disabled"])
  const missing = compareRuns(a, run({ s1: a.snaps.s1 }))
  assert.deepEqual(missing.onlyBase, ["s2"])
  assert.equal(missing.same, false)
  assert.equal(compareRuns(a, run(a.snaps, ["ABORTED: x"])).same, false)
})
