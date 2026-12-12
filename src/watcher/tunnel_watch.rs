//! Tunnel watcher (ADR 0024): `tunnel_down` alerts when an SSH tunnel (ADR 0020) or a WireGuard
//! tunnel (ADR 0010) stays disconnected.
//!
//! Both gateways keep their tunnels up on their own (cdc-sshtunnel reconnects with backoff up to
//! 30 s; WireGuard keepalive every 25 s, "connected" = a handshake within 3 minutes), so a tunnel
//! that stays not-connected for the rule's `forMinutes` (default 3) is really down, and every
//! pipeline or Copy & Sync job behind it is cut off. A gateway that does not answer counts as all
//! of its tunnels down. Only tunnels the orchestrator pushes are watched: every WireGuard tunnel,
//! and SSH tunnels with a pinned host key.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use serde_json::Value;
use tokio::time::MissedTickBehavior;

use super::breach::{Breaches, Change};
use super::rules;
use crate::models::{AlertRule, CdcAlertPayload, HistoryEntry};
use crate::notify::render::{NotificationEvent, Severity};
use crate::AppState;

pub const CONDITION: &str = "tunnel_down";
const TICK: Duration = Duration::from_secs(30);
const DEFAULT_HOLD_MIN: u32 = 3;

static BREACHES: Mutex<Option<Breaches>> = Mutex::new(None);

pub fn spawn(state: Arc<AppState>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if state.config.sshtunnel_url.is_none() && state.config.wireguard_url.is_none() {
            return;
        }
        let mut iv = tokio::time::interval(TICK);
        iv.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            iv.tick().await;
            tick(&state).await;
        }
    })
}

/// One tunnel as seen this round.
#[derive(Debug, Clone, PartialEq)]
pub struct TunnelObs {
    /// `ssh:<id>` / `wireguard:<id>`.
    pub key: String,
    pub name: String,
    /// "SSH tunnel" / "WireGuard tunnel".
    pub kind: &'static str,
    pub connected: bool,
    /// Why it is down, when known (gateway last_error, gateway unreachable, not loaded).
    pub reason: Option<String>,
    /// UI page for the link.
    pub page: &'static str,
}

/// Turns a gateway's answer into observations for the stored tunnels.
pub fn observe(
    kind: &'static str,
    prefix: &str,
    page: &'static str,
    stored: &[(String, String)],
    live: &Result<HashMap<String, Value>, String>,
) -> Vec<TunnelObs> {
    stored
        .iter()
        .map(|(id, name)| {
            let (connected, reason) = match live {
                Err(e) => (false, Some(format!("gateway unreachable: {e}"))),
                Ok(map) => match map.get(id) {
                    None => (false, Some("not loaded in the gateway yet".to_string())),
                    Some(st) => {
                        let up = st
                            .get("connected")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let err = st
                            .get("last_error")
                            .and_then(Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                            .map(str::to_string);
                        (up, if up { None } else { err })
                    }
                },
            };
            TunnelObs {
                key: format!("{prefix}:{id}"),
                name: name.clone(),
                kind,
                connected,
                reason,
                page,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub rule_id: String,
    pub obs: TunnelObs,
    pub change: Change,
}

/// Pure decision step over one round of observations.
pub fn assess(
    breaches: &mut Breaches,
    rules_all: &[&AlertRule],
    tunnels: &[TunnelObs],
    now: Instant,
) -> Vec<Outcome> {
    let mut observed = HashSet::new();
    let mut out = Vec::new();
    for t in tunnels {
        for rule in rules_all
            .iter()
            .filter(|r| rules::filter_matches(r, &t.name))
        {
            let key = (rule.id.clone(), t.key.clone());
            observed.insert(key.clone());
            let hold =
                Duration::from_secs(u64::from(rules::hold_minutes(rule, DEFAULT_HOLD_MIN)) * 60);
            if let Some(change) = breaches.update(key, !t.connected, hold, now) {
                out.push(Outcome {
                    rule_id: rule.id.clone(),
                    obs: t.clone(),
                    change,
                });
            }
        }
    }
    breaches.retain_observed(&observed);
    out
}

/// SSH tunnels the orchestrator pushes (pinned host key), with the gateway's view of each.
async fn ssh_observations(state: &AppState) -> Vec<TunnelObs> {
    if state.config.sshtunnel_url.is_none() {
        return Vec::new();
    }
    let stored: Vec<(String, String)> = match state.ssh_tunnels.list().await {
        Ok(list) => list
            .into_iter()
            .filter(|t| !t.host_key_fingerprint.trim().is_empty())
            .map(|t| (t.id.to_string(), t.name))
            .collect(),
        Err(e) => {
            tracing::warn!(target: "cdc_watcher", error = %e, "tunnel watch: cannot list SSH tunnels");
            return Vec::new();
        }
    };
    if stored.is_empty() {
        return Vec::new();
    }
    let live = crate::ssh_tunnel::gateway_tunnels(state)
        .await
        .map_err(|e| e.to_string());
    observe("SSH tunnel", "ssh", "/ssh-tunnels", &stored, &live)
}

/// Every WireGuard tunnel, with the gateway's view of each.
async fn wireguard_observations(state: &AppState) -> Vec<TunnelObs> {
    if state.config.wireguard_url.is_none() {
        return Vec::new();
    }
    let stored: Vec<(String, String)> = match state.wireguard_tunnels.list().await {
        Ok(list) => list
            .into_iter()
            .map(|t| (t.id.to_string(), t.name))
            .collect(),
        Err(e) => {
            tracing::warn!(target: "cdc_watcher", error = %e, "tunnel watch: cannot list WireGuard tunnels");
            return Vec::new();
        }
    };
    if stored.is_empty() {
        return Vec::new();
    }
    let live = crate::wireguard::gateway_tunnels(state)
        .await
        .map_err(|e| e.to_string());
    observe("WireGuard tunnel", "wireguard", "/tunnels", &stored, &live)
}

async fn tick(state: &AppState) {
    // Observing is two cheap gateway calls, so it runs every round for `/cdc/metrics`;
    // alerts are evaluated only when a tunnel_down rule exists.
    let mut tunnels = ssh_observations(state).await;
    tunnels.extend(wireguard_observations(state).await);
    crate::telemetry::set_tunnels(tunnels.iter().map(tunnel_metric).collect());
    let rules_all = match rules::load_enabled_rules(state).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(target: "cdc_watcher", error = %e, "tunnel watch: cannot load rules");
            return;
        }
    };
    let tunnel_rules: Vec<&AlertRule> = rules_all
        .iter()
        .filter(|r| rules::normalize_condition(&r.condition_type) == CONDITION)
        .collect();
    if tunnel_rules.is_empty() {
        BREACHES.lock().unwrap_or_else(|p| p.into_inner()).take();
        return;
    }
    let outcomes = {
        let mut guard = BREACHES.lock().unwrap_or_else(|p| p.into_inner());
        let b = guard.get_or_insert_with(Breaches::default);
        assess(b, &tunnel_rules, &tunnels, Instant::now())
    };
    for o in outcomes {
        if let Some(rule) = tunnel_rules.iter().find(|r| r.id == o.rule_id) {
            send(state, rule, o).await;
        }
    }
}

pub fn tunnel_metric(t: &TunnelObs) -> crate::telemetry::TunnelMetric {
    crate::telemetry::TunnelMetric {
        kind: if t.key.starts_with("wireguard:") {
            "wireguard"
        } else {
            "ssh"
        },
        name: t.name.clone(),
        connected: t.connected,
    }
}

async fn send(state: &AppState, rule: &AlertRule, o: Outcome) {
    let t = o.obs;
    let down = o.change == Change::Fired;
    let (severity, title, summary, to) = if down {
        let why = t.reason.clone().unwrap_or_else(|| "not connected".into());
        (
            Severity::Critical,
            format!("{} down: {}", t.kind, t.name),
            format!(
                "{why}. Pipelines and Copy & Sync jobs that connect through it cannot reach their database."
            ),
            "down",
        )
    } else {
        (
            Severity::Resolved,
            format!("{} connected again: {}", t.kind, t.name),
            "The tunnel is connected.".to_string(),
            "connected",
        )
    };
    if down {
        tracing::warn!(target: "cdc_tunnel_watch", tunnel = %t.name, kind = t.kind, "{summary}");
    } else {
        tracing::info!(target: "cdc_tunnel_watch", tunnel = %t.name, kind = t.kind, "tunnel connected again");
    }
    let payload = CdcAlertPayload {
        type_: "cdc-alert".to_string(),
        ts: Utc::now(),
        connector: t.name.clone(),
        from: None,
        to: to.into(),
        rule: Some(title.clone()),
        task_errors: vec![],
    };
    state.history.write().await.push(HistoryEntry {
        payload: payload.clone(),
        resolved: Some(!down),
    });
    if let Ok(json) = serde_json::to_string(&payload) {
        let _ = state.alerts_tx.send(json);
    }
    let ev = NotificationEvent {
        condition: if down { CONDITION } else { "tunnel_recovered" }.into(),
        severity,
        title,
        summary,
        subject: t.name.clone(),
        subject_kind: "tunnel".into(),
        from: None,
        to: to.into(),
        errors: vec![],
        ts: Utc::now(),
        rule: None,
        link: crate::notify::link(state, t.page),
        test: false,
    };
    crate::notify::fanout(state, &[rule], ev).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rule(filter: &str, value: Value) -> AlertRule {
        serde_json::from_value(json!({
            "id": "r", "name": "r", "conditionType": CONDITION, "connectorFilter": filter,
            "conditionValue": value, "channels": [], "enabled": true
        }))
        .unwrap()
    }

    fn stored() -> Vec<(String, String)> {
        vec![
            ("a".into(), "site-bkk".into()),
            ("b".into(), "site-cnx".into()),
        ]
    }

    #[test]
    fn observe_reads_connected_and_reason() {
        let live: Result<HashMap<String, Value>, String> = Ok([
            (
                "a".to_string(),
                json!({"connected": true, "last_error": "old"}),
            ),
            (
                "b".to_string(),
                json!({"connected": false, "last_error": "ssh: handshake failed"}),
            ),
        ]
        .into_iter()
        .collect());
        let obs = observe("SSH tunnel", "ssh", "/ssh-tunnels", &stored(), &live);
        assert!(obs[0].connected);
        assert_eq!(
            obs[0].reason, None,
            "a connected tunnel carries no stale error"
        );
        assert!(!obs[1].connected);
        assert_eq!(obs[1].reason.as_deref(), Some("ssh: handshake failed"));
        assert_eq!(obs[1].key, "ssh:b");
    }

    #[test]
    fn unreachable_gateway_and_unknown_tunnel_count_as_down() {
        let obs = observe(
            "WireGuard tunnel",
            "wireguard",
            "/tunnels",
            &stored(),
            &Err("timeout".into()),
        );
        assert!(obs.iter().all(|o| !o.connected));
        assert!(obs[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("gateway unreachable"));
        let empty: Result<HashMap<String, Value>, String> = Ok(HashMap::new());
        let obs = observe(
            "WireGuard tunnel",
            "wireguard",
            "/tunnels",
            &stored(),
            &empty,
        );
        assert!(!obs[0].connected);
    }

    #[test]
    fn down_for_hold_fires_once_then_recovers() {
        let r = rule("site-*", json!({"forMinutes": 3}));
        let rules = [&r];
        let mut b = Breaches::default();
        let t0 = Instant::now();
        let down = |up: bool| {
            vec![TunnelObs {
                key: "ssh:a".into(),
                name: "site-bkk".into(),
                kind: "SSH tunnel",
                connected: up,
                reason: None,
                page: "/ssh-tunnels",
            }]
        };
        assert!(assess(&mut b, &rules, &down(false), t0).is_empty());
        assert!(assess(&mut b, &rules, &down(false), t0 + Duration::from_secs(120)).is_empty());
        let fired = assess(&mut b, &rules, &down(false), t0 + Duration::from_secs(180));
        assert_eq!(fired.len(), 1);
        assert_eq!(fired[0].change, Change::Fired);
        assert!(assess(&mut b, &rules, &down(false), t0 + Duration::from_secs(240)).is_empty());
        let back = assess(&mut b, &rules, &down(true), t0 + Duration::from_secs(300));
        assert_eq!(back[0].change, Change::Resolved);
    }

    #[test]
    fn filter_limits_which_tunnels_alert() {
        let r = rule("prod-*", json!({"forMinutes": 0}));
        let mut b = Breaches::default();
        let t = vec![TunnelObs {
            key: "ssh:a".into(),
            name: "site-bkk".into(),
            kind: "SSH tunnel",
            connected: false,
            reason: None,
            page: "/ssh-tunnels",
        }];
        assert!(assess(&mut b, &[&r], &t, Instant::now()).is_empty());
    }

    #[test]
    fn metric_kind_follows_the_key_prefix() {
        let mut t = TunnelObs {
            key: "wireguard:abc".into(),
            name: "dc".into(),
            kind: "WireGuard tunnel",
            connected: true,
            reason: None,
            page: "/wireguard",
        };
        assert_eq!(tunnel_metric(&t).kind, "wireguard");
        t.key = "ssh:abc".into();
        assert_eq!(tunnel_metric(&t).kind, "ssh");
    }
}
