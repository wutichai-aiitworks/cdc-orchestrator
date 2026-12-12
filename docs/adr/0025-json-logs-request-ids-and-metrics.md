# ADR 0025 — JSON logs, request ids and operational metrics

Status: Accepted (built 2026-12-12; unit-tested and smoke-tested locally, not yet scraped in production)
Owner: Wutichai

## Context

The production readiness review (2026-12-12) listed three gaps that slow down an on-call engineer:

1. **Logs were plain text only.** OpenObserve, Loki and CloudWatch can index text logs only by full
   text search. Filtering by pipeline, connector or level needs one field per key.
2. **A failing API call could not be traced to its log lines.** The UI showed an error, but nothing
   tied that error to what the orchestrator logged while serving it.
3. **`/cdc/metrics` showed only connector counts, watcher errors and latency.** The new slot and
   tunnel watchers (ADR 0024) only alerted, and nothing graphed. A Prometheus server could not
   show slot growth over a night, tunnel flaps, failing notification channels, or a stalled
   watcher.

## Decision

1. **`ORCH_LOG_FORMAT=json|text`** (default `text`; production `json`). JSON mode writes one object
   per line. Event fields are flattened to the top level, and the current span is nested under
   `span`. `RUST_LOG` filters as before. Implementation: `src/telemetry.rs::init_logging`.

2. **Every HTTP request has an `x-request-id`.** If the caller sends one, it is kept; otherwise
   the orchestrator generates a UUID. The id is returned on the response, and it is recorded on
   the request span (`method`, `path`, `request_id`), so every log line written while serving the
   request carries it. Notes:
   - The span records the **path only**: query strings can carry filters with customer data.
   - In the log, an incoming id that is not printable ASCII of at most 128 characters is shown
     as `invalid`.
   - A 5xx response is logged at ERROR, with its latency. Other requests are logged at DEBUG
     (target `tower_http`).

   Layer order in `main.rs`: set id → propagate → trace → count. In axum, the layer added last is
   the outermost.

3. **New metrics on `GET /cdc/metrics`** (bearer auth, like the rest of `/cdc`). They are rendered
   by the pure function `telemetry::render` and covered by unit tests:

   | Metric | Type | Labels | Source |
   |---|---|---|---|
   | `cdc_build_info` | gauge (1) | `version` | Cargo version |
   | `cdc_http_responses_total` | counter | `class` (1xx–5xx) | middleware; by class only, so the number of series stays fixed |
   | `cdc_notifications_total` | counter | `result` (sent / failed) | `notify::deliver`, counted after its retries (up to 4 attempts). The channel "Send test" is not counted |
   | `cdc_auto_recover_attempts_total` | counter | — | each automatic task restart (`watcher/auto_recover.rs`) |
   | `cdc_watcher_last_success_age_seconds` | gauge | — | time since the Connect watcher's last successful poll (absent before the first one) |
   | `cdc_dlq_high_watermark` | gauge | `topic` | high watermark of each DLQ topic, as last seen by the DLQ check |
   | `cdc_replication_slot_read_ok` | gauge | `pipeline`, `slot` | 1 when the slot watcher could read the source this round |
   | `cdc_replication_slot_exists` | gauge | `pipeline`, `slot` | only when the read succeeded |
   | `cdc_replication_slot_active` | gauge | `pipeline`, `slot` | only for an existing slot |
   | `cdc_replication_slot_retained_bytes` | gauge | `pipeline`, `slot` | WAL kept (current LSN − `restart_lsn`) |
   | `cdc_replication_slot_wal_status` | gauge (1) | `pipeline`, `slot`, `status` | PG 13+ |
   | `cdc_tunnel_connected` | gauge | `kind` (ssh / wireguard), `name` | tunnel watcher, every 30 s |

   The existing `cdc_connectors_total`, `cdc_watcher_errors_total`, `cdc_alert_history_entries` and
   `cdc_pipeline_*` latency metrics are unchanged.

4. **Which pipelines the slot watcher reads: `ORCH_SLOT_WATCH=rules|all|off`.**
   - `rules` (default) keeps ADR 0024: only pipelines an enabled slot rule matches.
   - `all` reads every logical PostgreSQL pipeline, so each slot has metrics even without a rule.
     Production uses `all`. The cost is one `pg_replication_slots` query per pipeline every
     `ORCH_SLOT_WATCH_SECS`, with the pipeline's own source login.
   - `off` reads none: no slot alerts and no slot metrics.

   Alerts still fire only for pipelines a rule matches. An unreadable source reports
   `read_ok 0` and nothing else, so a graph never shows a guessed value.

5. **The tunnel watcher observes the gateways every round** when a gateway is configured. These
   are two local HTTP calls. It evaluates `tunnel_down` alerts only when such a rule exists.

6. Counters and the last observations are process-local statics in `telemetry.rs`. The watchers
   and the notifier only record; `/cdc/metrics` only renders. They reset on restart, which
   Prometheus `rate()` / `increase()` handle.

## Consequences

- Example queries:
  - Slot growth: `max by (pipeline) (cdc_replication_slot_retained_bytes) > 5e9`
  - Unreadable source: `cdc_replication_slot_read_ok == 0`
  - Slot at risk: `cdc_replication_slot_wal_status{status=~"unreserved|lost"}`
  - Tunnel down: `cdc_tunnel_connected == 0`
  - Channels failing: `increase(cdc_notifications_total{result="failed"}[1h]) > 0`
  - Watcher stalled: `cdc_watcher_last_success_age_seconds > 300`
  - Server errors: `rate(cdc_http_responses_total{class="5xx"}[5m]) > 0`
  - Retry storm: `increase(cdc_auto_recover_attempts_total[1h]) > 10`

  Alert rules (ADR 0015/0024) stay the primary paging path. Use these queries for graphs, and for
  a second, independent alert path that still works if the orchestrator's own notifications fail.
- A failed request can be found from its `x-request-id`. Search the JSON logs for
  `span.request_id = "<id>"`.
- Pipeline and tunnel names become label values. They are operator-chosen names, not row data.
- Label cardinality is bounded by the number of pipelines, tunnels and DLQ topics. The DLQ map is
  never pruned: a deleted pipeline's `cdc_dlq_high_watermark` series stays until the next restart.
- Not done: OpenTelemetry traces, per-route HTTP histograms, and request ids in the outbound
  calls to Connect or the sidecars.

## Alternatives rejected

- **The `prometheus` / `metrics` crates.** About 20 series, rendered by hand, already match how
  `ops::metrics` and `latency::prometheus` work. A registry would add a dependency and a second
  style.
- **HTTP metrics per route and per status.** Route templates are not available in a plain `from_fn`
  layer without `MatchedPath` plumbing. A status class is enough to alert on 5xx. The per-request
  detail is in the logs, with the request id.
- **JSON by default everywhere.** Local `docker logs` reading is easier in text; the format is a
  per-environment choice.
