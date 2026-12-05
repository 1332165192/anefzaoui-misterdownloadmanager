//! Learned per-host connection limits (beyond IDM, D-012): when a host refuses extra connections
//! while others to it are receiving data, it allows at least those — the most ever seen working
//! at a refusal is the cap (counting connections still connecting, or keeping the smallest
//! count, learned 1 for a host that allows 2: benchmark 2026-10-30). After two such observations the
//! cap applies — to this download and to later ones — instead of every extra connection using
//! up its retries (wasted time, and a risk of being banned). Forgotten after `DECAY`.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a learned cap lasts without being seen again.
pub const DECAY: Duration = Duration::from_secs(10 * 60);
/// How long a learned optimum lasts (#1240 (1), split from `DECAY` on
/// @arifrhm's ruling, 2026-11-28): a refusal cap is a transient
/// throttling signal and stays at 10 minutes, while an optimum has to
/// survive across download sessions to repay the first download's
/// stepping cost, so it gets the 7 days the approved sketch named.
pub const OPTIMAL_DECAY: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Observations before a cap applies (one refusal can be a hiccup).
const NEEDED: u32 = 2;

#[derive(Debug, Default)]
pub struct HostLimits {
    hosts: Mutex<HashMap<String, Learned>>,
    /// Hosts a download is currently probing for an optimum (#1240 (1)):
    /// one probe per host at a time, across downloads (the maintainer's
    /// caution on the approved sketch), because two downloads probing the
    /// same host at once would read each other's traffic as their own.
    probing: Mutex<HashSet<String>>,
}

#[derive(Debug, Clone, Copy)]
struct Learned {
    cap: u32,
    seen: u32,
    /// When the refusal cap was last seen (its `DECAY` clock).
    at: Instant,
    /// The connection count measured to give the best total speed
    /// (#1240 (1), the storage half of the closed PR #1318).
    optimal: Option<u32>,
    /// When the optimum was recorded (its own `OPTIMAL_DECAY` clock,
    /// separate from the cap's: recording an optimum must not extend a
    /// cap's life, and a cap expiring must not take a fresh optimum
    /// with it).
    optimal_at: Option<Instant>,
}

impl Learned {
    fn cap_live(&self, now: Instant) -> bool {
        now.duration_since(self.at) < DECAY
    }

    fn optimal_live(&self, now: Instant) -> bool {
        self.optimal.is_some()
            && self
                .optimal_at
                .is_some_and(|t| now.duration_since(t) < OPTIMAL_DECAY)
    }

    fn dead(&self, now: Instant) -> bool {
        !self.cap_live(now) && !self.optimal_live(now)
    }

    /// The live optimum: the recorded count while its own decay lasts.
    fn live_optimal(&self, now: Instant) -> Option<u32> {
        self.optimal_live(now).then_some(self.optimal).flatten()
    }
}

impl HostLimits {
    /// The connections `host` is known to allow, if learned.
    pub fn cap(&self, host: &str) -> Option<u32> {
        let now = Instant::now();
        let mut hosts = self.hosts.lock().unwrap();
        match hosts.get(host) {
            Some(l) if l.dead(now) => {
                hosts.remove(host);
                None
            }
            Some(l) if l.cap_live(now) && l.seen >= NEEDED => Some(l.cap),
            _ => None,
        }
    }

    /// The throughput-optimal connection count for `host`, if learned (#1240 (1)).
    pub fn optimal(&self, host: &str) -> Option<u32> {
        let now = Instant::now();
        let mut hosts = self.hosts.lock().unwrap();
        match hosts.get(host) {
            Some(l) if l.dead(now) => {
                hosts.remove(host);
                None
            }
            Some(l) => l.live_optimal(now),
            None => None,
        }
    }

    /// Record a learned throughput-optimal connection count for `host`
    /// (#1240 (1)). Never above a refusal cap the host is already known by.
    pub fn record_optimal(&self, host: &str, optimal: u32) {
        let optimal = optimal.max(1);
        let now = Instant::now();
        let mut hosts = self.hosts.lock().unwrap();
        let l = hosts.entry(host.to_owned()).or_insert(Learned {
            cap: 0,
            seen: 0,
            at: now,
            optimal: None,
            optimal_at: None,
        });
        if !l.cap_live(now) {
            // The cap half is forgotten on its own clock; a fresh
            // optimum starts from no cap, not from the stale one.
            l.cap = 0;
            l.seen = 0;
            l.at = now;
        }
        l.optimal = Some(if l.cap_live(now) && l.seen >= NEEDED {
            optimal.min(l.cap)
        } else {
            optimal
        });
        l.optimal_at = Some(now);
    }

    /// The effective connection limit for `host`: bounded by the hard
    /// refusal cap, the learned optimal, and `wanted` (#1240 (1)).
    pub fn limit_for(&self, host: &str, wanted: u32) -> u32 {
        let now = Instant::now();
        let mut hosts = self.hosts.lock().unwrap();
        match hosts.get(host) {
            Some(l) if l.dead(now) => {
                hosts.remove(host);
                wanted
            }
            Some(l) => {
                let mut limit = wanted;
                if l.cap_live(now) && l.seen >= NEEDED {
                    limit = limit.min(l.cap);
                }
                if let Some(opt) = l.live_optimal(now) {
                    limit = limit.min(opt);
                }
                limit.max(1)
            }
            None => wanted,
        }
    }

    /// Take the one probe slot for `host`; false when another download is
    /// already probing it. Pair with [`HostLimits::end_probe`].
    pub fn try_begin_probe(&self, host: &str) -> bool {
        self.probing.lock().unwrap().insert(host.to_owned())
    }

    /// Give the probe slot for `host` back.
    pub fn end_probe(&self, host: &str) {
        self.probing.lock().unwrap().remove(host);
    }

    /// An extra connection to `host` was refused while `working` others were receiving data.
    /// Returns the cap once it applies.
    pub fn refused(&self, host: &str, working: u32) -> Option<u32> {
        let working = working.max(1);
        let now = Instant::now();
        let mut hosts = self.hosts.lock().unwrap();
        let l = hosts.entry(host.to_owned()).or_insert(Learned {
            cap: working,
            seen: 0,
            at: now,
            optimal: None,
            optimal_at: None,
        });
        if !l.cap_live(now) {
            // The cap half starts over on its own clock; a live optimum
            // is kept (it decays separately), a dead one is dropped.
            let keep = l.live_optimal(now);
            *l = Learned {
                cap: working,
                seen: 0,
                at: now,
                optimal: keep,
                optimal_at: keep.and(l.optimal_at),
            };
        }
        l.cap = l.cap.max(working);
        l.seen += 1;
        l.at = now;
        if l.seen >= NEEDED
            && let Some(opt) = l.live_optimal(now)
        {
            l.optimal = Some(opt.min(l.cap));
        }
        (l.seen >= NEEDED).then_some(l.cap)
    }

    /// `working` connections to `host` are receiving data at once: a learned cap below that
    /// was too low (refusals can arrive before an accepted connection's first byte) — raise it.
    pub fn working(&self, host: &str, working: u32) {
        let mut hosts = self.hosts.lock().unwrap();
        if let Some(l) = hosts.get_mut(host)
            && working > l.cap
        {
            l.cap = working;
        }
    }

    /// Everything learned, for display: (host, effective limit) — the
    /// refusal cap, the learned optimal, or the stricter of the two, so a
    /// learned optimum surfaces in the exceptions list as the sketch on
    /// #1240 asked.
    pub fn learned(&self) -> Vec<(String, u32)> {
        let now = Instant::now();
        let hosts = self.hosts.lock().unwrap();
        let mut v: Vec<(String, u32)> = hosts
            .iter()
            .filter(|(_, l)| !l.dead(now))
            .filter_map(|(h, l)| {
                let cap = (l.cap_live(now) && l.seen >= NEEDED).then_some(l.cap);
                match (cap, l.live_optimal(now)) {
                    (Some(c), Some(o)) => Some((h.clone(), c.min(o))),
                    (Some(c), None) => Some((h.clone(), c)),
                    (None, Some(o)) => Some((h.clone(), o)),
                    (None, None) => None,
                }
            })
            .collect();
        v.sort();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_teach_the_most_that_worked() {
        let h = HostLimits::default();
        assert_eq!(h.refused("x.org", 1), None, "one refusal can be a hiccup");
        assert_eq!(h.cap("x.org"), None);
        // A refusal while only one other was receiving doesn't hide that two worked before.
        assert_eq!(h.refused("x.org", 2), Some(2));
        assert_eq!(h.refused("x.org", 1), Some(2));
        assert_eq!(h.cap("x.org"), Some(2));
        // More seen working later raises it; fewer never lowers it.
        h.working("x.org", 3);
        h.working("x.org", 1);
        assert_eq!(h.cap("x.org"), Some(3));
        h.working("y.org", 5);
        assert_eq!(h.cap("y.org"), None, "nothing refused there: no cap");
        assert_eq!(h.cap("other.org"), None);
        assert_eq!(h.learned(), vec![("x.org".to_owned(), 3)]);
    }

    /// Ported from the closed PR #1318 (`throughput_optimal_limits_learning`).
    #[test]
    fn throughput_optimal_limits_learning() {
        let h = HostLimits::default();
        assert_eq!(h.optimal("cdn.example.com"), None);
        assert_eq!(h.limit_for("cdn.example.com", 16), 16);

        // Learning an optimal connection count (e.g. 2 for a fast CDN)
        h.record_optimal("cdn.example.com", 2);
        assert_eq!(h.optimal("cdn.example.com"), Some(2));
        assert_eq!(h.limit_for("cdn.example.com", 16), 2);
        assert_eq!(h.limit_for("cdn.example.com", 1), 1, "bounded by wanted");

        // Optimal counts are displayed in learned list
        assert_eq!(h.learned(), vec![("cdn.example.com".to_owned(), 2)]);

        // If a refusal cap is also learned, limit_for respects the stricter of the two
        h.refused("cdn.example.com", 1);
        h.refused("cdn.example.com", 1);
        assert_eq!(h.cap("cdn.example.com"), Some(1));
        assert_eq!(h.limit_for("cdn.example.com", 16), 1);
    }

    /// The DECAY split (arifrhm's ruling on #1240, 2026-11-28): the
    /// cap's 10 minutes run out long before the optimum's 7 days, and
    /// each half is forgotten on its own clock. Instants are aged by
    /// arithmetic on a base instant, never by sleeping.
    #[test]
    fn the_optimum_outlives_the_cap_decay() {
        let t0 = Instant::now();
        let h = HostLimits::default();
        h.hosts.lock().unwrap().insert(
            "x.org".to_owned(),
            Learned {
                cap: 4,
                seen: 2,
                at: t0,
                optimal: Some(4),
                optimal_at: Some(t0),
            },
        );
        let l = h.hosts.lock().unwrap()["x.org"];
        // 11 minutes on: the cap is dead, the optimum is not.
        let t1 = t0 + DECAY + Duration::from_secs(60);
        assert!(!l.cap_live(t1));
        assert!(l.optimal_live(t1));
        assert!(!l.dead(t1));
        assert_eq!(l.live_optimal(t1), Some(4));
        // 7 days on: both halves are dead.
        let t2 = t0 + OPTIMAL_DECAY + Duration::from_secs(60);
        assert!(l.dead(t2));
        assert_eq!(l.live_optimal(t2), None);
    }

    /// Recording an optimum must not resurrect or extend a dead cap:
    /// after the cap's decay, `cap()` stays silent while the fresh
    /// optimum applies on its own.
    #[test]
    fn recording_an_optimum_does_not_revive_a_dead_cap() {
        let h = HostLimits::default();
        assert_eq!(h.refused("x.org", 2), None);
        assert_eq!(h.refused("x.org", 2), Some(2));
        assert_eq!(h.cap("x.org"), Some(2));
        // Age the cap past DECAY by hand (in-module access).
        {
            let mut hosts = h.hosts.lock().unwrap();
            let l = hosts.get_mut("x.org").unwrap();
            l.at = Instant::now() - (DECAY + Duration::from_secs(60));
        }
        assert_eq!(h.cap("x.org"), None, "the cap decayed on its own clock");
        h.record_optimal("x.org", 8);
        assert_eq!(h.cap("x.org"), None, "the optimum did not revive the cap");
        assert_eq!(h.optimal("x.org"), Some(8), "not clamped by the dead cap");
        assert_eq!(h.limit_for("x.org", 16), 8);
        assert_eq!(h.learned(), vec![("x.org".to_owned(), 8)]);
    }

    #[test]
    fn one_probe_per_host_at_a_time() {
        let h = HostLimits::default();
        assert!(h.try_begin_probe("x.org"));
        assert!(!h.try_begin_probe("x.org"), "a second probe of one host");
        assert!(h.try_begin_probe("y.org"), "another host is free");
        h.end_probe("x.org");
        assert!(h.try_begin_probe("x.org"), "the slot is given back");
    }
}
