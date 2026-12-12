# ADR 0024 — Replication slot and tunnel alerts, and a real readiness probe

Status: Accepted (built 2026-12-12; unit-tested, not yet run against a production-sized source)
Owner: Wutichai

## Context

The production readiness review (2026-12-12) found two blockers in what the orchestrator notices
by itself:

1. **The disk-full risk had no alert.** A log-based PostgreSQL pipeline's replication slot keeps
   every WAL segment from its restart position. That includes the time the pipeline is stopped:
   Stop keeps the slot on purpose (B-02). It also includes the time the connector is failed or the
   target is down. If nothing consumes, the source disk fills until PostgreSQL stops
   (docs/production-rollout-guideline.md §2.1). Slot size and `wal_status` were checked only when
   someone asked: the readiness check, `GET /profiles/{id}/slot` or MCP `cdc_source_health`. The
   alert conditions (ADR 0015/0016/0022) covered connectors, DLQ, latency and Redis only.
2. **`/health` checked nothing.** It always returned `ok`. Monitors and deploy gates could not
   tell a working orchestrator from one that has lost rqlite or Kafka Connect, or whose watcher has
   stopped (and so sends no alerts at all).

Tunnels had the same gap as slots. An SSH tunnel (ADR 0020) or a WireGuard tunnel (ADR 0010)
going down cut off every pipeline and job behind it, and only a `warn!` line in the log showed it.

## Decision

1. **Three new rule conditions**, evaluated by polling loops next to the Connect watcher. They use
   the same rules, channels, cooldowns and delivery log as ADR 0015:

   | Condition | Loop | Fires when | Filter | `conditionValue` |
   |---|---|---|---|---|
   | `slot_lag_above` | `src/watcher/slot_watch.rs`, every `ORCH_SLOT_WATCH_SECS` (default 60, 15–3600) | the pipeline's slot retains more WAL than the size for `forMinutes` | pipeline name | `{gb: 5, forMinutes: 0}` |
   | `slot_wal_at_risk` | same | `wal_status` = `unreserved` (Warning) or `lost` (Critical; escalates even after the warning) | pipeline name | — |
   | `tunnel_down` | `src/watcher/tunnel_watch.rs`, every 30 s | an SSH or WireGuard tunnel is not connected for `forMinutes` | tunnel name | `{forMinutes: 3}` |

   Each condition fires once per breach and sends one recovery: `slot_lag_recovered`,
   `slot_wal_recovered` or `tunnel_recovered`. The breach state is `src/watcher/breach.rs`: hold
   time, fire once, resolve once.

2. **Slots are read only for pipelines an enabled slot rule matches.** A stack without these rules
   never connects to its sources from this loop. Matching pipelines are read **whatever their
   status** (running, stopped, failed, disabled), because a stopped pipeline's slot is the main
   risk. Each read has a 15 s timeout.

   **An unreachable source leaves the breach state unchanged.** No reading is not a recovery, and
   it is not a new breach either; connector alerts report the outage. A slot that does not exist
   is not a breach, so dropping the slot resolves an open alert.

3. **A tunnel counts as down when the gateway says `connected: false`, when the gateway does not
   answer, or when the gateway does not know the tunnel.** Both gateways keep their tunnels up by
   themselves: SSH reconnects with backoff up to 30 s, and WireGuard sends a keepalive every 25 s
   ("connected" = a handshake within 3 min). The default 3-minute hold therefore rides out a
   normal reconnect. Only tunnels the orchestrator pushes are watched: every WireGuard tunnel, and
   SSH tunnels with a pinned host key.

4. **These events skip the audit log**, so they cannot trigger `pipeline_failed` rules: `on_audit`
   treats any failure with a `profile_id` as a failed pipeline operation. Each event is still
   written to the alert history and the WebSocket feed, like `dlq_growth`, and logged under the
   targets `cdc_slot_watch` / `cdc_tunnel_watch`.

5. **`GET /ready`**: 200 `ready` or 503 `not_ready`, with one entry per check:
   - `persistence`: rqlite answers `SELECT 1` within 3 s. Memory-only mode passes and says so.
   - `kafka_connect`: `GET {connect}/` answers 2xx within 3 s.
   - `watcher`: the Connect watcher's last successful poll is within 3 × `ORCH_POLL_INTERVAL_MS`,
     and never less than 90 s. Before the first successful poll the instance is not ready.

   The endpoint is unauthenticated like `/health`. Its details are short and fixed ("rqlite not
   answering", "Kafka Connect unreachable"); the raw error goes to the log under target
   `cdc_ready`.

6. **`/health` stays liveness only**, and the Compose healthcheck keeps using it. Pointing the
   container healthcheck at `/ready` would mark the orchestrator unhealthy, and fail the deploy
   gate, whenever Kafka Connect is slow to start or down. Restarting the orchestrator fixes neither
   case. External monitors and post-deploy verification should poll `/ready`.

## Consequences

- One `slot_lag_above` rule (for example `*`, 5 GB) and one `slot_wal_at_risk` rule (`*`) cover the
  rollout guideline's abort criteria. The daily manual SQL / MCP check becomes a backup instead of
  the only safeguard.
- With these rules enabled, the orchestrator opens a short connection to each matched PostgreSQL
  source once per interval: one query against `pg_replication_slots`, no table access. The login
  is the pipeline's own source login.
- The breach state is in memory. After an orchestrator restart, a breach that still holds alerts
  again once its hold time has passed. That repeat is wanted here.
- Not covered yet: source **free disk** (PostgreSQL does not expose it over SQL without an
  extension) and persisting the watcher state. Slot and tunnel metrics were added by ADR 0025
  (`ORCH_SLOT_WATCH=all` reads every slot, not only rule-matched ones).

## Alternatives rejected

- **Alert from the readiness check rules (`pg.slot_lag`)**: those run only on demand and use a
  fixed 1 GB on an *inactive* slot. An active slot that falls behind is just as dangerous.
- **Use `/ready` as the container healthcheck**: rejected in decision 6.
- **Treat an unreachable source as "slot at risk"**: it would page on every network blip, and the
  connector alerts already cover that.
