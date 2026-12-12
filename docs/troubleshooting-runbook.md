# Troubleshooting runbook: symptom → cause → fix

For the on-call operator of a running CDC stack. Start at [§1 Triage](#triage), find the symptom in
the [index](#index), and follow its section. Every section has the same parts: **Signals**, **Check**,
**Fix**, and **Don't** where a wrong move costs data.

Scope: PostgreSQL log-based pipelines (the production path), incremental (JDBC poll) and trigger
capture, Redis real-time sync, tunnels, and the platform itself. Log-based MySQL, SQL Server and
Oracle pipelines cannot start through the pipeline path yet (ADR 0014, "Not verified"), so they
are not covered.

Related: [production-rollout-guideline.md](production-rollout-guideline.md) (planned work, abort
criteria, rollback) · [ssh-tunnel-sources.md#troubleshooting](ssh-tunnel-sources.md#troubleshooting) ·
[wireguard-sites.md](wireguard-sites.md) · [postgres-large-source-cdc.md](postgres-large-source-cdc.md).

```bash
# Shell setup used below (on the stack's host, in the deploy folder)
B=http://127.0.0.1:9788/cdc
TOKEN=$(cat secrets/production/orch_api_token)        # never paste it into chat or tickets
H=(-H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json')
P=<pipeline id>                                      # from the pipeline URL ?pipeline=<id>
```

---

<a id="triage"></a>
## 1. Triage: the first five minutes

Work down this list and stop at the first thing that is wrong.

| # | Look at | Healthy | If not |
|---|---|---|---|
| 1 | `curl -s 127.0.0.1:9788/ready` | `"status":"ready"` | [§3 Platform](#platform) |
| 2 | **Alerts → History** (newest first) | Nothing unresolved | The alert's condition, in the [index](#index) |
| 3 | **Pipelines** list: status and the chips *Source offline* / *Target needs attention* / *Sync engine issue* | `running`, no chips | Open the pipeline |
| 4 | Pipeline page → **Activity** tab, then the **diagnosis card** on a failed step | — | [§4 Diagnosis card](#diagnosis) |
| 5 | Pipeline page → **Tables** tab: per-table phase, source/target counts, Kafka lag, connector issues | Lag near 0, counts close | [§6](#no-data) / [§7](#differences) |
| 6 | One call with everything: `curl -s "${H[@]}" $B/profiles/$P/investigate` | — | Attach it to the ticket ([§13](#escalate)) |

From a chat client (`mcp-cdc`, a read key is enough), run `cdc_source_health` for a pipeline. It
returns the status, the last error, latency and backlog, the committed position, and the slot,
WAL and tunnel checks, with what to do.

<a id="index"></a>
## 2. Symptom index

| Symptom / alert | Go to |
|---|---|
| `/ready` 503; UI shows the backend offline | [§3](#platform) |
| Pipeline `failed`; `connector_failed`, `connector_failed_for`, `pipeline_failed` | [§4](#diagnosis) |
| `slot_lag_above` (WAL held on the source) | [§5.1](#slot-lag) |
| `slot_wal_at_risk` warning (`unreserved`) | [§5.2](#slot-unreserved) |
| `slot_wal_at_risk` critical (`lost`); "Replication slot was lost or invalidated" | [§5.3](#slot-lost) |
| Pipeline `running`, but no rows arrive or lag keeps growing; `latency_above` | [§6](#no-data) |
| Verify Record shows differences; users report missing or stale rows | [§7](#differences) |
| `dlq_growth` | [§8](#dlq) |
| `tunnel_down`; source/target offline behind a tunnel | [§9](#tunnel) |
| `redis_sync_down`, "gave up" | [§10](#redis) |
| A button or API call does something unexpected (Enable, Disable, Stop, Delete, Resync) | [§11](#lifecycle) |
| An alert should have arrived but did not | [§12](#alerts-missing) |

---

<a id="platform"></a>
## 3. Platform: `/ready` is 503 or the UI cannot reach the backend

`/ready` names the failing check.

| Check failing | Cause | Fix |
|---|---|---|
| `persistence` | rqlite (`cdc-rqlite`) is down or not answering | `docker ps -a \| grep cdc-rqlite`, `docker logs --tail 100 cdc-rqlite`; start it. Pipelines keep streaming (Connect owns them), but configuration changes and alert rules are unavailable until it is back. |
| `kafka_connect` | `cdc-connect` is down, restarting, or stuck in a rebalance | `docker logs --tail 200 cdc-connect`. Restart only Connect: `docker restart cdc-connect`. Log-based pipelines resume from their committed offsets; nothing is re-copied. |
| `watcher` | The watcher's Connect poll keeps failing, so **no connector alerts are sent** | Usually the same root cause as `kafka_connect`. If Connect is fine, check `docker logs cdc-orchestrator 2>&1 \| grep cdc_watcher`. |

- **UI: "backend offline" but `/ready` is 200:** the UI cannot reach `http://cdc-orchestrator:9788`
  (network `server_zone`), or the UI's token differs from the orchestrator's. Both read the same
  secret `orch_api_token`, so recreate the UI after rotating it.
- **Every call returns 401:** the token is wrong or missing. The UI and MCP use the same secret;
  after `./secrets.sh --rotate orch_api_token`, recreate orchestrator, UI and mcp-cdc together.

<a id="diagnosis"></a>
## 4. Pipeline failed: read the diagnosis card

Every error carries a diagnosis: **area** (source DB, target DB, network, Kafka, Kafka Connect,
Schema Registry, orchestrator, pipeline config), **title** and **fix**. Find the title here.

**Auto-recover** (`src/watcher/auto_recover.rs`) restarts failed tasks of a *running* pipeline when
the diagnosis area is **Network, Kafka or Kafka Connect**:

- backoff 30 s → 10 min, with a port probe every 10 s so the retry comes right after the
  endpoint is back;
- every attempt is audited.

It never retries configuration or data errors: in the table below, "auto" = it recovers on its
own once the cause is gone.

| Diagnosis title | Auto | Fix |
|---|---|---|
| The source / target database is not reachable | yes | DB running? Host and port right? VPN, firewall, tunnel ([§9](#tunnel)) up? Wait for auto-recover, or **Restart**. |
| The source / target hostname cannot be resolved | yes | Use a name the containers resolve (compose service name, `host.docker.internal`, a tunnel address). |
| Kafka Connect is not reachable | yes | [§3](#platform) `kafka_connect`. |
| Kafka broker is not reachable | yes | `docker logs cdc-message`; the broker's disk is the usual cause. |
| Kafka Connect is still applying a change to the connector | — | Wait 10–30 s and retry. Status is asynchronous. |
| Schema Registry request failed | no | Registry up and reachable from Connect; the subject's schema compatible (usually after a source column type change). |
| Capture topic does not exist yet | — | Normal until the source writes the first row of that table. Act only if the pipeline has run for a while ([§6](#no-data)). |
| Publication is missing on the source database | no | As the table owner: `CREATE PUBLICATION dbz_publication FOR TABLE …;` then **Restart**. The connector never creates it. |
| Source PostgreSQL is not configured for logical replication | no | `wal_level = logical` plus a **server restart** (RDS: `rds.logical_replication=1` + reboot). Book a window. |
| No free replication slot on the source | no | Find orphans: `SELECT slot_name, active, pg_size_pretty(pg_wal_lsn_diff(pg_current_wal_lsn(), restart_lsn)) FROM pg_replication_slots;` Drop only slots you are sure nobody uses, or raise `max_replication_slots` (restart). |
| Replication slot is held by another connection | no | Two consumers on one slot. Duplicated pipelines must have their own `connection.slot`. Stop the other consumer; `pg_stat_replication` shows who it is. |
| Replication slot was lost or invalidated | no | [§5.3](#slot-lost). |
| Source user lacks the REPLICATION privilege | no | `ALTER ROLE <user> REPLICATION;` (RDS: `GRANT rds_replication TO <user>`), then **Restart**. |
| Wrong username or password for the … database | no | Pipeline → Edit → connection, then **Restart**. |
| The … database rejects this client address (pg_hba.conf) | no | Allow the Connect / orchestrator host (or the tunnel's SSH server) in `pg_hba.conf`, reload. |
| Missing privilege on the … database | no | Source: `SELECT` on the tables + `USAGE` on the schema. Target: `INSERT/UPDATE/DELETE` (+ `CREATE`/`TRUNCATE` if the pipeline manages tables). |
| Table not found on the … database | no | Source: name or visibility. Target: create it (mapping step → Create table) or fix the mapping's target schema/table. |
| Column mismatch on the … database | no | Usually a source DDL change: add the column on the target, adjust the mapping, **Restart**. Then [§7](#differences). |
| Duplicate key on the target | no | Mapping key columns ≠ target PK. Align them. |
| NOT NULL constraint violated on the target | no | Relax the target column, or map a value. |
| Data type mismatch on the target | no | Widen the target column or fix the mapping. |
| Incremental timestamp column is nullable | no | Pick a NOT NULL column, or set the table's poll strategy to *Rolling window* / *Full copy* (ADR 0004). |
| Source read was too long for the undo retention (ORA-01555) | no | Re-run off-peak, or have the DBA raise `UNDO_RETENTION`. Copied rows are kept. |
| The jdbc-admin helper failed | no | `docker logs cdc-jdbc-admin`; the detail carries the real database error. |
| Unrecognised error | no | Read the raw detail (it is the original component message) and the connector trace: `curl -s "${H[@]}" $B/profiles/$P/investigate \| jq .connectors`. Add a rule to `src/diagnose.rs` when it recurs. |

**After fixing the cause:** **Restart** the pipeline (restarts its connectors and tasks), or restart
one task: `POST $B/connectors/<name>/tasks/<n>/restart`. `connector_failed_for` reminds you when a
connector stays failed for N minutes.

**Don't:** use **Resync** for any of these. It copies everything again and fixes none of them.

<a id="slot"></a>
## 5. Replication slot alerts

The slot keeps all WAL from its position, **also while the pipeline is stopped, paused, failed or
disabled**. Left alone, it fills the source disk until PostgreSQL stops. Check the slot:

```bash
curl -s "${H[@]}" $B/profiles/$P/slot     # retained, wal_status, active
```

```sql
-- on the source: every slot, not only ours
SELECT slot_name, active, wal_status,
       pg_size_pretty(pg_wal_lsn_diff(pg_current_wal_lsn(), restart_lsn)) AS retained
FROM pg_replication_slots ORDER BY 4 DESC;
```

<a id="slot-lag"></a>
### 5.1 `slot_lag_above`: WAL held above the threshold

| Cause | How to tell | Fix |
|---|---|---|
| Pipeline **stopped / paused / disabled** | Status is not `running`; `active = false` | **Resume / Start** if it should run (it catches up, then the alert recovers). If it is not needed any more: **Delete** (drops the slot). Stop keeps the slot on purpose. |
| Pipeline **failed** | Status `failed`; `active = false` | Fix it ([§4](#diagnosis)). Watch the free disk meanwhile. |
| **Sink side down** (target unreachable) | Source connector running, sink failed; Tables tab lag grows | Fix the target. The source keeps reading into Kafka, so the slot normally advances anyway. If it does not, the source connector is failed too. |
| **Captured tables are idle** while the rest of the server writes | `running`, `active = true`, latency "idle", retained WAL grows slowly and steadily | Debezium only confirms WAL when it sees a change for its tables. Turn on the **heartbeat probe** (Latency tab, `latency_probe`, needs a Restart): its writes keep the slot advancing (ADR 0016). |
| **Catch-up** after downtime or an initial load | Retained WAL falling, lag falling | Nothing; the alert recovers. Raise the rule's `forMinutes` if it is noisy after planned work. |
| **Orphan slot** (pipeline deleted with "Keep the replication slot", or created by hand) | The slot is in `pg_replication_slots` but no pipeline owns it (this alert is per pipeline, so orphans only show up in the SQL above) | `SELECT pg_drop_replication_slot('<name>');` once you are sure nothing uses it. |

**Act now** if retained WAL > 50 % of the source's free disk, or free disk < 20 %: stop the
growth (fix or Delete). If it cannot be fixed in time, dropping the slot protects the production
database, but the pipeline then needs a new initial copy ([§5.3](#slot-lost)).

<a id="slot-unreserved"></a>
### 5.2 `slot_wal_at_risk` warning: `wal_status = unreserved`

The slot is past `max_slot_wal_keep_size`. At the next checkpoint PostgreSQL removes the WAL and the
slot becomes `lost`. You have minutes.

- **Fix:** get the pipeline consuming **now** ([§5.1](#slot-lag) causes). If it catches up before the
  checkpoint, `wal_status` returns to `reserved` / `extended` and the alert recovers.
- **Don't:** raise `max_slot_wal_keep_size` on reflex. It only helps if the disk has room, and it
  trades a lost slot for a full disk.

<a id="slot-lost"></a>
### 5.3 Slot lost (`wal_status = lost`, "Replication slot was lost or invalidated")

Changes since the slot's last confirmed position are **gone** from the source. The target must be
copied again, and the **lost slot must be dropped first**. Resync only resets the connector
offsets; it does not touch the slot, and Debezium would reuse the dead slot by name and fail again.

| Pipeline's "Start from" | Route |
|---|---|
| `snapshot_then_stream` (default; Debezium copies the tables) | (1) **Stop** the pipeline (the slot becomes inactive). (2) Drop the lost slot on the source: `SELECT pg_drop_replication_slot('<slot>');`. The name is in `GET $B/profiles/$P/slot`. (3) **Resync…**: offsets reset, the connector creates a new slot, takes a fresh snapshot and streams. "Clear target" is ticked by default; untick it only if the target must keep rows the source no longer has. |
| `earliest_retained` or a custom position (slot-first dump/restore, Option C) | Resync is **refused** here (ADR 0014 §7). (1) **Delete** the pipeline: it drops the lost slot. (2) Repeat the initial copy per [postgres-large-source-cdc.md Option C](postgres-large-source-cdc.md#option-c): create the slot first, dump/restore, then Start from `earliest_retained`. For a small database, a duplicate pipeline with `snapshot_then_stream` is simpler. |

Then run **Verify Record** on the key tables. Plan the copy like a first rollout (night window,
[production-rollout-guideline.md §4](production-rollout-guideline.md#runbook)).

**Prevent a repeat:** keep `slot_lag_above` + `slot_wal_at_risk` rules enabled, and size
`max_slot_wal_keep_size` from the real WAL rate × the longest outage you want to survive.

<a id="no-data"></a>
## 6. Running, but no data or growing lag

| Signal | Cause | Fix |
|---|---|---|
| New pipeline, nothing yet; "Capture topic does not exist yet" | No change on the captured tables yet (log-based capture sends nothing until a row changes) | Make a test change, or turn on the heartbeat probe. |
| `GET $B/profiles/$P/position` is null | Connect has not flushed an offset yet (default every 60 s) | Wait a minute. |
| Position does not move, source writes happen | Source connector failed or paused; or the publication does not include the table | Tables tab → connector issues. Check `SELECT * FROM pg_publication_tables WHERE pubname='dbz_publication';` and add the table (`ALTER PUBLICATION … ADD TABLE …`), then **Restart**. |
| Topic grows, target does not | Sink failed (see its diagnosis), or `sink_error_policy=dlq` is routing rows away ([§8](#dlq)) | [§4](#diagnosis) for the sink. |
| `latency_above`, lag records growing | The target is slow (locks, missing index on the key, vacuum), or there is a load burst | Check target locks and load. Lag is measured end to end; the Latency tab splits it into capture and sink. |
| Latency shows "idle" | Nothing arrived and nothing is waiting | Normal. For an exact number, use the heartbeat probe. |
| **Incremental**: new rows arrive, updates do not | Timestamp column not updated by the application, or the strategy re-reads too short a window | Use a column the app really updates, or *Rolling window* with a wider window (ADR 0004). |
| **Incremental**: deleted rows stay on the target | Hard deletes are **not captured** by any poll strategy | Use log-based or trigger capture, or a scheduled full refresh (`flow.schedule.full_refresh_minutes`). |
| **Trigger capture**: nothing arrives | Triggers missing after a source DDL or restore, or the changelog was pruned before it was read | Pipeline → Edit → Source step: the trigger status per table shows what is missing; install it there (preview, then confirm), or `POST $B/profiles/catalog/source/triggers`. Check `source.changelog_retention_hours`. |

<a id="differences"></a>
## 7. Verify Record shows differences

Run it from pipeline → **Verify Record** (one table per job, read-only on both sides). It reports
*only in source*, *only in target* and *different values*; rows that converge during the scan are
dropped (`resolved_in_flight`).

| Pattern | Likely cause | Fix |
|---|---|---|
| Rows changed during a known window are missing | A forward **reposition** or `latest` start left a gap (ADR 0014) | Re-touch those keys at the source (`UPDATE … SET col = col WHERE key IN (…)`); the upsert makes it safe. A big window: Resync, or a new initial copy for log-position pipelines. |
| A new column is empty / differs everywhere | Source **DDL** (pgoutput does not carry DDL) | Add the column on the target, **Restart**, then re-touch or resync the table. Freeze DDL during rollouts. |
| Rows on a table without PK differ or duplicate | No key / replica identity | `ALTER TABLE … REPLICA IDENTITY FULL` (or add a PK), then resync the table. |
| *Only in target* rows (deleted at source) | Incremental capture ([§6](#no-data)), or the delete was rejected | Clean up by hand or schedule a full refresh. |
| A few scattered rows | Rejected into the DLQ ([§8](#dlq)) or by a target constraint | Fix the cause, re-touch the keys. |

Then run Verify Record again: 0 differences closes the incident.

<a id="dlq"></a>
## 8. `dlq_growth`: the dead-letter queue is growing

Only pipelines with `sink_error_policy: dlq` have one. Rows the target refused go to
`<sink-connector>-dlq` instead of stopping the sink.

1. `curl -s "${H[@]}" $B/profiles/$P/dlq`: topic, retained count, high watermark.
2. Read the reasons from the record headers: `docker exec cdc-message rpk topic consume <dlq-topic> -n 20 -f '%h\n'`
   (exception class and message, original topic/partition/offset).
3. Fix the cause on the target (schema drift, constraint, type, permissions): [§4](#diagnosis) table.
4. Bring the rows back: there is no replay tool yet. **Re-touch the keys at the source**
   (`UPDATE … SET col = col WHERE key IN (…)`), or resync the table. The full procedure is in
   [production-cdc-phase-5-result.md](production-cdc-phase-5-result.md#correction-and-replay-runbook).
5. **Don't** delete the DLQ topic until every offset is accounted for.

<a id="tunnel"></a>
## 9. `tunnel_down`: SSH or WireGuard tunnel down

Everything behind the tunnel is cut off. Connectors fail with "not reachable" and auto-recover
retries them.

- SSH: **Tunnels → SSH** shows `last_error`; **Retry now** skips the 30 s backoff. Message → fix:
  [ssh-tunnel-sources.md#troubleshooting](ssh-tunnel-sources.md#troubleshooting). Cloudflare: a
  session that closes right away = service token or Service Auth policy.
- WireGuard: **Tunnels → WireGuard** shows the handshake age; "connected" = a handshake within
  3 minutes. See [wireguard-sites.md](wireguard-sites.md).
- "gateway unreachable" in the alert = the `cdc-sshtunnel` / `cdc-wireguard` container itself is
  down: `docker logs` and start it. The orchestrator pushes the tunnels to it again within 30 s.
- **After it reconnects:** auto-recover restarts the failed tasks within seconds. Log-based
  pipelines continue from their offsets. **Watch the slot** ([§5.1](#slot-lag)): a long outage is a
  slot-lag event on the source.

<a id="redis"></a>
## 10. `redis_sync_down`: Redis real-time sync stopped

Every restart is a **full snapshot** (BGSAVE fork) on the source (ADR 0022).

| Message | Meaning | Fix |
|---|---|---|
| Down | Sync failed or lost | Redis sync page → job logs. Common: PSYNC refused (managed Redis), auth, `client-output-buffer-limit` disconnect loop ([guideline §2.2](production-rollout-guideline.md#impact)). |
| Auto-restarting | The policy restarts it (Night window: only 00:00–05:00 in `ORCH_TIME_ZONE_OFFSET`) | Nothing, unless a daytime snapshot is acceptable; then start it by hand. |
| Gave up | 3 restarts in 24 h | Find the cause in the job logs first, then **Start** manually, at night. |
| Recovered | Running again | Compare `DBSIZE` source vs target. |

<a id="lifecycle"></a>
## 11. Actions that surprise people

| You did | What really happens |
|---|---|
| **Enable** | Permission to run, not a Start. It resumes only a pipeline that Disable paused; a Draft/Stopped/Failed one stays as it is (B-04). |
| **Disable** on a running pipeline | Pauses it. **The slot keeps WAL** ([§5.1](#slot-lag)). |
| **Stop** | Keeps the slot so it can resume without loss, and WAL builds up meanwhile. Don't leave production pipelines stopped. |
| **Delete** | Removes its connectors and drops its slot. With the source unreachable, it is **refused (409)** and the pipeline is kept, so no slot is orphaned. "Keep the replication slot" leaves the slot behind on purpose. |
| **Resync** → 400 "starts from a log position" | Expected for `earliest_retained` / custom starts. Use Reposition ([below](#reposition)) or the [§5.3](#slot-lost) route. |
| Any action → 409 "in flight" | Another action on this pipeline is still running on this instance. Wait and retry. |

<a id="reposition"></a>
**Reposition** (move a running log-based pipeline to `latest` or a custom LSN, ADR 0014) is in the
**API and MCP only** (`cdc_pipeline_reposition`); the UI has no button yet.

- Forward moves leave a gap: run Verify Record afterwards.
- Postgres cannot go back before the slot's `confirmed_flush_lsn`.

```bash
curl -s "${H[@]}" $B/profiles/$P/position          # current, paste-able position
curl -s "${H[@]}" -X POST $B/profiles/$P/reposition \
  -d '{"start_position":{"mode":"latest"},"clear_target":false}'
```

<a id="alerts-missing"></a>
## 12. An alert should have arrived but did not

1. **Alerts → Deliveries:** was it sent, and what did the channel answer? Each delivery gets up to 4
   attempts with backoff.
2. **Channel → Test** sends a test message. A secret that cannot be decrypted means
   `ORCH_SECRET_KEY` changed or is missing.
3. **Rule:** enabled? Condition right? The filter is a glob on the connector, DLQ topic, pipeline
   or tunnel name, depending on the condition: `prod-*` does not match `orders`.
4. **Cooldown:** a repeat inside the rule's cooldown is suppressed on purpose.
5. **Watcher:** `/ready` `watcher` must be `ok`. A stopped watcher sends no connector alerts.
6. **After an orchestrator restart:** a connector that failed *while it was down* is not reported as
   a `connector_failed` transition (the first poll only takes a baseline). `connector_failed_for`
   still reports it. Slot and tunnel breaches alert again after their hold time.

<a id="escalate"></a>
## 13. Escalate: what to collect

Before escalating to the platform engineer, collect:

- `curl -s "${H[@]}" $B/profiles/$P/investigate > investigate.json` (connectors, offsets, last 100
  pipeline logs, history).
- `curl -s 127.0.0.1:9788/ready`
- `docker logs --since 2h cdc-orchestrator`, `cdc-connect`, and the relevant sidecar.
- The `x-request-id` of a failing API call (browser dev tools → response headers, or `curl -si`).
  With `ORCH_LOG_FORMAT=json`, every log line written for that call has `span.request_id` set to
  it: `docker logs cdc-orchestrator 2>&1 | grep '<id>'`, or filter on that field in OpenObserve.
- `curl -s "${H[@]}" $B/metrics` — slot sizes, tunnel state, notification failures and watcher age
  at the time of the fault (metrics reference: [ADR 0025](adr/0025-json-logs-request-ids-and-metrics.md)).
- The UI times and alert texts.

More detail from Connect for one session (reset it afterwards):

```bash
curl -s "${H[@]}" -X PUT $B/logs/loggers/io.debezium -d '{"level":"DEBUG"}'
curl -s "${H[@]}" -X PUT $B/logs/loggers/io.debezium -d '{"level":"INFO"}'
```

**Before attaching:** logs and investigate output can contain hostnames, table names and row keys.
Redact customer data, and never include `secrets/` files or tokens.

<a id="quirks"></a>
## 14. Known API quirks (open bugs)

From the register in [testing/api-test-plan.md](testing/api-test-plan.md). They mislead more than
they break:

| Bug | You see | Means |
|---|---|---|
| B-06 | 502 creating a topic | The topic already exists (should be 409). |
| B-07 | 200 for a missing topic's metadata, `UNKNOWN_TOPIC_OR_PARTITION` inside `raw` | The topic does not exist. |
| B-08 | 502 for a connector's status | The connector does not exist (should be 404). |
| B-10 | Plain-text 400/422 instead of `{ "error": … }` | Malformed request body. |
| B-12 | `identical: true` mapping with a different target schema accepted | Don't combine them; set `identical: false` when names differ. |
