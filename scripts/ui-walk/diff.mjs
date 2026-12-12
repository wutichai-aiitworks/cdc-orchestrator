#!/usr/bin/env node
// Compares two UI walk runs (walk.mjs output). Exit 0 = same, 1 = different, 2 = usage.
//   node scripts/ui-walk/diff.mjs test-results/ui-walk/base.json test-results/ui-walk/new.json
import { readFileSync } from "node:fs"
import { compareRuns, formatComparison } from "./lib.mjs"

const [a, b] = process.argv.slice(2)
if (!a || !b) {
  console.error("usage: diff.mjs <base.json> <new.json>")
  process.exit(2)
}
const result = compareRuns(JSON.parse(readFileSync(a, "utf8")), JSON.parse(readFileSync(b, "utf8")))
console.log(formatComparison(result))
process.exit(result.same ? 0 : 1)
