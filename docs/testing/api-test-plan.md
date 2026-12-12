# API test plan & known-bug register

Last updated: 2026-11-01

## How to run

| Command | What it does | Needs a stack? |
|---|---|---|
| `npm run check` | OpenAPI route coverage + native-UI parity + Rust unit tests (orchestrator + MCP) | No |
| `npm run test:api` | Strict Playwright API suites — read-only or self-cleaning fixtures | Yes |
| `npm run test:api:e2e` | Same, plus pipelines that start connectors and write to the demo target | Yes + demo DBs |
| `npm run test:all` | `check` then `test:api` | Yes |
| `npm run ui:walk:compare [-- <ref>]` | UI (not API): builds the native UI at a ref and from the working tree, walks `/pipelines` on both and compares — [ui-regression-walk.md](ui-regression-walk.md) | Yes (writes one draft, deletes it) |

Environment knobs (see `tests/api/helpers.ts`):

| Variable | Default | Purpose |
|---|---|---|
| `ORCH_TEST_BASE_URL` | `http://localhost:9788` | Orchestrator |
| `ORCH_TEST_TOKEN` | — | Bearer when `ORCH_API_TOKEN` is set (default: `docker/dev/secrets/dev/orch_api_token`) |
| `ORCH_TEST_DB_HOST` | `host.docker.internal` | How the orchestrator reaches demo Postgres |
| `ORCH_TEST_SOURCE_PORT` / `_TARGET_PORT` | `25432` / `25433` | Demo source / target |
| `ORCH_TEST_E2E` | off | Enable pipeline-starting tests |
| `ORCH_TEST_ALLOW_ENGINE` | off | Enable `engine/up|restart|down` (stops/bounces the stack) |

> The demo Postgres containers sit on `cdc_zone`, the orchestrator and jdbc-admin on
> `server_zone`, so the service names `cdc-postgres-source/target` do not resolve from the
> orchestrator. Tests (and the existing profiles) go through `host.docker.internal`. The MCP
> `cdc_pipeline_create` defaults still use the service names — see bug B-09.

## Safety rules

- Every fixture is prefixed `pw-<run>-` (profiles, compare profiles, topics) or `pw_<run>_`
  (schemas) and removed in `afterAll`. Suites never modify objects they did not create —
  shared stacks hold real customer profiles.
- E2E removes its connectors and drops its replication slot directly, because the
  orchestrator only pauses connectors on delete (B-02).
- Known bugs are encoded as `test.fail(...)`: the suite stays green while the bug exists and
  turns **red when it is fixed** ("expected to fail but passed") — then delete the annotation.

## Coverage

| Area | Suite | Notes |
|---|---|---|
| Health, engine, Connect, Kafka groups | `all-apis.spec.ts` | Legacy relaxed suite; engine mutations opt-in |
| Profiles: validate, catalog, inspect, trigger preview, CRUD, masking, enable, sub-resources, audit, input validation | `profiles.spec.ts` | |
| Real replication (sync_once) | `profiles.spec.ts` (E2E) | Capture + apply into a remapped target schema (row count) |
| Test initial sync: sample copy, stop, teardown, failure teardown, mode guard | `profiles.spec.ts` (E2E) | Incremental `bookings.flights` → scratch schema with extra `__deleted` column |
| Start position (ADR 0014): save-time validation, position read-back, reposition guards; E2E: no-slot refusals, `latest` → `no_data` + marker, resync refused, reposition to latest | `start-position.spec.ts` | Postgres only; seeding/one-shot/gap/marker-reset also verified by hand 2026-11-12. MySQL/SQL Server/Oracle unit-tested in `src/start_position.rs` |
| Schema Compare: CRUD, counts, preview, schema counts, exec-ddl (incl. B-11 guard), injection | `compare.spec.ts` | |
| Topics: create, search, produce/consume, metadata, configs, guards, delete | `topics.spec.ts` | |
| ksqlDB (read-only) | `ksqldb.spec.ts` | |
| Capability, cluster, brokers, metrics, audit, pipeline-logs, notifications, logs | `ops.spec.ts` | |
| `/ready` (shape, status ↔ checks, no URLs leaked) and alert conditions `slot_lag_above` / `slot_wal_at_risk` / `tunnel_down` (accepted, value kept; unknown refused) — ADR 0024 | `readiness-alerts.spec.ts` | Rules are disabled with an unroutable webhook. Slot alerts verified end to end 2026-12-12 on an isolated stack (real Postgres 16 slot: 5.2 MB > 1 MB fired once, drop → one recovery; `max_slot_wal_keep_size` → `lost` → critical). Firing logic unit-tested in `src/watcher/{breach,slot_watch,tunnel_watch}.rs`; `tunnel_down` not yet run against a live gateway |
| Migration tools ×4 (pgcopy, pgloader, redisshake, mongocopy) | `migration-tools.spec.ts` | Read-only |
| MCP: tool registry, dispatch, write guard, helpers, prompts | `mcp/src/*.rs` `#[cfg(test)]` | `cargo test` in `mcp/` |
| OpenAPI ↔ router drift | `scripts/check-openapi-routes.mjs` | All 108 `/cdc` routes documented |

Not covered yet: UI end-to-end (Nuxt), Connect connector CRUD in strict mode, ACLs / schema
registry writes, notification rules CRUD, lake (`source_to_lake`) and trigger-install flows,
migration-tool job runs.

## Known-bug register

| ID | Severity | Bug | Evidence | Test |
|---|---|---|---|---|
| B-01 | ~~**Critical**~~ **Fixed 2026-11-28** | Postgres sinks now use a schema-qualified `table.name.format=<target_schema>.${topic}` (trigger: `hyper_cdc.inbox`), via `reconcile::sink_table_name_format`; Start creates a missing target schema first (`reconcile::ensure_target_schema`, existence checked before `CREATE`). Root cause, confirmed in Debezium 2.7.4 `GeneralDatabaseDialect.getTableId`: a one-part name becomes `TableId(null, null, table)`, whose metadata lookup matches any schema. Non-Postgres targets unchanged. Original report: Sink writes to the wrong schema. `connection.url …?currentSchema=<target_schema>` + unqualified `table.name.format=${topic}`; the Debezium JDBC sink resolves an existing same-named table in another schema (here `bookings.airplanes_data`) and upserts into it. The mapped schema is never created. | Re-confirmed 2026-11-01 with a consistent mapping (`identical:false`, `target_schema=pw_b01`): `pw_b01.airplanes_data` never created after 450 s, `bookings.airplanes_data` `n_tup_upd` 10 → 20. (The first repro used `identical:true` + a different schema, which is contradictory — see B-12.) | `profiles.spec.ts` E2E "sink writes to the mapped target schema (B-01)", "rows land in the mapped target schema (B-01)" |
| B-02 | ~~**Critical**~~ **Fixed 2026-11-15** | Deleting a profile only **paused** its connectors, orphaning them and the **replication slot** (unbounded WAL on the source). Now delete removes every connector and drops the pipeline's slot (waits for it to go inactive, ends a stuck sender); if the slot cannot be dropped the pipeline is kept and the call returns 409 with the SQL. `keep_slot=true` keeps it on purpose. `GET /profiles/:id/slot` shows what would be dropped; the UI dialog shows it too. | `handlers.rs::delete_profile`, `replication_slot.rs` | E2E "deleting the profile removes its connectors and drops its replication slot (B-02)" |
| B-03 | ~~High~~ **Fixed 2026-11-04** (`e16295f`; register updated 2026-11-28) | Sinks with `topics.regex` now set `consumer.override.metadata.max.age.ms=10000` (`reconcile::build_managed_sink_config`). Original report: New pipelines wait up to **5 minutes** for first data: sink subscribes with `topics.regex` before the topics exist; Kafka re-evaluates regex only every `metadata.max.age.ms` (300 s). | Reproduced: offsets committed only after ~5 min | E2E "sink sees new topics without the 5-minute regex metadata delay (B-03)" |
| B-04 | ~~High~~ **Fixed 2026-11-28** | Enable is now permission to run, not a Start (`handlers::enable_effect`): Disable on a running pipeline pauses it and sets `resume_on_enable`; Enable resumes only that pipeline and never starts a Draft, Validated, Stopped or Failed one, nor resumes a user-paused one. `autostart` stays boot-only. Also makes MCP `cdc_pipeline_create start=true` (enable, then start) correct: enable no longer starts first. Original report: `POST /profiles/:id/enable {enabled:true}` always called `start`, ignoring `autostart=false` and Draft status — re-enabling silently launched a pipeline. | `handlers.rs::set_profile_enabled` | `profiles.spec.ts` "enabling a draft profile does not start it (B-04)", "disabled profile refuses actions" (re-enable stays draft); E2E "disable pauses a running pipeline and enable resumes it (B-04)", "enable does not resume a pipeline the user paused (B-04)" |
| B-05 | ~~High (security)~~ **Fixed 2026-11-15** | Compare profiles returned **plaintext passwords** from create/list/get. Now redacted as `********`; the Schema Compare page sends the marker back and the server restores the stored password only for the **same login** (engine, host, port, user) — `saved_secret::restore_from_saved`, also applied to catalog/validate/inspect calls; another host gets a 400. | `GET /cdc/compare/profiles` | `compare.spec.ts` "compare profiles never return stored passwords", "******** works for the same login and is refused for another host" |
| B-06 | Medium | Duplicate topic create → **502** instead of 409. | `POST /cdc/topics` twice | `topics.spec.ts` |
| B-07 | Medium | Metadata for a missing topic → **200** with `UNKNOWN_TOPIC_OR_PARTITION` buried in `raw` instead of 404. | `GET /cdc/topics/:missing/metadata` | `topics.spec.ts` |
| B-08 | Low | Connect 404 (missing connector) surfaces as **502**. | `GET /connect/connectors/:missing/status` | `topics.spec.ts` |
| B-09 | Medium | MCP `cdc_pipeline_create` defaults hosts to `cdc-postgres-source/target`, unreachable from the orchestrator in the current compose network layout. | `mcp/src/tools.rs::connection_from` | — (deployment/config) |
| B-10 | Low | Body-parse errors (axum 400/422) are plain text, not the `{ "error": … }` envelope. | `POST /cdc/profiles` with bad body | `profiles.spec.ts` "body-parse errors use the JSON error envelope" |
| B-12 | Low | The API accepts a contradictory mapping (`identical:true` with a different `target_schema`/`target_table`). The snapshot path then uses the source names while the sink uses the target schema in `currentSchema`. Should reject or normalise `identical` when names differ. | `parse_qualified_tables` vs `build_jdbc_sink_config` | — |
| B-11 | ~~Note (security)~~ **Fixed 2026-11-28** | `exec-ddl` now accepts one schema DDL statement only (`ddl_guard::check`): CREATE SCHEMA/TABLE/[UNIQUE] INDEX, ALTER TABLE, DROP SCHEMA/TABLE/INDEX. It refuses a second statement, comments, Postgres dollar quoting, unterminated quotes and data/permission keywords outside quotes, before restoring a saved password or connecting. DROP (and ALTER … DROP) needs `allow_drop: true`; the UI Drop button sends it. Every call is audited as `compare.exec_ddl`. Residual: expressions inside valid DDL (DEFAULT, CHECK, index expressions) still run on the database — use least-privilege credentials. Original report: `POST /compare/target/exec-ddl` ran any SQL against any connection in the body, including with a saved compare profile's password — effectively a remote SQL runner. | `handlers.rs::exec_compare_ddl`, `ddl_guard.rs` | `compare.spec.ts` "rejects … before connecting (B-11)" (10 cases), "does not chain a second statement (B-11)", "creates and drops a scratch schema" (DROP needs `allow_drop`); `ddl_guard` unit tests. Test cleanup that needed arbitrary SQL (dropping replication slots) now uses local `psql` (`helpers.ts::dropReplicationSlot`). |
| B-13 | ~~High~~ **Fixed 2026-11-28** (found while fixing B-04) | Disabling a **running** pipeline always failed with 400 "profile is disabled; enable it before running actions": `set_profile_enabled` cleared `enabled` before calling the `pause` action, which refuses disabled profiles. Now the flag flips after Pause succeeds; a failed Pause leaves the profile enabled (it is still running) with `last_error`. | `handlers.rs::set_profile_enabled` | E2E "disable pauses a running pipeline and enable resumes it (B-04)" |
| B-14 | ~~High (security)~~ **Fixed 2026-11-28** (follow-up to B-11) | `POST /profiles/catalog/target/ddl` (wizard "Create table") only checked that a statement contained the word CREATE and no destructive keyword, so `CREATE TABLE …; SELECT …`, `CREATE ROLE … SUPERUSER`, `CREATE EXTENSION` and `CREATE TABLE … AS SELECT` ran. Now `ddl_guard::check_create_only`: one CREATE SCHEMA/TABLE/[UNIQUE] INDEX (B-11 scanner), or the exact SQL Server `IF …` / Oracle `BEGIN EXECUTE IMMEDIATE … END;` wrappers the generator emits, with the wrapped DDL checked the same way. Verified on an isolated stack: the old binary created a schema plus ran a chained SELECT, and created a role; the new one refuses both before connecting. | `handlers.rs::create_target_tables`, `ddl_guard.rs` | `target-ddl.spec.ts` "rejects chained SELECT / CREATE ROLE / CREATE EXTENSION / CREATE TABLE AS SELECT"; `ddl_guard` unit tests; generator contract: `tests/fixtures/target-ddl-generated.json` (TS keeps it current, Rust runs every statement through the guard) |

### Fixed while building the suite

| ID | Fix |
|---|---|
| F-01 | Rust unit tests did not compile — `CdcProfile.autostart` missing in 4 test fixtures. |
| F-02 | MCP `urlencoding_simple` truncated non-ASCII (Thai) names (`c as u8`); now encodes UTF-8 bytes. |
| F-03 | MCP `cdc_connector_validate` was annotated as a write tool (`readOnlyHint=false`) though validation has no side effects. |
| F-05 | Test initial sync (`start?row_limit=N`) left the pipeline **running** as a live sync. It now copies the sample, resets source offsets, deletes both connectors and ends `stopped` (or `failed`, with connectors still removed). Verified: a later production Start re-reads the whole table. |
| F-06 | PG→PG snapshot copy used positional `SELECT *` / `COPY tgt FROM STDIN`, failing on any extra target column — including the sink's own `__deleted`. Now copies shared columns by name, skipping generated columns. |
| F-07 | Snapshot copy errors said only `db error`; COPY/TRUNCATE/COUNT failures now include the Postgres message, detail and hint. |
| F-04 | 29 `/cdc` path entries were missing from `docs/openapi.yaml` (compare, audit, pipeline-logs, profile sub-resources, migration tools, connector plugins/topics, consumer-group offsets, schema compatibility/versions). |

### Suggested fix order

1. **B-02** (WAL disk-fill risk on customer sources) — `delete_profile` must always delete
   connectors regardless of `stop_deletes_connector`, propagate errors, and drop the Debezium
   slot (`slot.drop.on.stop=true` on delete, or `pg_drop_replication_slot`).
2. **B-01** — qualify `table.name.format` with the mapped schema and `CREATE SCHEMA IF NOT
   EXISTS` on the target before upserting the sink.
3. **B-03** — use an explicit `topics=` list (names are deterministic: `prefix.schema.table`)
   or `consumer.override.metadata.max.age.ms=10000`.
4. **B-04**, **B-05**, then the status-code fixes.
B-01, B-02, B-03, B-04 and B-05 are done. After each fix, remove the matching `test.fail`.
