# AGENTS — hyper-cdc-orchestrator

Instructions for AI coding agents working with the CDC control plane.

## Always follow

1. **Orchestrator is the CDC gateway.** Do not talk to Kafka Connect, Redpanda, or Docker APIs directly from agents or business services.
2. **Prefer MCP over WebUI** when `mcp-cdc` is running (`http://127.0.0.1:8410/mcp`). Use tools for status, tables, records, and pipeline create/start.
3. **Prompt-friendly create:** `cdc_pipeline_create` (host/db/user/pass/schemas/tables). Default pattern is **`source_to_target`** (database replica). Avoid raw profile JSON unless the user supplies it.
4. **Writes** need `ALLOW_WRITE_TOOLS=true` on `mcp-cdc` and a write-scoped client key (`MCP_CLIENT_KEYS`, ADR 0008). Keep writes off in shared/prod unless needed. Copy & Sync: `cdc_pg_copy_create` saves only; `cdc_copy_run` starts.
5. **`docker/` is local development only** (ADR 0023). The stack is `docker/dev/`: settings in
 `env/dev.env` (committed), secrets in `secrets/dev/<name>` (untracked, `docker/dev/secrets.sh`),
 exported by `bin/with-secrets.sh` — the same names, path and rollout as production. Run it with
 `docker/dev/deploy.sh` (`apps` = fast path, `check`, `down`, or any compose command); never plain
 `docker compose` from `docker/`. Production lives in the deployments repo (`cdc-orchestrator/`):
 a compose/secret/env change there needs the matching change in `docker/dev/` and vice versa.
 Image sources stay in `docker/` (`Dockerfile`, `connect/`, sidecars; CI builds those paths).
 Only `.env_local` stays at the repo root (cargo-only). The JDBC source connector
 fork lives at repo-root `kafka-connect-jdbc/` (Connect image compiles it).

## Read these first

| Doc | When |
|-----|------|
| `docs/architecture/hyper-cdc-orchestrator-design.html` | **Start here.** Every design doc in one file: architecture, APIs, deployment, readiness |
| ↳ Ch.6 `#source-to-target` | Current path: Postgres/MySQL/… replica, no Connect JSON |
| ↳ Ch.5 `#patterns` | Delivery order: replica now; stream and lake later |
| ↳ Ch.12 `#datalake` | Lakehouse CDC contract (deferred until replica is solid) |
| ↳ Ch.15 `#mcp` | Cursor MCP + local prompting |
| `.cursor/skills/cdc-mcp/SKILL.md` | Compact agent skill |
| `.cursor/rules/cdc-implementation.mdc` | Always-apply implementation standards (errors, state, env, auth, persistence, audit, CDC lifecycle) |
| `.cursor/rules/rust-patterns.mdc` | Rust conventions auto-loaded when editing `src/**/*.rs` or `mcp/src/**/*.rs` |
| `docs/openapi.yaml` | Full `/cdc/*` API |
| `mcp/README.md` | MCP crate / tool list |
| `INSTALL.md` | Dev install (`./install.sh`) + `docker/` layout |
| `docker/README.md` | Local dev stack (`docker/dev/`): env file + Compose secrets mirroring production, `deploy.sh up/apps/check/down` |
| deployments repo `cdc-orchestrator/` | **Production** deploy (not in this repo, ADR 0023): pull-only Woodpecker images, `env/production.env`, `secrets.sh`, `deploy.sh` / rollback |
| `.woodpecker/README.md` | CI workflows, published images, required secrets |
| `docs/adr/0004-incremental-rolling-window-and-initial-load.md` | Incremental per-table poll strategy (rolling window / full copy), streaming initial load, why not COALESCE/triggers |
| `docs/adr/0007-rsync-file-sync-sidecar.md` | File sync (rsync over SSH): direct via forwarded key, relay fallback, host-key pinning, macOS rsync detection |
| `docs/adr/0012-rsync-daemon-over-wireguard.md` | File sync with `rsync://` daemon endpoints (module, RSYNC_PASSWORD, relay only), rsyncd.conf for a tunnel |
| `docs/adr/0015-notification-channels.md` | Alert channels (webhook/email/LINE/Slack/Discord/Teams), encrypted write-only secrets (`ORCH_SECRET_KEY`), queued delivery + log, conditions, cooldown |
| `docs/adr/0016-pipeline-latency.md` | Per-pipeline latency: estimate (Kafka/Connect), trigger inbox, opt-in heartbeat probe; `/cdc/latency`, rollups, `latency_above` alert |
| `docs/adr/0017-mcp-oauth-and-full-api-coverage.md` | mcp-cdc OAuth bridge for claude.ai / ChatGPT (consent with an MCP key), `cdc_api_catalog` / `_get` / `_call`, pipelines by name |
| `docs/adr/0018-ai-vector-sync-sidecar.md` | AI vector sync (`cdc-vectorsync`, pydebeziumai via `bridge.py` only): one switch `VECTORSYNC_ENABLED`, at-least-once with data-vs-infra error split, rebuild = new consumer-group generation, `/cdc/vectorsync/*`; chunking + Docling documents (`VECTORSYNC_DOCLING`, `_parent_id` per row) in the amendment |
| `docs/adr/0019-live-source-cdc-readiness.md` | "Check source" in the pipeline wizard: jdbc-admin `/v1/probe` (read-only facts) + `src/source_readiness.rs` (rules, platform-specific fixes); `unknown` = login can't read it; source/target database version via `/v1/test` `server` |
| `docs/adr/0020-ssh-tunnel-connection-method.md` | "Connection method: Direct \| SSH tunnel" on pipeline source/target (+ Copy & Sync): `cdc-sshtunnel` gateway (x/crypto/ssh, optional Cloudflare Access via `cloudflared access ssh`), stable persisted forwards 22000-22999, connection materialized to `cdc-sshtunnel:<port>` at request edges + `reconcile_start` (`src/ssh_tunnel.rs`), pinned host keys; site guide `docs/ssh-tunnel-sources.md` |
| `docs/adr/0021-mcp-pages-in-native-ui.md` | Web UI MCP menu (Overview/Tools/Activity) via mcp-cdc `GET /info` (orchestrator token, no secrets), audit `actor` prefix filter, and the Nitro `types:extend` hook that keeps typed routes cheap — **don't re-add catch-all workarounds for TS2589** |
| `docs/adr/0022-redis-sync-supervisor.md` | Real-time Redis sync supervisor (`src/watcher/redis_supervisor.rs`): `redis_sync_down` alerts, per-profile auto-restart off/window/always (`ORCH_TIME_ZONE_OFFSET`), 10/30/90 min backoff, max 3 per 24 h; a restart is always a full snapshot |
| `docs/testing/api-test-plan.md` B-02 (fixed) | Deleting a pipeline removes every connector and drops its own replication slot (`src/replication_slot.rs`); 409 and pipeline kept if the slot cannot be dropped; `keep_slot=true` opts out; `GET /profiles/:id/slot`. Stop still keeps the slot (resume). |
| `docs/adr/0024-slot-tunnel-alerts-and-readiness.md` | Alert conditions `slot_lag_above` / `slot_wal_at_risk` (`src/watcher/slot_watch.rs`, only pipelines a rule matches, any status, unreachable source = no change) and `tunnel_down` (`src/watcher/tunnel_watch.rs`); breach state `src/watcher/breach.rs`; `GET /ready` (rqlite, Connect, watcher freshness; 503 when not ready) — `/health` stays liveness and stays the container healthcheck |
| `docs/troubleshooting-runbook.md` | On-call symptom → cause → fix: triage order, every `diagnose.rs` title with its fix and whether auto-recover retries it, slot lag / unreserved / lost (lost needs the slot dropped first; Resync never touches the slot), no-data, Verify Record patterns, DLQ, tunnels, Redis, surprising actions, missing alerts, escalation. Keep it in step when adding a diagnosis rule |
| `docs/adr/0025-json-logs-request-ids-and-metrics.md` | `src/telemetry.rs`: `ORCH_LOG_FORMAT=json|text`, `x-request-id` on every request (span field `request_id`, path only — no query), counters (HTTP by status class, notifications sent/failed, auto-recover attempts) and the slot / tunnel observations rendered on `/cdc/metrics` by the pure `telemetry::render`; `ORCH_SLOT_WATCH=rules|all|off` (`config::SlotWatchMode`). New env → both `docker/dev/` and the deployments repo (ADR 0023) |
| `docs/staging-rehearsal-checklist.md` | Dress run before a customer rollout: production-sized staging, Option C night with timings, failure drills, DLQ exit gate, Cloudflare tunnel, Redis, results sheet + sign-off that ticks the guideline go/no-go items |
| `docs/ssh-tunnel-sources.md` | Operator guide for SSH tunnels: site preparation, host key, Cloudflare Access, troubleshooting, `ORCH_SSHTUNNEL_*` config and API samples. |
| `docs/postgres-large-source-cdc.md` | Large Postgres source: slot-first rule, options A/B/C, readiness check (UI/API/SQL), Option C steps, large dump over SSH |
| `docs/production-rollout-guideline.md` | Customer rollout: readiness verdict + go/no-go, source impact per phase (Postgres CDC, Redis PSYNC sync), day vs night window, runbook, monitoring/abort criteria, rollback |
| `docs/mcp-tools.md` | All mcp-cdc tools (generated from `tools/list`), R/W flags, example prompts; monitoring tools live in `mcp/src/monitor_tools.rs` |
| `docs/roadmap/gluesync-gap-roadmap.md` | Competitive gap plan vs GlueSync (plan only, R0–R4) |
| `docs/adr/0008-mcp-per-client-keys-and-hardening.md` | mcp-cdc for other clients: per-client keys/scopes, error shape, sessions, redaction |
| `docs/adr/0002-native-ui-local-auth.md` | Native WebUI login (`AUTH_MODE=local`), threat model, decisions |
| `docs/adr/0011-app-mode.md` | `APP_MODE=Production\|Maintenance\|Enhanced` (the one mode variable), corner ribbon, Production-default hardening |
| `docs/patterns/deployment-mode/SKILL.md` | Reusable version of APP_MODE for other repos: contract, gotchas, templates (Rust/Python/Go/Nuxt/ops), agent prompt |
| `docs/patterns/break-glass-admin/SKILL.md` | Reusable break-glass admin port (`127.0.0.1:4321`, local login beside SSO, same container): contract, gotchas, templates, agent prompt |
| `docs/adr/0013-record-diff.md` | Record diff (source vs target by key, per table, async): hash-partitioned scan, canonical values, recheck by key, why not ORDER BY merge |
| `docs/adr/0014-cdc-start-position.md` | Start position for log-based capture (`latest` / `earliest_retained` / custom LSN·binlog·SCN), one-shot marker, seeding via Connect `PATCH /offsets`, Reposition, why resync is refused |
| `docs/testing/api-test-plan.md` | How to run tests, coverage map, **known-bug register** (B-xx) and fix order |

## Demo defaults (compose profile `demo`)

Source `cdc-postgres-source`, target `cdc-postgres-target`, db/user/pass `demo`, schema `bookings`.

## Native WebUI (Nuxt, `:4320`)

1. **One UI tree: `cdc-native-ui/`.** All UI work goes there only (decided 2026-11-07). `kafbat-webui/` is frozen: do **not** copy changes into it, and do not delete it unless asked. `scripts/check-native-ui-parity.sh` is legacy (no longer part of `npm run check`).
2. **Auth modes:** `AUTH_MODE = none | local | sso`. `local` = env-only `ADMIN_USERNAME` / `ADMIN_PASSWORD` (default `admin` / `admin`). Decisions and rejected options live in ADR 0002 — don't re-propose forced password change, hashing, or public exposure unless the deployment model changes.
3. **Break-glass admin (`127.0.0.1:4321`):** second process in the `cdc-native-ui` container (`start-ui.mjs`, `ADMIN_PORT=3001`), `AUTH_MODE=local` fixed, loopback only, own cookie `cdc-admin-session`. Use when SSO is down; remote via `ssh -L 4321:127.0.0.1:4321`. Never publish it on `0.0.0.0` (ADR 0002 amendment).
3a. **Threat model:** internal/VPN, single operator, direct `:4320`. Lockout keys on socket IP; `TRUST_PROXY=true` only behind a proxy that overwrites `X-Forwarded-For`.
4. **Orchestrator token:** `docker/dev/secrets.sh` generates `docker/dev/secrets/dev/orch_api_token` if missing (the container gets it as `ORCH_API_TOKEN` through `bin/with-secrets.sh`). Host-side callers of `:9788` need `Authorization: Bearer $(cat docker/dev/secrets/dev/orch_api_token)`; Playwright reads it as `ORCH_TEST_TOKEN`.
5. **UI conventions:** icons `class="h-4 w-4" :stroke-width="1.75"`; brand chips `bg-brand-500/10 text-primary`; focus `ring-1 ring-ring`; popovers teleport to body (see `AppInfoHint`, `AppUserMenu`); reuse `.icon-button`, `.avatar`, `.menu-panel`, `.menu-item`, `.auth-input`, `.btn-primary`, `.alert-*` instead of ad-hoc classes.
   - **Dialogs:** overlay `<div v-if="open" class="modal-overlay" v-modal="close" @click.self="close">` with the panel as its first child and a heading inside. `v-modal` (`plugins/modal.ts`) adds role/aria-modal/label, focus trap + restore, Escape (top dialog only) and scroll lock. Confirmations use `AppConfirmDialog`, never `confirm()` / `alert()`.
   - **Errors:** `formatApiError(e, fallback)` into `<AppStateBlock kind="error" :message>`; it shows the plain words and folds the technical detail (`splitErrorMessage`). Toasts for transient errors.
   - **Icon-only buttons** need an `aria-label` (`AppButton size="icon"` copies its `title`).
   - **Navigation** (`layouts/default.vue`): day-to-day groups first; Kafka internals stay in the `advanced` group at the bottom.
   - **Pipelines page** (`pages/pipelines.vue`) is a thin shell: state in `composables/usePipelinesPage.ts` (list view part in `usePipelineListView.ts`), markup in `components/pipelines/` (`PipelineEditor` + one component per wizard step, `PipelineList`, `PipelineDialogs`). Components take only the names they use from `usePipelinesPageContext()`. Components register by file name (`pathPrefix: false`), so give new ones unique, descriptive names. Before committing a change to it, run `npm run ui:walk:compare` (needs the local stack; see `docs/testing/ui-regression-walk.md`).
6. **Verify:** `npm run build` then run `.output` with `AUTH_MODE=local node map-env.mjs ./.output/server/index.mjs` and exercise `/api/auth/login`, `/api/auth/me`, `/api/auth/logout`. Don't commit unless asked.
6a. **List → detail pages:** a row/card opens a detail *page* via the URL (`/pipelines?pipeline=<id>`), not a panel under the list. Pages add trailing breadcrumb crumbs with `usePageCrumbs()` (clear on unmount); menu crumbs in the top bar link to the page's landing view and fire `useNavReselect` on same-path clicks. Client-side lists page with `components/ui/AppListPager.vue` (`v-model:page`, `v-model:page-size`).
6b. **Verify Record tab** (`components/RecordDiffPanel.vue`, replica pipelines; API/code name stays "record diff"): `POST /cdc/profiles/{id}/record-diff` per table, polls while active, pages results with `AppListPager`, downloads stream through `server/api/.../record-diff/[jobId]/download.get.ts`. Engine: `src/record_diff.rs`; values come canonical from jdbc-admin (`/v1/stream` `columns`+`canonical`, `/v1/lookup`) — rebuild `cdc-jdbc-admin` when changing either side. Rules in ADR 0013.
7. **Target DDL ("Create table" in the mapping step):** one generator, `utils/targetDdl.ts` (types via `utils/dbTypeTranslator.ts`) in `cdc-native-ui`. Runs through `POST /cdc/profiles/catalog/target/ddl` (create-only guard, one statement per call, audited as `target.create_tables`). Rules (ADR 0003): Oracle → Postgres lowercases every name like `fold_oracle_postgres_target`; identity/sequence defaults dropped; no foreign keys; expression/partial indexes become `-- NOTE` lines, never guesses. New source metadata (size/scale/default/indexes) needs a rebuilt `cdc-jdbc-admin` image.

## Testing

1. **Offline gate:** `npm run check` — OpenAPI route coverage (`scripts/check-openapi-routes.mjs`), UI unit tests (`npm run test:unit`: `node --test` on `tests/unit/*.test.ts`, no framework), Rust unit tests (orchestrator + `mcp/`). jdbc-admin: `cd docker/jdbc-admin && mvn -q test` (H2). Must pass before finishing any change.
2. **Live API:** `npm run test:api` (strict, self-cleaning `pw-` fixtures). `npm run test:api:e2e` also starts pipelines against demo DBs. Engine up/restart/down only with `ORCH_TEST_ALLOW_ENGINE=true` — never on a shared stack.
3. **New `/cdc` route ⇒ document it** in `docs/openapi.yaml` (the route check fails otherwise), then `scripts/generate-openapi.sh` (rewrites `docs/openapi.json` + `cdc-native-ui/public/openapi.json`).
4. **Known bugs are `test.fail(...)`** tied to IDs in `docs/testing/api-test-plan.md`. When you fix one, remove its annotation (the test turns red until you do) and update the register.
5. Never point tests at objects you didn't create; the stack may hold real customer profiles.
5a. **Sonar scope includes `cdc-native-ui`** (README → Local SonarQube). New logic that can live outside a component goes in `utils/` with a `tests/unit` test: it is the only UI code measured for coverage. Ids come from `randomId()` / `domId()` (`utils/ids.ts`); `crypto.randomUUID` is missing on plain-HTTP origins such as `http://<lan-ip>:4320`. New `<th>` needs `scope`. When adding a directory to `sonar.sources`, run `scripts/sonar-baseline.sh` after its first scan, locally and on CI.
6. **Testing undeployed backend changes:** run an isolated orchestrator — memory-only store (no `ORCH_RQLITE_URL` ⇒ zero profiles, nothing to reconcile), Connect/ksql/registry on a dead port, no Docker socket — plus `java -jar docker/jdbc-admin/target/cdc-jdbc-admin-1.0.0.jar` with `JDBC_ADMIN_HOST=127.0.0.1 JDBC_ADMIN_PORT=18084`. Launch from a **bash** script with explicit `env -i VAR=…` (zsh does not word-split `$vars`, so a packed env string silently falls back to the real `localhost:28083` Connect). Check the startup line shows `connect_base_url=http://127.0.0.1:9` before sending requests. Then `ORCH_TEST_BASE_URL=http://127.0.0.1:<port> ORCH_TEST_DB_HOST=localhost npx playwright test <spec>`.

### Short prompts that work

| Say | Agent does |
|-----|-----------|
| "change admin password / username" | Write `docker/dev/secrets/dev/admin_password` / set `ADMIN_USERNAME` in `docker/dev/env/dev.env`, then `docker/dev/deploy.sh up -d --force-recreate cdc-native-ui` |
| "SSO is down / break-glass login" | Tunnel `ssh -L 4321:127.0.0.1:4321 <host>`, open `http://127.0.0.1:4321`, log in with `ADMIN_*`; if refused, check `docker logs cdc-native-ui \| grep '\[admin\]'` |
| "enable local login" | Set `AUTH_MODE=local` in `docker/dev/env/dev.env`, run `docker/dev/deploy.sh` |
| "native ui behind proxy" | Set `TRUST_PROXY=true`; re-check ADR 0002 "Revisit when" |
| "grill native ui auth" | Re-read ADR 0002, interview only on what changed since |
| "run all tests" | `npm run check` then `npm run test:api`; report pass/fail + any `test.fail` that flipped |
| "run e2e" | `npm run test:api:e2e`, then verify no `pw-` leftovers (profiles, connectors, slots, topics, schemas) |
| "fix B-02" (any B-xx) | Read the register row, fix, remove its `test.fail`, run `check` + `test:api:e2e`, update register |
| "enable / disable vector sync" | Set `VECTORSYNC_ENABLED=true` or `false` (and `VECTORSYNC_DEMO` for the demo pgvector) in `docker/dev/env/dev.env`, run `docker/dev/deploy.sh` — it starts or stops `cdc-vectorsync` and the UI page follows (ADR 0018) |
| "turn on Docling" | `VECTORSYNC_DOCLING=true` (with `VECTORSYNC_ENABLED=true`) in `docker/dev/env/dev.env`, `docker/dev/deploy.sh` rebuilds `cdc-vectorsync` with Docling; then pick "Document (Docling)" per table in the sync wizard (ADR 0018 amendment) |
| "is this source ready for CDC" | `POST /cdc/profiles/catalog/source/readiness` with the source config (or the wizard's Check source); add rules in `src/source_readiness.rs` with a unit test, never in jdbc-admin (ADR 0019) |
| "what's not tested" | Read "Not covered yet" in the test plan and re-check against current routes |
