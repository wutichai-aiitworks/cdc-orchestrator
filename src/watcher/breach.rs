//! Breach state for threshold alerts that are polled, not event-driven (slot lag, slot WAL
//! status, tunnel down; ADR 0024).
//!
//! A condition must hold for `hold` before it fires, fires once, and sends one recovery when it
//! clears. Keys are `(rule id, subject key)`. State is in memory: after an orchestrator restart a
//! breach that still holds fires again once its hold time has passed.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// What changed for one key on this observation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Held above the threshold for `hold`: send the alert.
    Fired,
    /// A fired breach cleared: send the recovery.
    Resolved,
}

#[derive(Default)]
pub struct Breaches {
    /// key → (first seen above, already fired)
    open: HashMap<(String, String), (Instant, bool)>,
}

impl Breaches {
    pub fn update(
        &mut self,
        key: (String, String),
        above: bool,
        hold: Duration,
        now: Instant,
    ) -> Option<Change> {
        if !above {
            return matches!(self.open.remove(&key), Some((_, true))).then_some(Change::Resolved);
        }
        let entry = self.open.entry(key).or_insert((now, false));
        if entry.1 || now.saturating_duration_since(entry.0) < hold {
            return None;
        }
        entry.1 = true;
        Some(Change::Fired)
    }

    /// Forgets keys that were not observed this round (rule deleted, subject gone), so a
    /// recreated subject starts clean instead of inheriting an old breach.
    pub fn retain_observed(&mut self, observed: &std::collections::HashSet<(String, String)>) {
        self.open.retain(|k, _| observed.contains(k));
    }

    #[cfg(test)]
    pub fn is_open(&self, key: &(String, String)) -> bool {
        self.open.contains_key(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(s: &str) -> (String, String) {
        ("rule".into(), s.into())
    }

    #[test]
    fn fires_once_after_hold_and_resolves_once() {
        let mut b = Breaches::default();
        let t0 = Instant::now();
        let hold = Duration::from_secs(120);
        assert_eq!(b.update(k("a"), true, hold, t0), None);
        assert_eq!(
            b.update(k("a"), true, hold, t0 + Duration::from_secs(60)),
            None
        );
        assert_eq!(
            b.update(k("a"), true, hold, t0 + Duration::from_secs(120)),
            Some(Change::Fired)
        );
        assert_eq!(
            b.update(k("a"), true, hold, t0 + Duration::from_secs(600)),
            None
        );
        assert_eq!(
            b.update(k("a"), false, hold, t0 + Duration::from_secs(700)),
            Some(Change::Resolved)
        );
        assert_eq!(
            b.update(k("a"), false, hold, t0 + Duration::from_secs(800)),
            None
        );
    }

    #[test]
    fn zero_hold_fires_on_first_observation() {
        let mut b = Breaches::default();
        assert_eq!(
            b.update(k("a"), true, Duration::ZERO, Instant::now()),
            Some(Change::Fired)
        );
    }

    #[test]
    fn a_blip_shorter_than_hold_sends_nothing() {
        let mut b = Breaches::default();
        let t0 = Instant::now();
        let hold = Duration::from_secs(180);
        assert_eq!(b.update(k("a"), true, hold, t0), None);
        assert_eq!(
            b.update(k("a"), false, hold, t0 + Duration::from_secs(30)),
            None
        );
        // The hold restarts from the next breach, not the first one.
        assert_eq!(
            b.update(k("a"), true, hold, t0 + Duration::from_secs(60)),
            None
        );
        assert_eq!(
            b.update(k("a"), true, hold, t0 + Duration::from_secs(200)),
            None
        );
        assert_eq!(
            b.update(k("a"), true, hold, t0 + Duration::from_secs(240)),
            Some(Change::Fired)
        );
    }

    #[test]
    fn unobserved_keys_are_forgotten() {
        let mut b = Breaches::default();
        let now = Instant::now();
        b.update(k("a"), true, Duration::ZERO, now);
        b.update(k("b"), true, Duration::ZERO, now);
        let observed = [k("a")].into_iter().collect();
        b.retain_observed(&observed);
        assert!(b.is_open(&k("a")));
        assert!(!b.is_open(&k("b")));
    }
}
