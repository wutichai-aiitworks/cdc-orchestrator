#!/usr/bin/env node
// UI regression walk of /pipelines (docs/testing/ui-regression-walk.md). Records what the page
// shows at each step into one JSON file; compare two runs with diff.mjs, or run compare.sh to build
// and walk a base ref and the working tree back to back.
//
//   node scripts/ui-walk/walk.mjs --url http://127.0.0.1:47320 --out test-results/ui-walk/new.json
//        [--pipelines "Name A,Name B"] [--no-write] [--headed]
//
// It reads the orchestrator through the UI's /api proxy, opens pipelines in the wizard without
// saving them, and (unless --no-write) creates one empty draft named ui-walk-<time> and deletes it
// again. It only runs against a UI on this machine (127.0.0.1 / localhost).
import { chromium } from "@playwright/test"
import { mkdirSync, writeFileSync } from "node:fs"
import { dirname } from "node:path"
import { parseArgs } from "node:util"
import { DRAFT_PREFIX, isLoopback, normalize, pickPipelines } from "./lib.mjs"

const { values: args } = parseArgs({
  options: {
    url: { type: "string" },
    out: { type: "string" },
    pipelines: { type: "string", default: process.env.UI_WALK_PIPELINES ?? "" },
    "no-write": { type: "boolean", default: false },
    headed: { type: "boolean", default: false },
  },
})
if (!args.url || !args.out) {
  console.error("usage: walk.mjs --url http://127.0.0.1:<port> --out <file.json> [--pipelines a,b] [--no-write] [--headed]")
  process.exit(2)
}
if (!isLoopback(args.url)) {
  console.error(`refusing to walk ${args.url}: only a UI on 127.0.0.1 / localhost (the walk writes a draft)`)
  process.exit(2)
}
const B = args.url.replace(/\/$/, "")
const requested = args.pipelines.split(",").map((s) => s.trim()).filter(Boolean)

const snaps = {}
const errors = []
const browser = await chromium.launch({ headless: !args.headed })
const page = await browser.newPage({ viewport: { width: 1500, height: 1000 } })
page.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`))
page.on("console", (m) => {
  if (m.type() === "error" && !/Failed to load resource|status of [45]\d\d/.test(m.text())) errors.push(`console: ${m.text().slice(0, 200)}`)
  if (m.type() === "warning" && /\[Vue warn\]/.test(m.text())) errors.push(`vue: ${m.text().slice(0, 200)}`)
})

const settle = async () => {
  await page.waitForLoadState("networkidle").catch(() => {})
  await page.waitForTimeout(900)
  await page.waitForLoadState("networkidle").catch(() => {})
}

/** Visible text of the page body plus every visible control (name | value | disabled). */
const snap = async (label) => {
  await settle()
  const raw = await page.evaluate(() => {
    const root = document.querySelector(".page-container") || document.body
    const controls = Array.from(root.querySelectorAll("button, a[href], input, select, textarea, [role='switch'], [role='tab']"))
      .filter((el) => el.offsetParent !== null)
      .map((el) => {
        const tag = el.tagName.toLowerCase()
        const name = el.getAttribute("aria-label") || el.getAttribute("title") || el.innerText || el.getAttribute("placeholder") || ""
        const val =
          tag === "input" && (el.type === "checkbox" || el.type === "radio")
            ? String(el.checked)
            : el.getAttribute("aria-selected") ?? ("value" in el ? el.value : "")
        return `${tag}|${name}|${val}|${el.disabled ? "disabled" : ""}`
      })
    return { text: root.innerText, controls }
  })
  snaps[label] = { text: normalize(raw.text), controls: raw.controls.map(normalize) }
}

const profilesNow = async () => {
  const res = await page.request.get(`${B}/api/cdc/profiles`)
  if (!res.ok()) throw new Error(`GET /api/cdc/profiles → ${res.status()} (is the UI's orchestrator token set?)`)
  const body = await res.json()
  return Array.isArray(body) ? body : body.profiles ?? []
}
const flowNodes = () => page.locator("section.stat-card form button.relative.z-10")
const tab = (name) => page.getByRole("tab", { name, exact: true })

let draftId = null
try {
  const profiles = await profilesNow()
  const { picked, missing } = pickPipelines(profiles, requested)
  for (const n of missing) errors.push(`pipeline not found: ${n}`)
  console.log(`pipelines: ${picked.map((p) => p.name).join(", ") || "(none)"}`)

  // 1. List: every view mode
  await page.goto(`${B}/pipelines`)
  await settle()
  for (const mode of ["Table", "Cards", "By tag", "By capture", "Schedule"]) {
    await tab(mode).click()
    await snap(`list:${mode}`)
  }
  await tab("Table").click()

  // 2. List interactions; filters must survive an in-app detail round-trip
  await page.getByTitle("Sort by name").click()
  await snap("list:sort-asc")
  await page.getByTitle("Sort by name").click()
  await snap("list:sort-desc")
  const anchor = picked[0]
  if (anchor) {
    const term = anchor.name.split(/\s+/)[0]
    await page.getByPlaceholder(/Search name, tag/).fill(term)
    await snap(`list:search`)
    await page.locator("tbody tr").filter({ hasText: anchor.name }).first().click()
    await settle()
    await page.getByRole("button", { name: "All pipelines" }).first().click()
    await snap("list:search-after-detail-roundtrip")
    await page.getByPlaceholder(/Search name, tag/).fill("")
  }
  await page.getByLabel("Filter pipelines by status").selectOption("stopped").catch(() => {})
  await snap("list:status-stopped")
  await page.getByLabel("Filter pipelines by status").selectOption("all").catch(() => {})
  await tab("By tag").click()
  const tagChip = page.locator("[title^='Show only ']").first()
  if (await tagChip.count()) {
    await tagChip.click()
    await snap("list:tag-filter")
    await page.getByLabel("Filter pipelines by tag").selectOption("all").catch(() => {})
  }
  await tab("Table").click()
  await page.getByTitle("Sort by name").click() // back to API order (asc → desc → off)
  await settle()

  // 3. Detail page, then every wizard step in edit mode (closed without saving)
  for (const p of picked) {
    await page.goto(`${B}/pipelines?pipeline=${p.id}`)
    await snap(`detail:${p.name}`)
    const edit = page.getByRole("button", { name: /^(Edit|Continue setup)$/ }).first()
    if (!(await edit.count())) { errors.push(`no Edit / Continue setup on ${p.name}`); continue }
    await edit.click()
    await snap(`edit:${p.name}:initial`)
    const n = await flowNodes().count()
    if (!n) errors.push(`no wizard steps for ${p.name}`)
    for (let i = 0; i < n; i++) {
      await flowNodes().nth(i).click()
      await snap(`edit:${p.name}:step${i}`)
    }
    await page.getByRole("button", { name: /^Close$/ }).first().click()
    await snap(`edit:${p.name}:closed`)
  }

  // 4. New pipeline: every step of the empty wizard; then save a draft and delete it
  await page.goto(`${B}/pipelines`)
  await settle()
  await page.getByRole("button", { name: "New Pipeline" }).click()
  await snap("new:initial")
  const n = await flowNodes().count()
  for (let i = 0; i < n; i++) {
    await flowNodes().nth(i).click()
    await snap(`new:step${i}`)
  }
  if (!args["no-write"]) {
    const draftName = `${DRAFT_PREFIX}${Date.now()}`
    await page.getByPlaceholder(/Optional — saved as Draft/).fill(draftName)
    await page.getByRole("button", { name: /Save draft/ }).click()
    await snap("new:saved")
    const created = (await profilesNow()).find((p) => p.name === draftName)
    snaps["new:created"] = { text: created ? `created ${created.status}` : "NOT CREATED", controls: [] }
    if (created) {
      draftId = created.id
      await page.goto(`${B}/pipelines?pipeline=${created.id}`)
      await settle()
      await page.locator("[aria-haspopup='menu']").filter({ hasText: "More" }).first().click()
      await page.getByRole("menuitem", { name: /Delete/ }).or(page.getByRole("button", { name: /^Delete…$/ })).first().click()
      await snap("delete:dialog")
      await page.getByRole("dialog").getByRole("button", { name: /^Delete/ }).click()
      await snap("delete:done")
      const still = (await profilesNow()).some((p) => p.id === created.id)
      snaps["delete:gone"] = { text: still ? "STILL THERE" : "gone", controls: [] }
      if (!still) draftId = null
    }
  } else {
    await page.getByRole("button", { name: /^Close$/ }).first().click()
  }
} catch (e) {
  errors.push(`ABORTED: ${String(e.message).split("\n")[0]}`)
} finally {
  // Never leave the walk's own draft behind, whatever happened above.
  if (draftId) await page.request.delete(`${B}/api/cdc/profiles/${draftId}`).catch(() => {})
}

mkdirSync(dirname(args.out), { recursive: true })
writeFileSync(args.out, JSON.stringify({ url: B, at: new Date().toISOString(), snaps, errors }, null, 1))
console.log(`${Object.keys(snaps).length} snapshots, ${errors.length} errors → ${args.out}`)
for (const e of errors) console.log(`  ${e}`)
await browser.close()
process.exit(errors.length ? 1 : 0)
