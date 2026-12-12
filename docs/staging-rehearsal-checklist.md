# Staging rehearsal checklist: production rollout dress run

This is the dress run for [production-rollout-guideline.md](production-rollout-guideline.md). It
clears these go/no-go items:

- the staging rehearsal at production size
- the Cloudflare Access tunnel test against the customer's real Access app
- the DLQ malformed-record exit gate (Phase 5)
- proof that the ADR 0024 alerts and `/ready` work on the real stack

**Who:** the engineer who will run the production night, and a second person who keeps the
results sheet (§9) and watches the abort criteria.
**Where:** a staging host, never the production stack.
**How long:** one day for §1–§3, one night window for §4, then a half day for §5–§8.

Every stage ends with a **Pass if** line. Write the measured values into §9 as you go: they become
the production night's plan and abort thresholds. A failed stage stops the rehearsal. Fix the
cause, then repeat that stage.

- [0. Ground rules](#rules)
- [1. Staging environment](#env)
- [2. Platform: deploy, `/ready`, channels, alert rules](#platform)
- [3. Source readiness (day)](#readiness)
- [4. PostgreSQL initial load, Option C (night)](#night)
- [5. Verify and steady state (day 1)](#verify)
- [6. DLQ exit gate](#dlq)
- [7. Tunnels: Cloudflare Access and `tunnel_down`](#tunnel)
- [8. Redis real-time sync](#redis)
- [9. Results sheet and sign-off](#results)

---

<a id="rules"></a>
## 0. Ground rules

- [ ] **Staging data is customer data.** A production-sized copy gets production handling: no
      copies on laptops, no screenshots of rows in chat, drop it when the rehearsal ends.
- [ ] **Same release as production.** Staging runs the exact image digests planned for production
      (`env/production.images.env` from `./deploy.sh images <version>`). A rehearsal on other images
      proves nothing.
- [ ] **No step in this checklist touches the production source**, except the read-only readiness
      check in §3 when there is no staging copy. Run that check only with the customer's consent.
- [ ] **Shell variables used below.** Run them in the staging deploy folder:

```bash
B=http://127.0.0.1:9788/cdc                       # orchestrator (loopback on the staging host)
TOKEN=$(cat secrets/production/orch_api_token)     # never echo it
H=(-H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json')
```

<a id="env"></a>
## 1. Staging environment

| # | Item | Done |
|---|---|---|
| 1.1 | Staging host = a copy of the `deployments/cdc-orchestrator` folder on its **own** host, with the same `env/production.env` except hostnames, URLs and its own `secrets/` (`./secrets.sh`). One environment per Docker host. | [ ] |
| 1.2 | **Source copy at production size**: a restore of a recent production backup, or `pg_basebackup`, on a server of the same class as production (same PG major version, comparable disk and IOPS). A small sample does not count. | [ ] |
| 1.3 | **Write load on the source copy** close to production's peak WAL rate. Use the customer's app replay or a `pgbench -f` script on the real tables. Without it the WAL and catch-up numbers are meaningless. | [ ] |
| 1.4 | Production-like PG settings on the copy: `wal_level=logical`, the planned `max_slot_wal_keep_size`, `max_replication_slots`, `max_wal_senders`, the same `pg_hba.conf` method for the CDC login. | [ ] |
| 1.5 | Target server sized like production's target. | [ ] |
| 1.6 | Redis source copy: same version and `maxmemory`, filled with a production RDB, and a write load running. | [ ] |
| 1.7 | Network path like production: if production goes through Cloudflare Access or SSH, staging goes through it too (§7). | [ ] |
| 1.8 | Host clock and `ORCH_TIME_ZONE_OFFSET` (e.g. `+07:00`) set; the night window in §8 depends on it. | [ ] |

**Pass if:** every row is ticked. Record the source size, peak WAL rate and hardware in §9.

<a id="platform"></a>
## 2. Platform: deploy, `/ready`, channels, alert rules

**2.1 Deploy and preflight**

```bash
./deploy.sh images <version>      # pins digests into env/production.images.env
./deploy.sh preflight
./deploy.sh                       # up
./deploy.sh status
ORCH_BASE_URL=http://127.0.0.1:9788 ORCH_API_TOKEN="$TOKEN" \
  ~/path/to/cdc-orchestrator/scripts/soak-test.sh      # API smoke: health, auth, metrics
```

**2.2 Readiness probe (ADR 0024)**

```bash
curl -s -w ' HTTP %{http_code}\n' http://127.0.0.1:9788/ready   # expect status=ready, HTTP 200
docker stop cdc-connect                                          # staging only
sleep 100; curl -s -w ' HTTP %{http_code}\n' http://127.0.0.1:9788/ready
#   expect HTTP 503, kafka_connect=fail, then watcher=fail once its 90 s window passes
docker start cdc-connect; sleep 60; curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:9788/ready   # 200
```

**2.3 Alert channels.** Under Alerts → Channels, create the customer's real on-call channel (LINE,
Slack, Teams, e-mail …) and click **Test**. Confirm the on-call person received it.

**2.4 Alert rules.** Create these under Alerts → Rules, all sending to that channel. They are the
production rule set, so write the exact values into §9.

| Rule | Condition | Value | Filter |
|---|---|---|---|
| Slot WAL high | Replication slot WAL above … (`slot_lag_above`) | **Rehearsal: 1 GB** (lower than the dump's expected WAL, so it fires in §4). Production: see §9 | the pipeline |
| Slot at risk | Replication slot at risk or lost (`slot_wal_at_risk`) | — | the pipeline |
| Connector failed | `connector_failed` + `connector_recovered` | — | `*` |
| Still failed | `connector_failed_for` | 10 min | `*` |
| Pipeline action failed | `pipeline_failed` | — | `*` |
| Latency | `latency_above` | 60 s for 5 min | the pipeline |
| DLQ | `dlq_growth` | — | `*` |
| Redis sync | `redis_sync_down` | — | the Redis profile |
| Tunnel | `tunnel_down` (only if a tunnel is used) | 3 min | the tunnel |

**Pass if:** `/ready` returns 200, flips to 503 with Connect stopped, and returns to 200; the
channel test arrived; all rules are saved and enabled.

<a id="readiness"></a>
## 3. Source readiness (day)

Details: [postgres-large-source-cdc.md §Step 0](postgres-large-source-cdc.md#readiness).

- [ ] Pipeline wizard → Source → Capture mode *Logical* → **Check source** (or
      `POST $B/profiles/catalog/source/readiness`). Every `fail` is fixed; `unknown` items are
      confirmed by a DBA.
- [ ] Tables without a primary key → `REPLICA IDENTITY FULL` or a PK, **before** the dump.
- [ ] Measure the **peak WAL rate**: run the query twice, one hour apart, at peak:
      ```sql
      SELECT now(), pg_current_wal_lsn();   -- rate = pg_wal_lsn_diff(lsn2, lsn1) / 3600 s
      ```
- [ ] Free disk on the source's WAL volume: `df -h` on the server, or ask the DBA.
- [ ] Compute **slot cap** `max_slot_wal_keep_size ≥ WAL rate × (dump + restore time) × 2`, and keep
      it below the free disk. Use your best guess for the times now and correct them after §4.
- [ ] Freeze DDL on the source copy from the slot creation in §4 until §5 is done.

**Pass if:** readiness says `ready: true`, and §9 has the WAL rate, free disk and planned cap.

<a id="night"></a>
## 4. PostgreSQL initial load, Option C (night)

Follow the production night's timetable ([guideline §4](production-rollout-guideline.md#runbook))
exactly. **Time every step** and keep a 15-minute log of the monitoring values in §9.

| Time | Step | Record |
|---|---|---|
| T0 | Pre-check: `/ready` 200, disk headroom, backup exists, on-call ready | — |
| T0+5 | Save the pipeline (`source_to_target`, `connection.slot` set, **not started**). Create the publication and the slot (`pg_create_logical_replication_slot('<slot>','pgoutput')`). | slot LSN |
| T0+10 | Start the pg_dump: Copy & Sync → pg_dump, mode `dump_restore`, `-j 2` on the source side; or `pg_dump -Fd -j 2` at the site for a tunnelled source ([large dump over SSH](postgres-large-source-cdc.md#large-dump-over-ssh)) | start time |
| every 15 min | Source CPU, I/O wait, free disk, app latency; slot retained (`GET $B/profiles/$P/slot`); oldest transaction age | §9 log |
| — | **Alert check:** the 1 GB `slot_lag_above` rule fires while the slot waits for the dump. Note when the WAL crossed 1 GB and when the message arrived. | fire time |
| dump done | Restore on the target, indexes and FKs last | dump duration, restore duration |
| restore done | Set `start_position: {"mode": "earliest_retained"}`, then `POST $B/profiles/$P/actions/start` | catch-up start |
| catch-up | Watch `GET $B/profiles/$P/latency` and `GET $B/profiles/$P/tables/sync-status` until the lag is near zero | catch-up duration |
| — | **Alert check:** a `slot_lag_above` **recovery** arrives once the retained WAL drops below 1 GB | recovery time |

**Abort drill (do it once, deliberately).** Pick one point during the dump and practise the
05:00 hard stop:

1. Cancel the dump.
2. **Delete** the pipeline. It drops the slot; the dialog shows the WAL freed.
3. Confirm with `SELECT * FROM pg_replication_slots`.

Then start the night again from T0+5 (on the same night if time allows, otherwise the next one).

**Pass if:**

- the load finished inside the window, with headroom;
- source CPU and I/O stayed under the agreed abort limits;
- the slot's peak retained WAL stayed below 50 % of free disk;
- no `wal_status` other than `reserved` / `extended` was seen;
- the slot alert and its recovery both arrived;
- the abort drill freed the slot.

<a id="verify"></a>
## 5. Verify and steady state (day 1)

- [ ] `GET $B/profiles/$P/position` advances while the source takes writes.
- [ ] **Verify Record** (pipeline → Verify Record tab, or `POST $B/profiles/$P/record-diff` with
      `{"table":"schema.table","compare_all_columns":true}`) on the key tables, including the
      largest: **0 differences**. Record how long the largest table's diff took.
- [ ] Source load back to normal; the slot's retained WAL stays small (< 1 GB) at peak.
- [ ] **Failure drills.** Run each one on its own and record the alert and the recovery time:

| Drill | Do (staging only) | Expect |
|---|---|---|
| Connect restart | `docker restart cdc-connect` | Pipeline back to running without a re-copy; `/ready` dips, then returns 200 |
| Orchestrator restart | `docker restart cdc-orchestrator` | Pipelines keep their status; no duplicate start |
| Target down | Stop the target DB for 15 min | `connector_failed` (sink), WAL grows, auto-recover clears it after the target returns, `connector_recovered`. If the retained WAL passes the rule's size: slot alert + recovery |
| Stopped pipeline | **Stop** the pipeline for 30 min under write load | The slot is kept and its WAL grows: `slot_lag_above` fires with a lower temporary rule (e.g. 0.2 GB); Resume catches up |
| Slot cap | `max_slot_wal_keep_size` is **server-wide**, so never lower it on the rehearsal source. Use a throwaway Postgres (e.g. a `postgres` container with `-c wal_level=logical -c max_slot_wal_keep_size=1MB`) with a scratch pipeline that is saved but not started. Then write ~64 MB, run `CHECKPOINT` | `slot_wal_at_risk` critical (`lost`) within one slot-watch interval. Then **practise the recovery** from [troubleshooting-runbook.md §5.3](troubleshooting-runbook.md#slot-lost) (Stop → drop the slot → Resync, with `snapshot_then_stream`) and confirm it streams again. Then delete the scratch pipeline and the container |

**Pass if:** 0 differences, every drill recovered without a new initial copy (except the slot cap
drill, by design), and every expected alert arrived.

<a id="dlq"></a>
## 6. DLQ exit gate

This is the Phase 5 exit gate ([phase 5](production-cdc-phase-5-result.md#remaining-exit-gate)).
It must pass before any production pipeline uses `sink_error_policy: dlq`. Run it on **two
scratch pipelines** over one small scratch table, one per policy, with the production converters
and the production target constraints. The test record is one the target refuses, which is what
real rejections look like.

**Setup**

```sql
-- source copy
CREATE TABLE rehearsal.dlq_probe (id int PRIMARY KEY, note text NOT NULL);
-- target: the table the sink writes, plus a constraint the source does not have
ALTER TABLE <target_schema>.dlq_probe ADD CONSTRAINT rehearsal_reject CHECK (note <> 'REJECT-ME');
```

**Test (each pipeline)**: one source transaction, rows good / bad / good:

```sql
BEGIN; INSERT INTO rehearsal.dlq_probe VALUES (1,'ok-1'), (2,'REJECT-ME'), (3,'ok-3'); COMMIT;
```

| Check | `fail_fast` pipeline | `dlq` pipeline |
|---|---|---|
| Sink task state | FAILED, `connector_failed` alert arrives | RUNNING |
| Rows 1 and 3 on the target | Record what happened (batch semantics) | **Both present.** If a whole batch landed in the DLQ instead, record it: it changes the replay plan |
| `GET $B/profiles/$P/dlq` | topic not created / count 0 | `messages_count` = number of rejected records, high watermark advanced |
| `dlq_growth` alert | — | arrives, subject = the DLQ topic |
| Context headers | — | `docker exec cdc-message rpk topic consume <dlq-topic> -n 5 -f '%h\n'` shows the original topic, partition, offset, connector and exception class/message |
| Later rows | Insert row 4: stays queued until fixed | Insert row 4: arrives |

**Correction and replay**

1. Fix the cause: `ALTER TABLE … DROP CONSTRAINT rehearsal_reject`.
2. `fail_fast`: restart the sink task. Row 2, then row 4, arrive in order.
3. `dlq`: there is **no replay tool yet** ([phase 5 runbook](production-cdc-phase-5-result.md#correction-and-replay-runbook)
   steps 4–6 need a checkpointed replay consumer). Rehearse the workaround: re-touch the rejected
   keys at the source, e.g. `UPDATE rehearsal.dlq_probe SET note = note WHERE id IN (…)` with the
   keys taken from the DLQ, and confirm they arrive. The upsert is idempotent. Keep the DLQ topic
   until every offset is accounted for.

**Pass if:** both policies behave as in the table, and the workaround brings the target back to
the source state (Verify Record on `dlq_probe`: 0 differences).

**Decide and write into §9:** production stays `fail_fast` (default), or `dlq` is allowed and the
re-touch workaround is accepted until a replay tool exists. Drop both scratch pipelines (this
drops their slots) and the scratch tables afterwards.

<a id="tunnel"></a>
## 7. Tunnels: Cloudflare Access and `tunnel_down`

Skip this stage if production reaches the source directly. Site setup and errors:
[ssh-tunnel-sources.md](ssh-tunnel-sources.md).

- [ ] The customer's real Access application is used, with a **Service Auth** policy for our
      service token. A test app does not count.
- [ ] `GET $B/ssh-tunnels/capability` → `configured: true, reachable: true`, and `cloudflared` has a
      version.
- [ ] Test SSH, compare the fingerprint with the one the site reads from its host key, then pin
      it; this step is never skipped.
- [ ] `POST $B/ssh-tunnels/<id>/probe` to the database host:port **as seen from the SSH server**
      succeeds.
- [ ] Throughput: time a 1 GB `pg_dump` through the tunnel. It decides between dumping through the
      tunnel and dumping at the site ([large dump over SSH](postgres-large-source-cdc.md#large-dump-over-ssh)).
- [ ] Run §4's catch-up through the tunnel for at least one hour at peak write load; latency stays
      under the agreed limit.
- [ ] **Outage drill:**
  1. Have the site stop its `cloudflared`, or revoke the service token, for 10 minutes.
  2. Expect the `tunnel_down` alert after about 3–3.5 min; connector failures, if any, are
     alerted too.
  3. Have the site restore it. Expect the `tunnel_down` recovery, auto-recover restarting the
     tasks, and the pipeline catching up from its offset with no re-copy.
  4. Run Verify Record on one key table: 0 differences.

**Pass if:** every box is ticked and the outage drill recovered on its own.

<a id="redis"></a>
## 8. Redis real-time sync

Details: [guideline §2.2](production-rollout-guideline.md#impact) and ADR 0022.

- [ ] `PSYNC` is allowed on the source (a managed Redis usually blocks it, which stops the plan).
- [ ] Buffers raised before the first sync: `client-output-buffer-limit replica 1gb 512mb 120`,
      `repl-backlog-size 256mb`.
- [ ] Start the sync at night. Record `INFO memory` (`used_memory`, host free RAM) and
      `INFO stats` → `latest_fork_usec` during the snapshot.
- [ ] Reaches the live stream; `DBSIZE` on source vs target is close when sampled at the same
      time.
- [ ] Profile auto-restart = **Night window**. **Day drill:** `docker restart cdc-redisshake`
      during the day. Expect a `redis_sync_down` alert, **no restart during the day**, and the
      restart (a new snapshot) inside the night window.
- [ ] Note the "gave up" behaviour from ADR 0022 (3 restarts in 24 h) in the on-call notes.

**Pass if:** the snapshot stayed inside the memory limit, `latest_fork_usec` < 500 ms, no
full-sync loop happened, and the day drill behaved as above.

<a id="results"></a>
## 9. Results sheet and sign-off

Copy this section into the rehearsal ticket and fill it in. Leave nothing blank: write "n/a" with
a reason.

**Environment**

| Item | Value |
|---|---|
| Release / image manifest | |
| Source: PG version, size, largest table, hardware | |
| Peak WAL rate (MB/h) | |
| Source WAL volume free disk | |
| `max_slot_wal_keep_size` used | |
| Path (direct / SSH / Cloudflare Access) | |

**Timings (§4)**

| Step | Start | End | Duration |
|---|---|---|---|
| Slot created (LSN) | | | |
| pg_dump | | | |
| Restore | | | |
| Catch-up to lag ≈ 0 | | | |
| Verify Record, largest table | | | |

**Peaks during the night (§4)**

| Signal | Peak | Abort limit | OK? |
|---|---|---|---|
| Source CPU | | | |
| Source I/O wait | | | |
| Source free disk (lowest) | | < 20 % stop dump · < 10 % drop slot | |
| Slot retained WAL | | < 50 % free disk | |
| App latency regression | | none sustained | |
| Oldest transaction age | | | |

**Alerts seen**

| Alert | Fired at | Arrived at | Recovery at | OK? |
|---|---|---|---|---|
| `slot_lag_above` (§4) | | | | |
| `slot_wal_at_risk` warning / lost (§5 scratch) | | | | |
| `connector_failed` / recovered (§5 target down) | | | | |
| `dlq_growth` (§6) | | | | |
| `tunnel_down` / recovered (§7) | | | | |
| `redis_sync_down` (§8) | | | | |
| `/ready` 503 → 200 (§2.2) | | | | |

**Production values derived from this rehearsal**

| Decision | Value |
|---|---|
| Night window start / hard stop | |
| `max_slot_wal_keep_size` for production | |
| `slot_lag_above` threshold for production (≈ peak retained WAL in §5 steady state × 3, and below 25 % of free disk) | |
| pg_dump location and `-j` | |
| `sink_error_policy` for production (`fail_fast` / `dlq` + re-touch workaround) | |
| Redis auto-restart policy and window | |

**Sign-off.** Each name confirms that every stage passed, or lists the exceptions it accepts.

| Role | Name | Date | Exceptions accepted |
|---|---|---|---|
| Engineer running production night | | | |
| Second / on-call | | | |
| Customer DBA | | | |

After sign-off, tick the matching go/no-go boxes in
[production-rollout-guideline.md §1](production-rollout-guideline.md#verdict) and set the rule
thresholds to the production values above.
