//! Logs, request ids and the operational metrics added to `/cdc/metrics` (ADR 0025).
//!
//! - `ORCH_LOG_FORMAT=json` writes one JSON object per line (fields flattened, with the
//!   current span), for OpenObserve / Loki / CloudWatch. `text` (default) stays human-readable.
//! - Every HTTP request gets an `x-request-id` (the caller's, or a new UUID). It is returned
//!   on the response and recorded on the request span, so every log line written while serving
//!   the request carries it. Server errors (5xx) are logged at ERROR with method, path, status
//!   and latency; other requests at DEBUG.
//! - Counters and the last slot / tunnel observations live here, so the watchers and the
//!   notifier only record and `/cdc/metrics` only renders. Metrics are per instance and reset on
//!   restart (Prometheus handles counter resets).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderName, Response};
use axum::middleware::Next;
use tower_http::classify::{ServerErrorsAsFailures, ServerErrorsFailureClass, SharedClassifier};
use tower_http::request_id::{
    MakeRequestUuid, PropagateRequestIdLayer, RequestId, SetRequestIdLayer,
};
use tower_http::trace::TraceLayer;
use tracing::Span;

pub const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Logging set-up from `ORCH_LOG_FORMAT` (json | text) and `RUST_LOG`.
pub fn init_logging() {
    let filter = std::env::var("RUST_LOG")
        .unwrap_or_else(|_| "hyper_cdc_orchestrator=info,tower_http=info".to_string());
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    if log_format_is_json(std::env::var("ORCH_LOG_FORMAT").ok().as_deref()) {
        builder
            .json()
            .flatten_event(true)
            .with_current_span(true)
            .with_span_list(false)
            .init();
    } else {
        builder.init();
    }
}

pub fn log_format_is_json(v: Option<&str>) -> bool {
    v.is_some_and(|v| v.trim().eq_ignore_ascii_case("json"))
}

// ── request ids + request logging ───────────────────────────────────────────

pub fn set_request_id_layer() -> SetRequestIdLayer<MakeRequestUuid> {
    SetRequestIdLayer::new(REQUEST_ID, MakeRequestUuid)
}

pub fn propagate_request_id_layer() -> PropagateRequestIdLayer {
    PropagateRequestIdLayer::new(REQUEST_ID)
}

/// An incoming id is kept only when it is short printable ASCII; otherwise it is replaced in
/// the log by "invalid" (the response still echoes what the caller sent).
fn request_id_for_log(req: &Request<Body>) -> String {
    req.extensions()
        .get::<RequestId>()
        .and_then(|id| id.header_value().to_str().ok())
        .filter(|s| !s.is_empty() && s.len() <= 128 && s.chars().all(|c| c.is_ascii_graphic()))
        .unwrap_or("invalid")
        .to_string()
}

type MakeSpan = fn(&Request<Body>) -> Span;
type OnFailure = fn(ServerErrorsFailureClass, Duration, &Span);
type OnResponse = fn(&Response<Body>, Duration, &Span);

fn make_span(req: &Request<Body>) -> Span {
    // Path only: query strings can carry filters with customer data.
    tracing::info_span!(
        "http",
        method = %req.method(),
        path = %req.uri().path(),
        request_id = %request_id_for_log(req),
    )
}

fn on_response(res: &Response<Body>, latency: Duration, _span: &Span) {
    tracing::debug!(
        status = res.status().as_u16(),
        latency_ms = latency.as_millis() as u64,
        "request done"
    );
}

fn on_failure(class: ServerErrorsFailureClass, latency: Duration, _span: &Span) {
    tracing::error!(failure = %class, latency_ms = latency.as_millis() as u64, "request failed");
}

pub fn trace_layer() -> TraceLayer<
    SharedClassifier<ServerErrorsAsFailures>,
    MakeSpan,
    tower_http::trace::DefaultOnRequest,
    OnResponse,
    tower_http::trace::DefaultOnBodyChunk,
    tower_http::trace::DefaultOnEos,
    OnFailure,
> {
    TraceLayer::new_for_http()
        .make_span_with(make_span as MakeSpan)
        .on_response(on_response as OnResponse)
        .on_failure(on_failure as OnFailure)
}

// ── counters ────────────────────────────────────────────────────────────────

/// HTTP responses by status class: index 0 = 1xx … 4 = 5xx.
static HTTP_BY_CLASS: [AtomicU64; 5] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];
static NOTIFY_SENT: AtomicU64 = AtomicU64::new(0);
static NOTIFY_FAILED: AtomicU64 = AtomicU64::new(0);
static AUTO_RECOVER_ATTEMPTS: AtomicU64 = AtomicU64::new(0);

/// Axum middleware: counts every response by status class.
pub async fn count_requests(req: Request, next: Next) -> axum::response::Response {
    let res = next.run(req).await;
    record_http_status(res.status().as_u16());
    res
}

pub fn record_http_status(status: u16) {
    let i = usize::from(status / 100).saturating_sub(1).min(4);
    HTTP_BY_CLASS[i].fetch_add(1, Ordering::Relaxed);
}

/// A notification job finished (after its retries).
pub fn record_notification(ok: bool) {
    if ok {
        NOTIFY_SENT.fetch_add(1, Ordering::Relaxed);
    } else {
        NOTIFY_FAILED.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn record_auto_recover_attempt() {
    AUTO_RECOVER_ATTEMPTS.fetch_add(1, Ordering::Relaxed);
}

// ── last observations ───────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct SlotMetric {
    pub pipeline: String,
    pub slot: String,
    /// `false` = the source could not be read this round (the other fields are then unknown).
    pub read_ok: bool,
    pub exists: bool,
    pub active: bool,
    pub retained_bytes: Option<i64>,
    pub wal_status: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TunnelMetric {
    /// `ssh` / `wireguard`.
    pub kind: &'static str,
    pub name: String,
    pub connected: bool,
}

static SLOTS: Mutex<Vec<SlotMetric>> = Mutex::new(Vec::new());
static TUNNELS: Mutex<Vec<TunnelMetric>> = Mutex::new(Vec::new());

/// Replaces the slot observations (one slot-watch round).
pub fn set_slots(v: Vec<SlotMetric>) {
    *SLOTS.lock().unwrap_or_else(|p| p.into_inner()) = v;
}

/// Replaces the tunnel observations (one tunnel-watch round).
pub fn set_tunnels(v: Vec<TunnelMetric>) {
    *TUNNELS.lock().unwrap_or_else(|p| p.into_inner()) = v;
}

// ── rendering ───────────────────────────────────────────────────────────────

/// Everything [`render`] needs, gathered by `/cdc/metrics`.
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    pub version: String,
    pub http_by_class: [u64; 5],
    pub notify_sent: u64,
    pub notify_failed: u64,
    pub auto_recover_attempts: u64,
    /// Seconds since the watcher's last successful Connect poll (`None` = never).
    pub watcher_last_success_age: Option<u64>,
    /// DLQ topic → high watermark.
    pub dlq_high_watermarks: BTreeMap<String, i64>,
    pub slots: Vec<SlotMetric>,
    pub tunnels: Vec<TunnelMetric>,
}

pub fn snapshot_counters(version: &str) -> Snapshot {
    Snapshot {
        version: version.to_string(),
        http_by_class: std::array::from_fn(|i| HTTP_BY_CLASS[i].load(Ordering::Relaxed)),
        notify_sent: NOTIFY_SENT.load(Ordering::Relaxed),
        notify_failed: NOTIFY_FAILED.load(Ordering::Relaxed),
        auto_recover_attempts: AUTO_RECOVER_ATTEMPTS.load(Ordering::Relaxed),
        slots: SLOTS.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        tunnels: TUNNELS.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        ..Snapshot::default()
    }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn header(out: &mut String, name: &str, kind: &str, help: &str) {
    out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} {kind}\n"));
}

/// Prometheus text for the ADR 0025 metrics.
pub fn render(s: &Snapshot) -> String {
    let mut out = String::new();
    header(&mut out, "cdc_build_info", "gauge", "Orchestrator version.");
    out.push_str(&format!(
        "cdc_build_info{{version=\"{}\"}} 1\n",
        esc(&s.version)
    ));

    header(
        &mut out,
        "cdc_http_responses_total",
        "counter",
        "HTTP responses by status class.",
    );
    for (i, n) in s.http_by_class.iter().enumerate() {
        out.push_str(&format!(
            "cdc_http_responses_total{{class=\"{}xx\"}} {n}\n",
            i + 1
        ));
    }

    header(
        &mut out,
        "cdc_notifications_total",
        "counter",
        "Notification deliveries after retries, by result.",
    );
    out.push_str(&format!(
        "cdc_notifications_total{{result=\"sent\"}} {}\n",
        s.notify_sent
    ));
    out.push_str(&format!(
        "cdc_notifications_total{{result=\"failed\"}} {}\n",
        s.notify_failed
    ));

    header(
        &mut out,
        "cdc_auto_recover_attempts_total",
        "counter",
        "Automatic restarts of failed connector tasks.",
    );
    out.push_str(&format!(
        "cdc_auto_recover_attempts_total {}\n",
        s.auto_recover_attempts
    ));

    if let Some(age) = s.watcher_last_success_age {
        header(
            &mut out,
            "cdc_watcher_last_success_age_seconds",
            "gauge",
            "Seconds since the watcher last polled Kafka Connect successfully.",
        );
        out.push_str(&format!("cdc_watcher_last_success_age_seconds {age}\n"));
    }

    if !s.dlq_high_watermarks.is_empty() {
        header(
            &mut out,
            "cdc_dlq_high_watermark",
            "gauge",
            "High watermark of each pipeline dead-letter topic (grows with every rejected record).",
        );
        for (topic, hw) in &s.dlq_high_watermarks {
            out.push_str(&format!(
                "cdc_dlq_high_watermark{{topic=\"{}\"}} {hw}\n",
                esc(topic)
            ));
        }
    }

    render_slots(&mut out, &s.slots);
    render_tunnels(&mut out, &s.tunnels);
    out
}

fn render_slots(out: &mut String, slots: &[SlotMetric]) {
    if slots.is_empty() {
        return;
    }
    let lbl = |m: &SlotMetric| {
        format!(
            "pipeline=\"{}\",slot=\"{}\"",
            esc(&m.pipeline),
            esc(&m.slot)
        )
    };
    header(
        out,
        "cdc_replication_slot_read_ok",
        "gauge",
        "1 when the slot watcher could read the source this round.",
    );
    for m in slots {
        out.push_str(&format!(
            "cdc_replication_slot_read_ok{{{}}} {}\n",
            lbl(m),
            u8::from(m.read_ok)
        ));
    }
    let known: Vec<&SlotMetric> = slots.iter().filter(|m| m.read_ok).collect();
    header(
        out,
        "cdc_replication_slot_exists",
        "gauge",
        "1 when the pipeline's replication slot exists on the source.",
    );
    for m in &known {
        out.push_str(&format!(
            "cdc_replication_slot_exists{{{}}} {}\n",
            lbl(m),
            u8::from(m.exists)
        ));
    }
    let present: Vec<&&SlotMetric> = known.iter().filter(|m| m.exists).collect();
    header(
        out,
        "cdc_replication_slot_active",
        "gauge",
        "1 when a WAL sender is attached to the slot.",
    );
    for m in &present {
        out.push_str(&format!(
            "cdc_replication_slot_active{{{}}} {}\n",
            lbl(m),
            u8::from(m.active)
        ));
    }
    header(
        out,
        "cdc_replication_slot_retained_bytes",
        "gauge",
        "WAL the slot keeps on the source (current LSN minus restart_lsn).",
    );
    for m in &present {
        if let Some(b) = m.retained_bytes {
            out.push_str(&format!(
                "cdc_replication_slot_retained_bytes{{{}}} {b}\n",
                lbl(m)
            ));
        }
    }
    header(
        out,
        "cdc_replication_slot_wal_status",
        "gauge",
        "1 for the slot's current wal_status (PG 13+).",
    );
    for m in &present {
        if let Some(st) = &m.wal_status {
            out.push_str(&format!(
                "cdc_replication_slot_wal_status{{{},status=\"{}\"}} 1\n",
                lbl(m),
                esc(st)
            ));
        }
    }
}

fn render_tunnels(out: &mut String, tunnels: &[TunnelMetric]) {
    if tunnels.is_empty() {
        return;
    }
    header(
        out,
        "cdc_tunnel_connected",
        "gauge",
        "1 when the SSH / WireGuard tunnel is connected.",
    );
    for t in tunnels {
        out.push_str(&format!(
            "cdc_tunnel_connected{{kind=\"{}\",name=\"{}\"}} {}\n",
            t.kind,
            esc(&t.name),
            u8::from(t.connected)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(pipeline: &str, read_ok: bool, exists: bool, status: Option<&str>) -> SlotMetric {
        SlotMetric {
            pipeline: pipeline.into(),
            slot: format!("cdc_{pipeline}"),
            read_ok,
            exists,
            active: false,
            retained_bytes: exists.then_some(1024),
            wal_status: status.map(Into::into),
        }
    }

    #[test]
    fn log_format_switch() {
        assert!(log_format_is_json(Some("json")));
        assert!(log_format_is_json(Some(" JSON ")));
        assert!(!log_format_is_json(Some("text")));
        assert!(!log_format_is_json(None));
    }

    #[test]
    fn status_classes_are_bucketed_and_clamped() {
        let before: Vec<u64> = (0..5)
            .map(|i| HTTP_BY_CLASS[i].load(Ordering::Relaxed))
            .collect();
        record_http_status(200);
        record_http_status(503);
        record_http_status(999); // nonsense lands in 5xx, never out of bounds
        let after: Vec<u64> = (0..5)
            .map(|i| HTTP_BY_CLASS[i].load(Ordering::Relaxed))
            .collect();
        assert!(after[1] > before[1]);
        assert!(after[4] >= before[4] + 2);
    }

    #[test]
    fn render_core_metrics_always_present() {
        let s = Snapshot {
            version: "1.2.0".into(),
            http_by_class: [0, 10, 0, 2, 1],
            notify_sent: 3,
            notify_failed: 1,
            auto_recover_attempts: 4,
            ..Snapshot::default()
        };
        let out = render(&s);
        assert!(out.contains("cdc_build_info{version=\"1.2.0\"} 1"));
        assert!(out.contains("cdc_http_responses_total{class=\"2xx\"} 10"));
        assert!(out.contains("cdc_http_responses_total{class=\"5xx\"} 1"));
        assert!(out.contains("cdc_notifications_total{result=\"failed\"} 1"));
        assert!(out.contains("cdc_auto_recover_attempts_total 4"));
        // Optional families stay out until there is something to report.
        assert!(!out.contains("cdc_replication_slot"));
        assert!(!out.contains("cdc_tunnel_connected"));
        assert!(!out.contains("cdc_watcher_last_success_age_seconds"));
    }

    #[test]
    fn slot_metrics_only_report_what_is_known() {
        let s = Snapshot {
            slots: vec![
                slot("orders", true, true, Some("extended")),
                slot("gone", true, false, None),
                slot("unreachable", false, false, None),
            ],
            ..Snapshot::default()
        };
        let out = render(&s);
        assert!(out.contains(
            "cdc_replication_slot_read_ok{pipeline=\"unreachable\",slot=\"cdc_unreachable\"} 0"
        ));
        assert!(out.contains(
            "cdc_replication_slot_retained_bytes{pipeline=\"orders\",slot=\"cdc_orders\"} 1024"
        ));
        assert!(out.contains("cdc_replication_slot_wal_status{pipeline=\"orders\",slot=\"cdc_orders\",status=\"extended\"} 1"));
        assert!(out.contains("cdc_replication_slot_exists{pipeline=\"gone\",slot=\"cdc_gone\"} 0"));
        // An unreadable source reports no guesses.
        assert!(!out.contains("cdc_replication_slot_exists{pipeline=\"unreachable\""));
        assert!(!out.contains("retained_bytes{pipeline=\"gone\""));
    }

    #[test]
    fn labels_are_escaped() {
        let s = Snapshot {
            tunnels: vec![TunnelMetric {
                kind: "ssh",
                name: "site \"a\"\\b".into(),
                connected: true,
            }],
            dlq_high_watermarks: [("dlq.x".to_string(), 7)].into_iter().collect(),
            ..Snapshot::default()
        };
        let out = render(&s);
        assert!(
            out.contains(r#"cdc_tunnel_connected{kind="ssh",name="site \"a\"\\b"} 1"#),
            "{out}"
        );
        assert!(out.contains("cdc_dlq_high_watermark{topic=\"dlq.x\"} 7"));
    }
}
