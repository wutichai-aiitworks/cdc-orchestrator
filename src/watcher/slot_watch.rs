//! Replication slot watcher (ADR 0024): alerts before a log-based PostgreSQL pipeline's slot
//! fills the source disk.
//!
//! A logical slot keeps every WAL segment from its restart position, also while the pipeline is
//! stopped (Stop keeps the slot on purpose, B-02) or its connector is failed. That is the one way
//! CDC can stop a production database (docs/production-rollout-guideline.md §2.1), so it is
//! polled here instead of waiting for someone to run the readiness check.
//!
//! - `slot_lag_above` `{gb, forMinutes}`: retained WAL above the size.
//! - `slot_wal_at_risk`: `wal_status` is `unreserved` (warning: about to pass
//!   `max_slot_wal_keep_size`) or `lost` (critical: invalidated, CDC needs a new initial copy).
//!
//! Only pipelines matched by an enabled rule are read, so a stack without these rules never
//! connects to its sources from here. An unreachable source leaves the breach state as it was:
//! connector alerts report the outage, and a guess either way would be wrong.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use tokio::time::MissedTickBehavior;

use super::breach::{Breaches, Change};
use super::rules;
use crate::config::SlotWatchMode;
use crate::models::{AlertRule, CdcAlertPayload, CdcProfile, HistoryEntry};
use crate::notify::render::{NotificationEvent, Severity};
use crate::replication_slot::{pretty_bytes, SlotReading};
use crate::telemetry::SlotMetric;
use crate::AppState;

pub const LAG: &str = "slot_lag_above";
pub const AT_RISK: &str = "slot_wal_at_risk";
/// One source that does not answer must not hold up the others for long.
const READ_TIMEOUT: Duration = Duration::from_secs(15);

static BREACHES: Mutex<Option<Breaches>> = Mutex::new(None);

pub fn spawn(state: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut iv = tokio::time::interval(state.config.slot_watch_interval);
        iv.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            iv.tick().await;
            tick(&state).await;
        }
    })
}

/// One alert or recovery to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub rule_id: String,
    pub condition: &'static str,
    pub severity: Severity,
    pub title: String,
    pub summary: String,
    pub to: String,
}

fn is_at_risk(status: Option<&str>) -> bool {
    matches!(status, Some("unreserved" | "lost"))
}

/// One pipeline's slot as seen this round.
struct Seen<'a> {
    pipeline: &'a str,
    subject_key: &'a str,
    reading: Option<&'a SlotReading>,
    now: Instant,
}

impl Seen<'_> {
    fn retained(&self) -> i64 {
        self.reading.and_then(|r| r.retained_bytes).unwrap_or(0)
    }
    fn status(&self) -> Option<&str> {
        self.reading.and_then(|r| r.wal_status.as_deref())
    }
    fn slot(&self) -> &str {
        self.reading
            .map(|r| r.slot_name.as_str())
            .unwrap_or("(no slot)")
    }
}

/// Decides what to send for one pipeline's slot reading (`None` = the slot does not exist,
/// which is not a breach: there is nothing holding WAL). Pure, so the rules are unit-tested.
pub fn assess(
    breaches: &mut Breaches,
    rules_matched: &[&AlertRule],
    pipeline: &str,
    subject_key: &str,
    reading: Option<&SlotReading>,
    now: Instant,
    observed: &mut HashSet<(String, String)>,
) -> Vec<Outcome> {
    let seen = Seen {
        pipeline,
        subject_key,
        reading,
        now,
    };
    let mut out = Vec::new();
    for rule in rules_matched {
        match rules::normalize_condition(&rule.condition_type) {
            LAG => out.extend(assess_lag(breaches, rule, &seen, observed)),
            AT_RISK => out.extend(assess_at_risk(breaches, rule, &seen, observed)),
            _ => {}
        }
    }
    out
}

fn assess_lag(
    breaches: &mut Breaches,
    rule: &AlertRule,
    seen: &Seen,
    observed: &mut HashSet<(String, String)>,
) -> Option<Outcome> {
    let (limit, mins) = rules::slot_lag_threshold(rule);
    let key = (rule.id.clone(), seen.subject_key.to_string());
    observed.insert(key.clone());
    let hold = Duration::from_secs(u64::from(mins) * 60);
    let retained = seen.retained();
    let measured = format!(
        "Slot {} keeps {} of WAL on the source (threshold {})",
        seen.slot(),
        pretty_bytes(retained),
        pretty_bytes(limit)
    );
    let pipeline = seen.pipeline;
    let (condition, severity, title, summary) =
        match breaches.update(key, retained > limit, hold, seen.now)? {
            Change::Fired => (
                LAG,
                Severity::Warning,
                format!("Replication slot WAL growing: {pipeline}"),
                format!(
                "{measured}. The source disk fills until PostgreSQL stops if this keeps growing: \
                     start or fix the pipeline so it consumes, or delete it to drop the slot."
            ),
            ),
            Change::Resolved => (
                "slot_lag_recovered",
                Severity::Resolved,
                format!("Replication slot WAL back under the threshold: {pipeline}"),
                if seen.reading.is_some() {
                    measured
                } else {
                    "The slot no longer exists (dropped): it keeps no WAL on the source."
                        .to_string()
                },
            ),
        };
    Some(Outcome {
        rule_id: rule.id.clone(),
        condition,
        severity,
        title,
        summary,
        to: pretty_bytes(retained),
    })
}

fn assess_at_risk(
    breaches: &mut Breaches,
    rule: &AlertRule,
    seen: &Seen,
    observed: &mut HashSet<(String, String)>,
) -> Vec<Outcome> {
    let warn_key = (rule.id.clone(), format!("{}/unreserved", seen.subject_key));
    let lost_key = (rule.id.clone(), format!("{}/lost", seen.subject_key));
    observed.insert(warn_key.clone());
    observed.insert(lost_key.clone());
    let status = seen.status();
    // `lost` escalates even when `unreserved` was already reported.
    let lost_change = breaches.update(lost_key, status == Some("lost"), Duration::ZERO, seen.now);
    let warn_change = breaches.update(warn_key, is_at_risk(status), Duration::ZERO, seen.now);
    let (pipeline, slot) = (seen.pipeline, seen.slot());
    let outcome = |condition, severity, title: String, summary: String, to: &str| Outcome {
        rule_id: rule.id.clone(),
        condition,
        severity,
        title,
        summary,
        to: to.to_string(),
    };
    let mut out = Vec::new();
    if lost_change == Some(Change::Fired) {
        out.push(outcome(
            AT_RISK,
            Severity::Critical,
            format!("Replication slot lost: {pipeline}"),
            format!(
                "Slot {slot} passed max_slot_wal_keep_size and was invalidated (wal_status = lost). \
                 Changes since then are gone from the source: this pipeline needs a new initial copy."
            ),
            "lost",
        ));
    } else if warn_change == Some(Change::Fired) {
        out.push(outcome(
            AT_RISK,
            Severity::Warning,
            format!("Replication slot about to be invalidated: {pipeline}"),
            format!(
                "Slot {slot} has wal_status = unreserved and keeps {}: it is past \
                 max_slot_wal_keep_size and will be lost at the next checkpoint unless the pipeline catches up.",
                pretty_bytes(seen.retained())
            ),
            "unreserved",
        ));
    }
    if warn_change == Some(Change::Resolved) {
        let shown = match (status, seen.reading) {
            (Some(s), _) => s,
            (None, Some(_)) => "unknown",
            (None, None) => "slot absent",
        };
        out.push(outcome(
            "slot_wal_recovered",
            Severity::Resolved,
            format!("Replication slot no longer at risk: {pipeline}"),
            format!("Slot {slot}: wal_status = {shown}"),
            shown,
        ));
    }
    out
}

async fn tick(state: &AppState) {
    let mode = state.config.slot_watch_mode;
    if mode == SlotWatchMode::Off {
        clear();
        return;
    }
    let rules_all = match rules::load_enabled_rules(state).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(target: "cdc_watcher", error = %e, "slot watch: cannot load rules");
            return;
        }
    };
    let slot_rules: Vec<AlertRule> = rules_all
        .into_iter()
        .filter(|r| matches!(rules::normalize_condition(&r.condition_type), LAG | AT_RISK))
        .collect();
    if slot_rules.is_empty() && mode == SlotWatchMode::Rules {
        clear();
        return;
    }
    let profiles = match state.profiles.list().await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!(target: "cdc_watcher", error = %e, "slot watch: cannot list pipelines");
            return;
        }
    };
    let mut observed = HashSet::new();
    let mut sends: Vec<(CdcProfile, Outcome)> = Vec::new();
    let mut metrics = Vec::new();
    for p in profiles
        .into_iter()
        .filter(crate::replication_slot::applies)
    {
        let matched: Vec<&AlertRule> = slot_rules
            .iter()
            .filter(|r| rules::filter_matches(r, &p.name))
            .collect();
        if matched.is_empty() && mode == SlotWatchMode::Rules {
            continue;
        }
        let Some(reading) = read_slot(&p).await else {
            keep_unobserved(&matched, &p, &mut observed);
            metrics.push(slot_metric(&p, None));
            continue;
        };
        metrics.push(slot_metric(&p, Some(reading.as_ref())));
        let outcomes = {
            let mut guard = BREACHES.lock().unwrap_or_else(|p| p.into_inner());
            let b = guard.get_or_insert_with(Breaches::default);
            assess(
                b,
                &matched,
                &p.name,
                &p.id.to_string(),
                reading.as_ref(),
                Instant::now(),
                &mut observed,
            )
        };
        sends.extend(outcomes.into_iter().map(|o| (p.clone(), o)));
    }
    crate::telemetry::set_slots(metrics);
    if let Some(b) = BREACHES.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
        b.retain_observed(&observed);
    }
    for (p, o) in sends {
        send(state, &slot_rules, &p, o).await;
    }
}

fn clear() {
    BREACHES.lock().unwrap_or_else(|p| p.into_inner()).take();
    crate::telemetry::set_slots(Vec::new());
}

/// `None` = the source could not be read (error or timeout); `Some(None)` = no slot.
async fn read_slot(p: &CdcProfile) -> Option<Option<SlotReading>> {
    match tokio::time::timeout(READ_TIMEOUT, crate::replication_slot::read_profile_slot(p)).await {
        Ok(Ok(r)) => Some(r),
        Ok(Err(e)) => {
            tracing::debug!(target: "cdc_watcher", pipeline = %p.name, error = %e, "slot watch: source not readable");
            None
        }
        Err(_) => {
            tracing::debug!(target: "cdc_watcher", pipeline = %p.name, "slot watch: source read timed out");
            None
        }
    }
}

/// The metric row for one pipeline: `read` is `None` when the source was unreadable.
fn slot_metric(p: &CdcProfile, read: Option<Option<&SlotReading>>) -> SlotMetric {
    let slot = crate::reconcile::postgres_slot_name(p);
    match read {
        None => SlotMetric {
            pipeline: p.name.clone(),
            slot,
            read_ok: false,
            exists: false,
            active: false,
            retained_bytes: None,
            wal_status: None,
        },
        Some(r) => SlotMetric {
            pipeline: p.name.clone(),
            slot,
            read_ok: true,
            exists: r.is_some(),
            active: r.is_some_and(|r| r.active),
            retained_bytes: r.and_then(|r| r.retained_bytes),
            wal_status: r.and_then(|r| r.wal_status.clone()),
        },
    }
}

/// An unreadable source keeps its breach keys alive (no reading ≠ recovered).
fn keep_unobserved(
    matched: &[&AlertRule],
    p: &CdcProfile,
    observed: &mut HashSet<(String, String)>,
) {
    let id = p.id.to_string();
    for r in matched {
        observed.insert((r.id.clone(), id.clone()));
        observed.insert((r.id.clone(), format!("{id}/unreserved")));
        observed.insert((r.id.clone(), format!("{id}/lost")));
    }
}

async fn send(state: &AppState, rules_all: &[AlertRule], p: &CdcProfile, o: Outcome) {
    let Some(rule) = rules_all.iter().find(|r| r.id == o.rule_id) else {
        return;
    };
    let resolved = matches!(o.severity, Severity::Resolved);
    if resolved {
        tracing::info!(target: "cdc_slot_watch", pipeline = %p.name, condition = o.condition, "{}", o.summary);
    } else {
        tracing::warn!(target: "cdc_slot_watch", pipeline = %p.name, condition = o.condition, "{}", o.summary);
    }
    let payload = CdcAlertPayload {
        type_: "cdc-alert".to_string(),
        ts: Utc::now(),
        connector: p.name.clone(),
        from: None,
        to: o.to.clone(),
        rule: Some(o.title.clone()),
        task_errors: vec![],
    };
    state.history.write().await.push(HistoryEntry {
        payload: payload.clone(),
        resolved: Some(resolved),
    });
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = state.alerts_tx.send(json);
    }
    let ev = NotificationEvent {
        condition: o.condition.into(),
        severity: o.severity,
        title: o.title,
        summary: o.summary,
        subject: p.name.clone(),
        subject_kind: "pipeline".into(),
        from: None,
        to: o.to,
        errors: vec![],
        ts: Utc::now(),
        rule: None,
        link: crate::notify::link(state, &format!("/pipelines?pipeline={}", p.id)),
        test: false,
    };
    crate::notify::fanout(state, &[rule], ev).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: i64 = 1024 * 1024 * 1024;

    fn rule(id: &str, condition: &str, value: serde_json::Value) -> AlertRule {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "conditionType": condition, "connectorFilter": "*",
            "conditionValue": value, "channels": [], "enabled": true
        }))
        .unwrap()
    }

    fn reading(bytes: i64, status: Option<&str>) -> SlotReading {
        SlotReading {
            slot_name: "cdc_orders".into(),
            active: false,
            retained_bytes: Some(bytes),
            wal_status: status.map(Into::into),
        }
    }

    fn run(b: &mut Breaches, r: &AlertRule, s: Option<&SlotReading>, at: Instant) -> Vec<Outcome> {
        let mut observed = HashSet::new();
        assess(b, &[r], "orders", "pid", s, at, &mut observed)
    }

    #[test]
    fn lag_fires_above_threshold_and_recovers() {
        let r = rule("r1", LAG, serde_json::json!({"gb": 1}));
        let mut b = Breaches::default();
        let t = Instant::now();
        assert!(run(&mut b, &r, Some(&reading(GB / 2, Some("reserved"))), t).is_empty());
        let fired = run(&mut b, &r, Some(&reading(3 * GB, Some("extended"))), t);
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].condition, LAG);
        assert_eq!(fired[0].severity, Severity::Warning);
        assert!(fired[0].summary.contains("3.0 GB"), "{}", fired[0].summary);
        // Still high: no repeat.
        assert!(run(&mut b, &r, Some(&reading(4 * GB, Some("extended"))), t).is_empty());
        let back = run(&mut b, &r, Some(&reading(GB / 4, Some("reserved"))), t);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].severity, Severity::Resolved);
    }

    #[test]
    fn lag_respects_for_minutes() {
        let r = rule("r1", LAG, serde_json::json!({"gb": 1, "forMinutes": 10}));
        let mut b = Breaches::default();
        let t = Instant::now();
        assert!(run(&mut b, &r, Some(&reading(2 * GB, None)), t).is_empty());
        assert!(run(
            &mut b,
            &r,
            Some(&reading(2 * GB, None)),
            t + Duration::from_secs(300)
        )
        .is_empty());
        assert_eq!(
            run(
                &mut b,
                &r,
                Some(&reading(2 * GB, None)),
                t + Duration::from_secs(600)
            )
            .len(),
            1
        );
    }

    #[test]
    fn a_dropped_slot_resolves_a_lag_breach() {
        let r = rule("r1", LAG, serde_json::json!({"gb": 1}));
        let mut b = Breaches::default();
        let t = Instant::now();
        assert_eq!(run(&mut b, &r, Some(&reading(2 * GB, None)), t).len(), 1);
        let back = run(&mut b, &r, None, t);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].severity, Severity::Resolved);
        assert!(
            back[0].summary.contains("no longer exists"),
            "{}",
            back[0].summary
        );
    }

    #[test]
    fn at_risk_warns_on_unreserved_then_escalates_on_lost() {
        let r = rule("r2", AT_RISK, serde_json::Value::Null);
        let mut b = Breaches::default();
        let t = Instant::now();
        assert!(run(&mut b, &r, Some(&reading(GB, Some("extended"))), t).is_empty());
        let warn = run(&mut b, &r, Some(&reading(GB, Some("unreserved"))), t);
        assert_eq!(warn.len(), 1);
        assert_eq!(warn[0].severity, Severity::Warning);
        let lost = run(&mut b, &r, Some(&reading(GB, Some("lost"))), t);
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].severity, Severity::Critical);
        assert!(lost[0].summary.contains("new initial copy"));
        // Lost stays lost: nothing more until the slot is dropped or recreated.
        assert!(run(&mut b, &r, Some(&reading(GB, Some("lost"))), t).is_empty());
        let back = run(&mut b, &r, None, t);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].severity, Severity::Resolved);
        assert_eq!(back[0].to, "slot absent");
    }

    #[test]
    fn lost_on_first_sight_is_critical_not_a_warning() {
        let r = rule("r2", AT_RISK, serde_json::Value::Null);
        let mut b = Breaches::default();
        let out = run(&mut b, &r, Some(&reading(GB, Some("lost"))), Instant::now());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].severity, Severity::Critical);
    }

    #[test]
    fn healthy_statuses_and_old_postgres_never_alert() {
        let r = rule("r2", AT_RISK, serde_json::Value::Null);
        let mut b = Breaches::default();
        for s in [Some("reserved"), Some("extended"), None] {
            assert!(run(&mut b, &r, Some(&reading(GB, s)), Instant::now()).is_empty());
        }
    }
}
