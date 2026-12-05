//! Learned per-host connection limits (beyond IDM, D-012): when a host refuses extra connections
//! while others to it are receiving data, it allows at least those — the most ever seen working
//! at a refusal is the cap (counting connections still connecting, or keeping the smallest
//! count, learned 1 for a host that allows 2: benchmark 2026-10-30). After two such observations the
//! cap applies — to this download and to later ones — instead of every extra connection using
//! up its retries (wasted time, and a risk of being banned). Forgotten after `DECAY`.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use url::Url;

/// The learning key for a URL: host and effective port, as the
/// maintainer required on #1240 (comment 6961812724: key the
/// learned value by host and port) — the same host on a different
/// port is a different service (a test server, a mirror, a proxy
/// front) with its own limits. The port is the URL's explicit one
/// or its scheme's default (`Url::port_or_known_default`, the
/// normalization the engine's origin comparisons already use), so
/// `http://h/a` and `http://h:80/a` share one key. A scheme with
/// no known default port keys by host alone. Learned values live
/// in memory only and are never persisted, so the key format has
/// no migration cost.
pub fn key_for(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    // A fully-qualified trailing dot names the same host; the URL
    // parser keeps it, so without this `example.com.` would learn
    // separately from `example.com`. (Everything else about the
    // host's spelling — case, IDN, IPv6 brackets — the parser has
    // already normalized by the time `host_str` answers.)
    let host = host.strip_suffix('.').unwrap_or(host);
    match url.port_or_known_default() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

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
/// Past this many remembered hosts, a write forgets the dead ones
/// first. Entries are otherwise dropped only when a lookup finds
/// them dead, so a host downloaded from once and never revisited
/// would sit in the table for the process's life; with the sweep
/// the table stays within this plus the hosts still live in it.
const SWEEP_AT: usize = 1024;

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
    /// Independent observations of the current `optimal` value
    /// (proof-pack A2): like the cap's `seen`, an optimum applies
    /// only after two agreeing observations — a single probe can be
    /// poisoned by a busy moment, and an applied wrong value would
    /// otherwise clamp every later download while the probe gate
    /// (which opens only while no optimum applies) kept it from
    /// ever being re-measured within its decay.
    optimal_seen: u32,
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

    /// The recorded optimum: the measured count while its decay
    /// lasts, whether or not it has been confirmed yet.
    fn live_optimal(&self, now: Instant) -> Option<u32> {
        self.optimal_live(now).then_some(self.optimal).flatten()
    }

    /// The applied optimum: recorded, live, and confirmed by
    /// `NEEDED` agreeing observations (proof-pack A2). Only an
    /// applied optimum may bound a download.
    fn applied_optimal(&self, now: Instant) -> Option<u32> {
        (self.optimal_seen >= NEEDED)
            .then(|| self.live_optimal(now))
            .flatten()
    }
}

impl HostLimits {
    /// Forget every dead entry once the table has grown past
    /// `SWEEP_AT` (see there). Called on the write paths, the only
    /// ones that can grow the table.
    fn sweep_dead(hosts: &mut HashMap<String, Learned>, now: Instant) {
        if hosts.len() > SWEEP_AT {
            hosts.retain(|_, l| !l.dead(now));
        }
    }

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

    /// The throughput-optimal connection count for `host`, if one
    /// applies (#1240 (1)): recorded and confirmed — see
    /// `optimal_seen`. A merely recorded optimum is visible through
    /// [`HostLimits::recorded_optimal`] but bounds nothing yet.
    pub fn optimal(&self, host: &str) -> Option<u32> {
        let now = Instant::now();
        let mut hosts = self.hosts.lock().unwrap();
        match hosts.get(host) {
            Some(l) if l.dead(now) => {
                hosts.remove(host);
                None
            }
            Some(l) => l.applied_optimal(now),
            None => None,
        }
    }

    /// The recorded throughput-optimal count for `host`, confirmed
    /// or not (#1240 (1)). Diagnostics and tests read what a probe
    /// measured through here; downloads are bounded by
    /// [`HostLimits::optimal`] and [`HostLimits::limit_for`] only.
    pub fn recorded_optimal(&self, host: &str) -> Option<u32> {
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

    /// Record a measured throughput-optimal connection count for
    /// `host` (#1240 (1)). Never above a refusal cap the host is
    /// already known by. Confirmation (proof-pack A2): recording the
    /// same live value again confirms it; recording a different one
    /// replaces the record and restarts confirmation at one
    /// observation, so a single contradicting probe drops any
    /// applied optimum back to unconfirmed instead of silently
    /// becoming the new bound.
    pub fn record_optimal(&self, host: &str, optimal: u32) {
        let optimal = optimal.max(1);
        let now = Instant::now();
        let mut hosts = self.hosts.lock().unwrap();
        Self::sweep_dead(&mut hosts, now);
        let l = hosts.entry(host.to_owned()).or_insert(Learned {
            cap: 0,
            seen: 0,
            at: now,
            optimal: None,
            optimal_seen: 0,
            optimal_at: None,
        });
        if !l.cap_live(now) {
            // The cap half is forgotten on its own clock; a fresh
            // optimum starts from no cap, not from the stale one.
            l.cap = 0;
            l.seen = 0;
            l.at = now;
        }
        let value = if l.cap_live(now) && l.seen >= NEEDED {
            optimal.min(l.cap)
        } else {
            optimal
        };
        if l.live_optimal(now) == Some(value) {
            l.optimal_seen += 1;
        } else {
            l.optimal = Some(value);
            l.optimal_seen = 1;
        }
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
                if let Some(opt) = l.applied_optimal(now) {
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
        Self::sweep_dead(&mut hosts, now);
        let l = hosts.entry(host.to_owned()).or_insert(Learned {
            cap: working,
            seen: 0,
            at: now,
            optimal: None,
            optimal_seen: 0,
            optimal_at: None,
        });
        if !l.cap_live(now) {
            // The cap half starts over on its own clock; a live optimum
            // is kept (it decays separately), a dead one is dropped.
            let keep = l.live_optimal(now);
            let keep_seen = if keep.is_some() { l.optimal_seen } else { 0 };
            *l = Learned {
                cap: working,
                seen: 0,
                at: now,
                optimal: keep,
                optimal_seen: keep_seen,
                optimal_at: keep.and(l.optimal_at),
            };
        }
        l.cap = l.cap.max(working);
        l.seen += 1;
        l.at = now;
        if l.seen >= NEEDED
            && let Some(opt) = l.live_optimal(now)
            && opt > l.cap
        {
            // The cap clamps the recorded optimum to a new value:
            // that value was never itself observed, so its
            // confirmation restarts (proof-pack A2).
            l.optimal = Some(l.cap);
            l.optimal_seen = 1;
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
    /// refusal cap, the applied (confirmed) optimal, or the stricter
    /// of the two, so a confirmed optimum surfaces in the exceptions
    /// list as the sketch on #1240 asked. An unconfirmed optimum is
    /// not displayed: it is not in effect.
    pub fn learned(&self) -> Vec<(String, u32)> {
        let now = Instant::now();
        let mut hosts = self.hosts.lock().unwrap();
        // This walks the whole table anyway: drop the dead on the way
        // past, so a long-lived process sheds them here too, not only
        // when a lookup happens to revisit the host.
        hosts.retain(|_, l| !l.dead(now));
        let mut v: Vec<(String, u32)> = hosts
            .iter()
            .filter_map(|(h, l)| {
                let cap = (l.cap_live(now) && l.seen >= NEEDED).then_some(l.cap);
                match (cap, l.applied_optimal(now)) {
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

    /// Ported from the closed PR #1318 (`throughput_optimal_limits_learning`),
    /// with the confirmation gate of proof-pack A2 added: one
    /// observation records, two agreeing observations apply.
    #[test]
    fn throughput_optimal_limits_learning() {
        let h = HostLimits::default();
        assert_eq!(h.optimal("cdn.example.com"), None);
        assert_eq!(h.limit_for("cdn.example.com", 16), 16);

        // One observation (e.g. 2 for a fast CDN) is only recorded.
        h.record_optimal("cdn.example.com", 2);
        assert_eq!(h.recorded_optimal("cdn.example.com"), Some(2));
        assert_eq!(h.optimal("cdn.example.com"), None, "not yet confirmed");
        assert_eq!(h.limit_for("cdn.example.com", 16), 16, "bounds nothing yet");
        assert!(h.learned().is_empty(), "not in effect, not displayed");

        // A second, agreeing observation applies it.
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

    /// Proof-pack A2: a single observation never applies, and a
    /// contradicting observation drops an applied optimum back to
    /// unconfirmed instead of silently replacing the bound — the
    /// wrong value can neither clamp later downloads on one reading
    /// nor lock itself in against re-measurement.
    #[test]
    fn an_optimum_applies_only_after_two_agreeing_observations() {
        let h = HostLimits::default();
        h.record_optimal("x.org", 8);
        assert_eq!(h.recorded_optimal("x.org"), Some(8));
        assert_eq!(h.optimal("x.org"), None);
        assert_eq!(h.limit_for("x.org", 16), 16);

        h.record_optimal("x.org", 8);
        assert_eq!(h.optimal("x.org"), Some(8));
        assert_eq!(h.limit_for("x.org", 16), 8);

        // One contradicting observation: the applied bound falls,
        // the new value is only a fresh, unconfirmed record.
        h.record_optimal("x.org", 4);
        assert_eq!(h.recorded_optimal("x.org"), Some(4));
        assert_eq!(h.optimal("x.org"), None);
        assert_eq!(h.limit_for("x.org", 16), 16);
        assert!(h.learned().is_empty());

        // And it, too, needs a second agreeing observation.
        h.record_optimal("x.org", 4);
        assert_eq!(h.optimal("x.org"), Some(4));
        assert_eq!(h.limit_for("x.org", 16), 4);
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
                optimal_seen: 2,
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
        h.record_optimal("x.org", 8);
        assert_eq!(h.cap("x.org"), None, "the optimum did not revive the cap");
        assert_eq!(h.optimal("x.org"), Some(8), "not clamped by the dead cap");
        assert_eq!(h.limit_for("x.org", 16), 8);
        assert_eq!(h.learned(), vec![("x.org".to_owned(), 8)]);
    }

    /// The table is bounded by forgetting, not just by decay: past
    /// `SWEEP_AT` entries a write drops every dead one, so hosts
    /// downloaded from once and never revisited do not accumulate
    /// for the process's life. (Entries here are dead on the cap's
    /// clock alone — no optimum was ever recorded for them.)
    #[test]
    fn the_table_forgets_dead_hosts_in_bulk() {
        let h = HostLimits::default();
        let old = Instant::now() - (DECAY + Duration::from_secs(60));
        {
            let mut hosts = h.hosts.lock().unwrap();
            for i in 0..=SWEEP_AT {
                hosts.insert(
                    format!("dead-{i}.org"),
                    Learned {
                        cap: 0,
                        seen: 0,
                        at: old,
                        optimal: None,
                        optimal_seen: 0,
                        optimal_at: None,
                    },
                );
            }
        }
        h.record_optimal("live.org", 4);
        assert_eq!(
            h.hosts.lock().unwrap().len(),
            1,
            "the sweep dropped the dead, the live write stayed"
        );
        assert_eq!(h.recorded_optimal("live.org"), Some(4));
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

    /// The learning key (maintainer's note on #1240, 6961812724):
    /// host and effective port, with a scheme-default port spelled
    /// or omitted keying the same, and one port's learned values
    /// never leaking into another port of the same host.
    #[test]
    fn keys_carry_the_effective_port() {
        let key = |u: &str| key_for(&Url::parse(u).unwrap());
        assert_eq!(key("http://x.org/a"), "x.org:80");
        assert_eq!(
            key("http://x.org:80/a"),
            "x.org:80",
            "default port, spelled"
        );
        assert_eq!(key("https://x.org/a"), "x.org:443");
        assert_eq!(key("http://x.org:8080/a"), "x.org:8080");
        assert_eq!(key("http://127.0.0.1:9/a"), "127.0.0.1:9");

        let h = HostLimits::default();
        let k8080 = key("http://x.org:8080/");
        h.record_optimal(&k8080, 4);
        h.record_optimal(&k8080, 4);
        assert_eq!(h.optimal(&k8080), Some(4));
        assert_eq!(
            h.optimal(&key("http://x.org/")),
            None,
            "port 80 is another service"
        );
        assert_eq!(h.recorded_optimal(&key("https://x.org/")), None);
        assert_eq!(h.limit_for(&key("http://x.org/"), 16), 16);
        assert_eq!(h.learned(), vec![(k8080, 4)]);
    }

    /// The spellings of one host that must key the same, each pinned
    /// to where its normalization happens: case and IDN are the URL
    /// parser's (it lowercases domains and punycodes them before
    /// `host_str` answers), userinfo is no part of the host at all,
    /// and the trailing dot is `key_for`'s own (the parser keeps it).
    /// IPv6 literals keep their brackets, so a key can never be
    /// misread as host:port of something else.
    #[test]
    fn keys_normalize_the_same_host() {
        let key = |u: &str| key_for(&Url::parse(u).unwrap());
        assert_eq!(key("http://EXAMPLE.com/a"), "example.com:80", "case");
        assert_eq!(
            key("http://example.com./a"),
            "example.com:80",
            "a trailing dot is the same host"
        );
        assert_eq!(
            key("http://user:pass@example.com/a"),
            "example.com:80",
            "userinfo is not the host"
        );
        assert_eq!(
            key("http://münchen.de/a"),
            "xn--mnchen-3ya.de:80",
            "IDN keys by its punycode"
        );
        assert_eq!(key("http://[::1]:8080/a"), "[::1]:8080", "IPv6 literal");
        assert_eq!(key("http://[::1]/a"), "[::1]:80");
        assert_eq!(key("ftp://x.org/a"), "x.org:21", "ftp's known default");
        // And the normalized spellings really do share one entry.
        let h = HostLimits::default();
        h.record_optimal(&key("http://EXAMPLE.com./a"), 4);
        h.record_optimal(&key("http://example.com/a"), 4);
        assert_eq!(h.optimal(&key("http://example.com:80/a")), Some(4));
    }
}
