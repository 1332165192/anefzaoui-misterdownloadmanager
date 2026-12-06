//! Learned per-host connection limits (beyond IDM, D-012).
//!
//! - **Refusal caps**: when a host refuses extra connections while others to it are receiving
//!   data, it allows at least those: the most ever seen working at a refusal is the cap
//!   (counting connections still connecting, or keeping the smallest count, learned 1 for a
//!   host that allows 2: benchmark 2026-10-30). After two such observations the cap applies, to
//!   this download and to later ones, instead of every extra connection using up its retries
//!   (wasted time, and a risk of being banned). Forgotten after [`DECAY`], in memory only.
//! - **Best counts** (#1240, part 1, only while Options → Connection's "Learn the best number
//!   of connections for each server" is on): the connection count a host measured best at
//!   (`crate::stepping`). One applies only after two agreeing measurements, never above the
//!   download's own number (the user's, or a site's), and is cleared by a refusal. Kept in the
//!   data folder's `hosts.json` (its own small file: not the download list, not the settings
//!   export, whose values are this computer's and line's), the newest [`KEEP`] hosts, each
//!   forgotten after [`OPTIMAL_DECAY`].
//!
//! Both are keyed by host and port ([`key_for`]).

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

/// The learning key for a URL: host and effective port. The same host on another port is
/// another service (a test server, a mirror, a proxy front) with its own limits. The port is
/// the URL's own or its scheme's default (`Url::port_or_known_default`, as the engine's origin
/// comparisons have it), so `http://h/a` and `http://h:80/a` share one key; a scheme without
/// a known default port keys by host alone.
pub fn key_for(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    // A fully-qualified trailing dot names the same host; the URL parser keeps it. (Case, IDN
    // and IPv6 brackets are already normalized by the time `host_str` answers.)
    let host = host.strip_suffix('.').unwrap_or(host);
    match url.port_or_known_default() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// An address standing for a key's server, to match it against the user's site patterns
/// (`mdm_ipc::siterules::matches`): port 443 as https, any other as http.
pub fn key_url(key: &str) -> Option<Url> {
    let scheme = if key.ends_with(":443") {
        "https"
    } else {
        "http"
    };
    Url::parse(&format!("{scheme}://{key}/")).ok()
}

/// A key as a person reads it: the host alone on its scheme's usual port (80, 443), else
/// host:port.
pub fn shown(key: &str) -> String {
    key_url(key)
        .and_then(|u| {
            let host = u.host_str()?.to_owned();
            Some(match u.port() {
                Some(port) => format!("{host}:{port}"),
                None => host,
            })
        })
        .unwrap_or_else(|| key.to_owned())
}

/// How long a learned cap lasts without being seen again: a refusal is a passing signal.
pub const DECAY: Duration = Duration::from_secs(10 * 60);
/// How long a learned best count lasts: long enough to repay the first downloads' stepping
/// across sessions, short enough to be measured again weekly (a line changes).
pub const OPTIMAL_DECAY: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Observations before a cap or a best count applies (one can be a hiccup).
const NEEDED: u32 = 2;
/// Past this many remembered hosts, a write forgets the dead ones first.
const SWEEP_AT: usize = 1024;
/// The most hosts `hosts.json` keeps: the newest.
pub const KEEP: usize = 500;

#[derive(Debug, Default)]
pub struct HostLimits {
    hosts: Mutex<HashMap<String, Learned>>,
    /// Hosts a download is stepping (`crate::stepping`): one at a time per host, across
    /// downloads, or they would read each other's traffic as their own.
    stepping: Mutex<HashSet<String>>,
    /// Downloads running their connections now (`Running`): the stepping waits for a line of
    /// its own.
    running: AtomicUsize,
    /// `hosts.json`, where best counts are kept between runs; None: memory only.
    file: Option<PathBuf>,
    /// Held while the file is written, so writes never interleave.
    saving: Mutex<()>,
}

#[derive(Debug, Clone, Copy)]
struct Learned {
    cap: u32,
    seen: u32,
    /// When the refusal cap was last seen (its `DECAY` clock).
    at: Instant,
    /// The connection count measured best (#1240, part 1).
    optimal: Option<u32>,
    /// Agreeing measurements of `optimal`: it applies from `NEEDED` on.
    optimal_seen: u32,
    /// When `optimal` was last measured, in seconds since 1970 (its own `OPTIMAL_DECAY` clock,
    /// a wall clock since it outlives the program).
    optimal_at: u64,
}

impl Learned {
    fn empty(now: Instant) -> Self {
        Learned {
            cap: 0,
            seen: 0,
            at: now,
            optimal: None,
            optimal_seen: 0,
            optimal_at: 0,
        }
    }

    fn cap_live(&self, now: Instant) -> bool {
        self.seen > 0 && now.duration_since(self.at) < DECAY
    }

    fn optimal_live(&self, wall: u64) -> bool {
        self.optimal.is_some() && wall.saturating_sub(self.optimal_at) < OPTIMAL_DECAY.as_secs()
    }

    fn dead(&self, now: Instant, wall: u64) -> bool {
        !self.cap_live(now) && !self.optimal_live(wall)
    }

    fn applied_cap(&self, now: Instant) -> Option<u32> {
        (self.cap_live(now) && self.seen >= NEEDED).then_some(self.cap)
    }

    /// The recorded best, confirmed or not.
    fn live_optimal(&self, wall: u64) -> Option<u32> {
        self.optimal.filter(|_| self.optimal_live(wall))
    }

    /// The best that applies: live and confirmed by `NEEDED` agreeing measurements.
    fn applied_optimal(&self, wall: u64) -> Option<u32> {
        self.live_optimal(wall)
            .filter(|_| self.optimal_seen >= NEEDED)
    }

    fn clear_optimal(&mut self) {
        self.optimal = None;
        self.optimal_seen = 0;
        self.optimal_at = 0;
    }
}

/// Seconds since 1970, now.
fn wall_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `hosts.json`: the best counts, by key.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    hosts: HashMap<String, SavedBest>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct SavedBest {
    best: u32,
    seen: u32,
    /// Seconds since 1970.
    at: u64,
}

/// A download running its connections, counted while it lives (`HostLimits::running`).
pub struct Running(Arc<HostLimits>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
    }
}

impl HostLimits {
    /// A table that keeps its best counts in `file` (`hosts.json` in the data folder), with
    /// what the file already holds. A missing or unreadable file starts empty.
    pub fn open(file: PathBuf) -> Self {
        let now = Instant::now();
        let wall = wall_now();
        let saved: Saved = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut hosts = HashMap::new();
        for (key, s) in newest(saved.hosts, wall) {
            hosts.insert(
                key,
                Learned {
                    optimal: Some(s.best.max(1)),
                    optimal_seen: s.seen,
                    optimal_at: s.at,
                    ..Learned::empty(now)
                },
            );
        }
        HostLimits {
            hosts: Mutex::new(hosts),
            file: Some(file),
            ..HostLimits::default()
        }
    }

    /// Write the best counts to the file, if there is one (the newest `KEEP`, the live only).
    fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        // The lock first, then the snapshot: a later write always carries the later state.
        let _writing = self.saving.lock().unwrap();
        let wall = wall_now();
        let all: HashMap<String, SavedBest> = self
            .hosts
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(k, l)| {
                Some((
                    k.clone(),
                    SavedBest {
                        best: l.live_optimal(wall)?,
                        seen: l.optimal_seen,
                        at: l.optimal_at,
                    },
                ))
            })
            .collect();
        let saved = Saved {
            hosts: newest(all, wall).collect(),
        };
        let Ok(bytes) = serde_json::to_vec_pretty(&saved) else {
            return;
        };
        // Beside it, then over it: a crash mid-write leaves the old file whole.
        let tmp = file.with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, file).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// Forget every best count (the switch was turned off), on disk too. The file is written
    /// on a thread of its own (returned, for tests): this is called from the window's.
    pub fn forget_optima(self: &Arc<Self>) -> Option<std::thread::JoinHandle<()>> {
        let mut changed = false;
        {
            let wall = wall_now();
            let now = Instant::now();
            let mut hosts = self.hosts.lock().unwrap();
            for l in hosts.values_mut() {
                changed |= l.optimal.is_some();
                l.clear_optimal();
            }
            hosts.retain(|_, l| !l.dead(now, wall));
        }
        (changed && self.file.is_some()).then(|| {
            let me = self.clone();
            std::thread::spawn(move || me.save())
        })
    }

    /// Count a download running its connections until the guard drops.
    pub fn running(self: &Arc<Self>) -> Running {
        self.running.fetch_add(1, Ordering::SeqCst);
        Running(self.clone())
    }

    /// More than one download is running (the caller's own among them).
    pub fn others_running(&self) -> bool {
        self.running.load(Ordering::SeqCst) > 1
    }

    /// Forget every dead entry once the table has grown past `SWEEP_AT`. Called on the write
    /// paths, the only ones that can grow the table.
    fn sweep_dead(hosts: &mut HashMap<String, Learned>, now: Instant, wall: u64) {
        if hosts.len() > SWEEP_AT {
            hosts.retain(|_, l| !l.dead(now, wall));
        }
    }

    /// The entry for `host`, unless it is dead (then it goes).
    fn live<T>(&self, host: &str, f: impl FnOnce(&Learned, Instant, u64) -> T) -> Option<T> {
        let now = Instant::now();
        let wall = wall_now();
        let mut hosts = self.hosts.lock().unwrap();
        match hosts.get(host) {
            Some(l) if l.dead(now, wall) => {
                hosts.remove(host);
                None
            }
            Some(l) => Some(f(l, now, wall)),
            None => None,
        }
    }

    /// The connections `host` is known to allow, if learned.
    pub fn cap(&self, host: &str) -> Option<u32> {
        self.live(host, |l, now, _| l.applied_cap(now)).flatten()
    }

    /// The best connection count for `host`, if one applies (measured twice alike). Only a
    /// download with the learning on uses it ([`HostLimits::limit_for`]).
    pub fn optimal(&self, host: &str) -> Option<u32> {
        self.live(host, |l, _, wall| l.applied_optimal(wall))
            .flatten()
    }

    /// The recorded best for `host`, confirmed or not (for tests and the event log).
    pub fn recorded_optimal(&self, host: &str) -> Option<u32> {
        self.live(host, |l, _, wall| l.live_optimal(wall)).flatten()
    }

    /// Record a measured best count for `host` (`crate::stepping` records only a measured one:
    /// a step from it didn't pay, below the download's ceiling). Never above a refusal cap the
    /// host is known by. The same value again confirms it; another replaces it and starts its
    /// confirmation over, so one contradicting measurement takes an applied value back out.
    pub fn record_optimal(&self, host: &str, optimal: u32) {
        let optimal = optimal.max(1);
        {
            let now = Instant::now();
            let wall = wall_now();
            let mut hosts = self.hosts.lock().unwrap();
            Self::sweep_dead(&mut hosts, now, wall);
            let l = hosts
                .entry(host.to_owned())
                .or_insert_with(|| Learned::empty(now));
            let value = l.applied_cap(now).map_or(optimal, |cap| optimal.min(cap));
            if l.live_optimal(wall) == Some(value) {
                l.optimal_seen += 1;
            } else {
                l.optimal = Some(value);
                l.optimal_seen = 1;
            }
            l.optimal_at = wall;
        }
        self.save();
    }

    /// The connections a download from `host` that wants `wanted` may open: never more than
    /// `wanted` (the user's number, or a site's), nor a learned refusal cap; with the learning
    /// on (`learn`), nor a best count that applies.
    pub fn limit_for(&self, host: &str, wanted: u32, learn: bool) -> u32 {
        self.live(host, |l, now, wall| {
            let mut limit = wanted;
            if let Some(cap) = l.applied_cap(now) {
                limit = limit.min(cap);
            }
            if learn && let Some(opt) = l.applied_optimal(wall) {
                limit = limit.min(opt);
            }
            limit.max(1)
        })
        .unwrap_or(wanted)
    }

    /// Take the one stepping slot for `host`; false when another download is stepping it.
    /// Given back by [`HostLimits::end_stepping`] (`crate::stepping::StepSlot`).
    pub fn try_begin_stepping(&self, host: &str) -> bool {
        self.stepping.lock().unwrap().insert(host.to_owned())
    }

    /// Give the stepping slot for `host` back.
    pub fn end_stepping(&self, host: &str) {
        self.stepping.lock().unwrap().remove(host);
    }

    /// An extra connection to `host` was refused while `working` others were receiving data.
    /// Returns the cap once it applies. A refusal also clears a best count learned for the
    /// host: measured on a host that now refuses, it is no longer to be trusted.
    pub fn refused(&self, host: &str, working: u32) -> Option<u32> {
        let working = working.max(1);
        let (cap, cleared) = {
            let now = Instant::now();
            let wall = wall_now();
            let mut hosts = self.hosts.lock().unwrap();
            Self::sweep_dead(&mut hosts, now, wall);
            let l = hosts
                .entry(host.to_owned())
                .or_insert_with(|| Learned::empty(now));
            if !l.cap_live(now) {
                // The cap half starts over on its own clock.
                l.cap = working;
                l.seen = 0;
            }
            l.cap = l.cap.max(working);
            l.seen += 1;
            l.at = now;
            let cleared = l.optimal.is_some();
            l.clear_optimal();
            ((l.seen >= NEEDED).then_some(l.cap), cleared)
        };
        if cleared {
            self.save();
        }
        cap
    }

    /// `working` connections to `host` are receiving data at once: a learned cap below that
    /// was too low (refusals can arrive before an accepted connection's first byte) — raise it.
    /// (It never raises a best count: that is a speed measurement, not a refusal's.)
    pub fn working(&self, host: &str, working: u32) {
        let mut hosts = self.hosts.lock().unwrap();
        if let Some(l) = hosts.get_mut(host)
            && l.seen > 0
            && working > l.cap
        {
            l.cap = working;
        }
    }

    /// Everything learned that applies, for display: (key, limit), the refusal cap, and with
    /// `with_best` (the learning on) a confirmed best count too, the stricter of the two.
    /// Show a key with [`shown`].
    pub fn learned(&self, with_best: bool) -> Vec<(String, u32)> {
        let now = Instant::now();
        let wall = wall_now();
        let mut hosts = self.hosts.lock().unwrap();
        hosts.retain(|_, l| !l.dead(now, wall));
        let mut v: Vec<(String, u32)> = hosts
            .iter()
            .filter_map(|(h, l)| {
                let best = l.applied_optimal(wall).filter(|_| with_best);
                let limit = match (l.applied_cap(now), best) {
                    (Some(c), Some(o)) => c.min(o),
                    (Some(c), None) => c,
                    (None, Some(o)) => o,
                    (None, None) => return None,
                };
                Some((h.clone(), limit))
            })
            .collect();
        v.sort();
        v
    }
}

/// The live ones of `all`, the newest `KEEP`.
fn newest(all: HashMap<String, SavedBest>, wall: u64) -> impl Iterator<Item = (String, SavedBest)> {
    let mut v: Vec<(String, SavedBest)> = all
        .into_iter()
        .filter(|(k, s)| {
            !k.is_empty() && s.best >= 1 && wall.saturating_sub(s.at) < OPTIMAL_DECAY.as_secs()
        })
        .collect();
    v.sort_by(|a, b| b.1.at.cmp(&a.1.at).then_with(|| a.0.cmp(&b.0)));
    v.truncate(KEEP);
    v.into_iter()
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
        assert_eq!(h.learned(false), vec![("x.org".to_owned(), 3)]);
    }

    #[test]
    fn a_best_count_applies_after_two_agreeing_measurements() {
        let h = HostLimits::default();
        h.record_optimal("x.org", 4);
        assert_eq!(h.recorded_optimal("x.org"), Some(4));
        assert_eq!(h.optimal("x.org"), None, "one measurement");
        assert_eq!(h.limit_for("x.org", 16, true), 16);
        assert!(h.learned(true).is_empty(), "not in effect, not shown");

        h.record_optimal("x.org", 4);
        assert_eq!(h.optimal("x.org"), Some(4));
        assert_eq!(h.limit_for("x.org", 16, true), 4);
        assert_eq!(h.learned(true), vec![("x.org".to_owned(), 4)]);

        // A contradicting measurement takes it back out, and needs its own second.
        h.record_optimal("x.org", 2);
        assert_eq!(h.optimal("x.org"), None);
        assert_eq!(h.limit_for("x.org", 16, true), 16);
        h.record_optimal("x.org", 2);
        assert_eq!(h.limit_for("x.org", 16, true), 2);
    }

    #[test]
    fn a_best_count_is_never_above_the_setting_and_applies_only_with_the_learning_on() {
        let h = HostLimits::default();
        h.record_optimal("x.org", 4);
        h.record_optimal("x.org", 4);
        // The user's number (or a site's) is the ceiling: lower stays lower.
        assert_eq!(h.limit_for("x.org", 2, true), 2);
        assert_eq!(h.limit_for("x.org", 1, true), 1);
        // The switch off: as if nothing had been learned, and nothing shown.
        assert_eq!(h.limit_for("x.org", 16, false), 16);
        assert!(h.learned(false).is_empty());
    }

    #[test]
    fn a_refusal_clears_a_best_count_and_never_becomes_one() {
        let h = HostLimits::default();
        h.record_optimal("x.org", 8);
        h.record_optimal("x.org", 8);
        assert_eq!(h.optimal("x.org"), Some(8));
        h.refused("x.org", 3);
        assert_eq!(h.recorded_optimal("x.org"), None, "cleared, not clamped");
        h.refused("x.org", 3);
        assert_eq!(h.cap("x.org"), Some(3));
        assert_eq!(h.limit_for("x.org", 16, true), 3, "the cap alone");
        // When the cap fades (10 minutes), nothing of it is left behind as a week-long value.
        {
            let mut hosts = h.hosts.lock().unwrap();
            let l = hosts.get_mut("x.org").unwrap();
            l.at = Instant::now() - (DECAY + Duration::from_secs(60));
        }
        assert_eq!(h.limit_for("x.org", 16, true), 16);
        assert_eq!(h.optimal("x.org"), None);
    }

    #[test]
    fn a_best_count_is_recorded_within_a_live_cap() {
        let h = HostLimits::default();
        h.refused("x.org", 3);
        h.refused("x.org", 3);
        h.record_optimal("x.org", 4);
        assert_eq!(h.recorded_optimal("x.org"), Some(3));
    }

    #[test]
    fn the_best_count_outlives_the_cap_and_fades_on_its_own_clock() {
        let h = HostLimits::default();
        let now = Instant::now();
        let wall = wall_now();
        let l = Learned {
            cap: 4,
            seen: 2,
            at: now,
            optimal: Some(4),
            optimal_seen: 2,
            optimal_at: wall,
        };
        let later = now + DECAY + Duration::from_secs(60);
        assert!(!l.cap_live(later));
        assert!(l.optimal_live(wall + DECAY.as_secs() + 60));
        assert!(!l.dead(later, wall + DECAY.as_secs() + 60));
        let week = wall + OPTIMAL_DECAY.as_secs() + 60;
        assert!(l.dead(later, week));
        assert_eq!(l.applied_optimal(week), None);
        // A best count measured a week ago is gone on lookup.
        h.hosts.lock().unwrap().insert(
            "x.org".to_owned(),
            Learned {
                optimal_at: wall - OPTIMAL_DECAY.as_secs() - 60,
                ..l
            },
        );
        assert_eq!(h.limit_for("x.org", 16, true), 4, "the cap still lives");
    }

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
                        cap: 2,
                        seen: 2,
                        ..Learned::empty(old)
                    },
                );
            }
        }
        h.record_optimal("live.org", 4);
        assert_eq!(h.hosts.lock().unwrap().len(), 1);
        assert_eq!(h.recorded_optimal("live.org"), Some(4));
    }

    #[test]
    fn one_stepping_per_host_at_a_time() {
        let h = HostLimits::default();
        assert!(h.try_begin_stepping("x.org"));
        assert!(!h.try_begin_stepping("x.org"), "a second one for a host");
        assert!(h.try_begin_stepping("y.org"), "another host is free");
        h.end_stepping("x.org");
        assert!(h.try_begin_stepping("x.org"), "the slot is given back");
    }

    #[test]
    fn running_downloads_are_counted() {
        let h = Arc::new(HostLimits::default());
        let a = h.running();
        assert!(!h.others_running(), "only its own");
        let b = h.running();
        assert!(h.others_running());
        drop(a);
        assert!(!h.others_running());
        drop(b);
    }

    #[test]
    fn best_counts_are_kept_in_their_file_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hosts.json");
        let h = HostLimits::open(file.clone());
        h.record_optimal("a.org:443", 4);
        h.record_optimal("a.org:443", 4);
        h.record_optimal("b.org:80", 2);
        // Refusal caps are never written: they last minutes.
        h.refused("c.org:80", 2);
        h.refused("c.org:80", 2);
        let again = HostLimits::open(file.clone());
        assert_eq!(again.optimal("a.org:443"), Some(4), "confirmed, still");
        assert_eq!(again.recorded_optimal("b.org:80"), Some(2));
        assert_eq!(again.optimal("b.org:80"), None, "still one measurement");
        assert_eq!(again.cap("c.org:80"), None);
        // A refusal clears it on disk too.
        again.refused("a.org:443", 2);
        assert_eq!(
            HostLimits::open(file.clone()).recorded_optimal("a.org:443"),
            None
        );
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("c.org"), "{text}");
        assert!(!dir.path().join("hosts.json.tmp").exists());
    }

    #[test]
    fn the_file_keeps_the_newest_hosts_and_drops_the_old() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hosts.json");
        let wall = wall_now();
        let mut hosts = HashMap::new();
        for i in 0..(KEEP + 20) {
            hosts.insert(
                format!("h{i}.org:443"),
                SavedBest {
                    best: 2,
                    seen: 2,
                    at: wall - i as u64,
                },
            );
        }
        hosts.insert(
            "old.org:443".to_owned(),
            SavedBest {
                best: 2,
                seen: 2,
                at: wall - OPTIMAL_DECAY.as_secs() - 1,
            },
        );
        std::fs::write(&file, serde_json::to_vec(&Saved { hosts }).unwrap()).unwrap();
        let h = HostLimits::open(file.clone());
        assert_eq!(h.hosts.lock().unwrap().len(), KEEP);
        assert_eq!(h.optimal("h0.org:443"), Some(2), "the newest stay");
        assert_eq!(h.optimal(&format!("h{}.org:443", KEEP + 10)), None);
        assert_eq!(h.optimal("old.org:443"), None, "a week old: dropped");
        // A broken file is no reason not to start.
        std::fs::write(&file, b"{not json").unwrap();
        assert!(HostLimits::open(file).learned(true).is_empty());
    }

    #[test]
    fn forgetting_clears_memory_and_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hosts.json");
        let h = Arc::new(HostLimits::open(file.clone()));
        h.record_optimal("a.org:443", 4);
        h.record_optimal("a.org:443", 4);
        let writing = h.forget_optima().expect("something to forget");
        assert_eq!(h.recorded_optimal("a.org:443"), None);
        writing.join().unwrap();
        assert!(HostLimits::open(file).learned(true).is_empty());
        // Nothing left to forget: nothing written.
        assert!(h.forget_optima().is_none());
    }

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
        assert_eq!(h.optimal(&key("http://x.org/")), None, "another service");
        assert_eq!(h.learned(true), vec![(k8080, 4)]);
    }

    #[test]
    fn keys_normalize_the_same_host() {
        let key = |u: &str| key_for(&Url::parse(u).unwrap());
        assert_eq!(key("http://EXAMPLE.com/a"), "example.com:80", "case");
        assert_eq!(
            key("http://example.com./a"),
            "example.com:80",
            "trailing dot"
        );
        assert_eq!(key("http://user:pass@example.com/a"), "example.com:80");
        assert_eq!(key("http://münchen.de/a"), "xn--mnchen-3ya.de:80", "IDN");
        assert_eq!(key("http://[::1]:8080/a"), "[::1]:8080", "IPv6 literal");
        assert_eq!(key("http://[::1]/a"), "[::1]:80");
        assert_eq!(key("ftp://x.org/a"), "x.org:21");
    }

    #[test]
    fn keys_read_as_a_person_writes_a_server() {
        // The usual ports drop out; another stays, so two services of one host read apart.
        assert_eq!(shown("example.com:443"), "example.com");
        assert_eq!(shown("example.com:80"), "example.com");
        assert_eq!(shown("example.com:8080"), "example.com:8080");
        assert_eq!(shown("[::1]:443"), "[::1]");
        assert_eq!(shown("127.0.0.1:9"), "127.0.0.1:9");
        // And they match the user's site patterns as the download's own address would.
        let url = key_url("dl.example.com:443").unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.port_or_known_default(), Some(443));
        assert_eq!(
            key_url("dl.example.com:8080")
                .unwrap()
                .port_or_known_default(),
            Some(8080)
        );
    }
}
