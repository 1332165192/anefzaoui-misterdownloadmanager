//! The probing controller for #1240 (1): learn the connection count a host
//! gives the best total speed at, by starting low and stepping up only while
//! the total speed pays for the extra connection.
//!
//! The design is arifrhm's sketch on #1240 (comment 6939810981), approved by
//! the maintainer (comment 6961812724) with four cautions, three of which
//! shape this code directly:
//! - a probe connection starts slow, so a step is judged over a window long
//!   enough for it to reach its pace: [`OBSERVE`] is 3 s, longer than the
//!   engine's own `SHED_GRACE` (2 s, download.rs) after which a connection's
//!   speed is first believed;
//! - one probe at a time per host, across downloads too: the lock lives in
//!   [`crate::hosts::HostLimits`], which every download of a host shares;
//! - the lab server comes first: this state machine is pure (time and byte
//!   counts are handed in), so its decisions are unit-tested without a
//!   network, and `tests/probe_lab.rs` runs it against the lab server.
//!
//! The fourth caution — keying what is learned by host and port — is met
//! in [`crate::hosts::key_for`]: every lookup and record in download.rs
//! goes through it. The key is taken from the download's target, the
//! address after redirects, so what is learned is filed under the host
//! that actually serves the file (a GitHub release link's optimum lands
//! on its CDN host, not on github.com). If that target is switched
//! mid-download, the probe here is voided instead: speeds measured
//! across the switch are no single host's measurement.
//!
//! What is learned is committed only once it is believed: when the download
//! finishes, or once the settled count has held for [`STEADY`] of steady
//! download (the sketch's "completed or steady for ≥ 30 s" rule). A window
//! in which a connection stood still for the disk says nothing about the
//! network: it is skipped, as `note_link` skips such windows (download.rs).
//!
//! Three guards keep the probing from charging for measurements it cannot
//! make (the fix round after the proof-pack audit, 2026-11-28):
//! - a size gate ([`worth_probing`]): a file too small to be judged even
//!   once is never probed — it would pay the full tuition for no
//!   information (audit A9);
//! - a remaining-work gate (in [`Probe::on_tick`]): a step is taken only
//!   when the work a new connection could still take fills at least one
//!   more window at the speed just measured — a step that cannot be fed
//!   cannot be judged;
//! - a void switch ([`Probe::void`]): when the server turns out to ignore
//!   ranges, the download is a single stream and its speed is not a
//!   measurement of any connection count; a voided probe neither steps
//!   nor records (audit A1).

use std::time::{Duration, Instant};

/// No judging before the connections have had the engine's own grace to
/// reach their pace (`SHED_GRACE` in download.rs is 2 s).
const WARMUP: Duration = Duration::from_secs(2);
/// How long one connection count is watched before it is judged: long
/// enough that a connection opened at the step has itself passed
/// `SHED_GRACE` and brought a measurable share.
pub(crate) const OBSERVE: Duration = Duration::from_secs(3);
/// A step up is kept only when the total speed grew by at least this much
/// (the sketch's δ of 5–8 %; the middle of the range).
const GAIN: f64 = 1.06;
/// A settled count must hold this long, mid-download, before it is
/// recorded; a finished download records it at once.
const STEADY: Duration = Duration::from_secs(30);

/// The per-connection speed the size gate reckons with: the lab's
/// canonical per-connection cap, and a fair mid-range figure for a real
/// link. The gate errs on the safe side of it — a slower host only makes
/// a gated-out file behave exactly as it does without probing (a missed
/// measurement, never a loss), while a faster host is the case the gate
/// exists for: the file would be gone before one window could be judged.
const REF_CONN_SPEED: u64 = 1 << 20; // 1 MiB/s

/// Whether a download of `size` bytes, starting at `start` connections,
/// can repay probing at all. Before the first window can be judged, the
/// download must live through [`WARMUP`] plus one [`OBSERVE`] window at
/// the start count; a file the start count would finish inside that
/// horizon (at the reference speed) ends before it teaches anything, and
/// probing it is tuition for no information. `size` 0 — a length the
/// engine does not know — is never worth probing: no duration can be
/// estimated, and such a download takes the un-probed path unchanged.
pub(crate) fn worth_probing(size: u64, start: u32) -> bool {
    size > u64::from(start.max(1)) * REF_CONN_SPEED * (WARMUP + OBSERVE).as_secs()
}

/// What the supervisor should do after a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Nothing changes.
    None,
    /// Open connections up to this total.
    Spawn(u32),
}

/// The state of one download's probing. Pure: the supervisor hands in the
/// time, the bytes received so far (the same counter `note_link` reads)
/// and whether the disk held a connection still inside the window.
#[derive(Debug)]
pub struct Probe {
    /// Never open more than this (the download's own ceiling: the wanted
    /// count, a learned refusal cap, the file's size).
    ceiling: u32,
    /// Connections allowed open now.
    allowed: u32,
    started: Instant,
    /// The window under judgement: when it began, the bytes received by
    /// then, and the count it judges. None during warmup.
    window: Option<(Instant, u64, u32)>,
    /// The total speed of the previous judged window, bytes/s.
    prev_rate: Option<u64>,
    /// The count the last step was taken from: what to settle on when
    /// that step does not pay.
    prev_step_from: Option<u32>,
    /// The count settled on, and since when. The count before the step
    /// that stopped paying, or the ceiling when every step paid.
    settled: Option<(u32, Instant)>,
    /// The latest refusal cap the supervisor reported for this host
    /// during the probe: a step never opens past it. (A cap at or
    /// below the count under judgement settles the probe instead —
    /// see `on_cap` — but a cap between that count and the ceiling
    /// still has to bound the next step.)
    cap_seen: Option<u32>,
    recorded: bool,
    /// The download turned out not to be a multi-connection download at
    /// all (the server ignores ranges): nothing it does is a measurement.
    voided: bool,
}

impl Probe {
    /// Probing a download that may open `ceiling` connections and starts
    /// with `start` of them (the sketch's N₀: the learned optimum, or 2).
    pub fn new(ceiling: u32, start: u32, now: Instant) -> Self {
        Probe {
            ceiling: ceiling.max(1),
            allowed: start.clamp(1, ceiling.max(1)),
            started: now,
            window: None,
            prev_rate: None,
            prev_step_from: None,
            settled: None,
            cap_seen: None,
            recorded: false,
            voided: false,
        }
    }

    /// The download is not what it seemed — a single stream, whose speed
    /// measures no connection count. A voided probe takes no further
    /// steps and records nothing, whatever it had settled on before.
    pub fn void(&mut self) {
        self.voided = true;
    }

    /// Connections allowed open now.
    pub fn allowed(&self) -> u32 {
        self.allowed
    }

    /// The count settled on, if the stepping has ended.
    pub fn settled(&self) -> Option<u32> {
        self.settled.map(|(n, _)| n)
    }

    /// Judge the window under way. `total` is every byte received so far;
    /// `disk_held` says a connection stood still for the disk inside this
    /// window, which voids it (the bytes then say what the disk let
    /// through, not what the network did); `remaining` is the work a new
    /// connection could still take (the planner's unclaimed bytes), which
    /// gates the step: work that would be gone inside one window at the
    /// speed just measured cannot judge the count it would be taken at.
    pub fn on_tick(&mut self, now: Instant, total: u64, disk_held: bool, remaining: u64) -> Act {
        if self.voided || self.settled.is_some() {
            return Act::None;
        }
        if now.duration_since(self.started) < WARMUP {
            return Act::None;
        }
        let Some((wstart, wbytes, _wcount)) = self.window else {
            self.window = Some((now, total, self.allowed));
            return Act::None;
        };
        let took = now.duration_since(wstart);
        if took < OBSERVE {
            return Act::None;
        }
        if disk_held {
            // Not a window that says anything: start it over.
            self.window = Some((now, total, self.allowed));
            return Act::None;
        }
        let speed = crate::download::rate(total.saturating_sub(wbytes), took);
        self.window = Some((now, total, self.allowed));
        match self.prev_rate {
            // The first judged window only sets the bar: step up once and
            // see what the extra connection brings.
            None => {
                self.prev_rate = Some(speed);
                self.step_or_settle(now, remaining, speed)
            }
            Some(prev) => {
                let gained = prev > 0 && (speed as f64) >= (prev as f64) * GAIN;
                self.prev_rate = Some(speed);
                if gained {
                    self.step_or_settle(now, remaining, speed)
                } else {
                    // The last step did not pay: the count it was taken
                    // from is the optimum. (When the very first step does
                    // not pay, that is the start count.)
                    let opt = self.settled_candidate();
                    self.settled = Some((opt, now));
                    Act::None
                }
            }
        }
    }

    /// The count to settle on when a step stops paying: the one before the
    /// last step taken. Tracked implicitly: `allowed` is the count under
    /// judgement; the previous count is what the last step came from.
    fn settled_candidate(&self) -> u32 {
        self.prev_step_from.unwrap_or(self.allowed)
    }

    /// Step up, unless the work left for a new connection would be gone
    /// before the stepped-to count could be judged — less than one
    /// window's worth at the speed just measured. Then the count under
    /// judgement is the best measurable one and the stepping ends there:
    /// a connection opened onto work that cannot fill a window sends
    /// nothing and teaches nothing.
    fn step_or_settle(&mut self, now: Instant, remaining: u64, speed: u64) -> Act {
        if speed > 0 && remaining < speed.saturating_mul(OBSERVE.as_secs()) {
            self.settled = Some((self.allowed, now));
            return Act::None;
        }
        self.step(now)
    }

    /// Step the allowed count up (doubling, as the sketch's lab table has
    /// it: 2 → 4 → 8), or settle at the ceiling when already there. A
    /// refusal cap reported during the probe bounds the step too: the
    /// host has said its limit, and opening past it would only buy a
    /// refusal.
    fn step(&mut self, now: Instant) -> Act {
        if self.allowed >= self.ceiling {
            self.settled = Some((self.ceiling, now));
            return Act::None;
        }
        let mut next = self.allowed.saturating_mul(2).min(self.ceiling);
        if let Some(cap) = self.cap_seen {
            next = next.min(cap);
        }
        if next <= self.allowed {
            // The cap leaves no room to step (it sits at the count
            // under judgement without having settled the probe, e.g.
            // reported before the first window): that count stands.
            self.settled = Some((self.allowed, now));
            return Act::None;
        }
        self.prev_step_from = Some(self.allowed);
        self.allowed = next;
        Act::Spawn(next)
    }

    /// A refusal cap learned mid-download at or below the count under
    /// judgement ends the stepping there: the host has said its limit.
    /// A cap above that count is remembered and bounds the next step
    /// (see `step`).
    pub fn on_cap(&mut self, now: Instant, cap: u32) {
        if cap >= 1 {
            self.cap_seen = Some(cap);
            if self.settled.is_none() && cap <= self.allowed {
                self.settled = Some((cap, now));
            }
        }
    }

    /// The download ended. What can honestly be recorded: a count already
    /// settled on, or — when a step was taken on a judged window but the
    /// stepped-to count was never judged itself — the count that window
    /// was judged at (it paid to step from it; the step itself is unproven,
    /// so it is not what is recorded). Nothing was judged at all (the
    /// download finished inside the first window): nothing is recorded —
    /// a guess wearing a measurement's clothes.
    pub fn finish(&mut self, now: Instant) -> Option<u32> {
        if self.voided {
            return None;
        }
        if self.settled.is_none() && self.prev_rate.is_some() {
            let opt = self.prev_step_from.unwrap_or(self.allowed);
            self.settled = Some((opt, now));
        }
        self.should_record(now, true)
    }

    /// Whether what was settled on should be recorded now: at once when
    /// the download is complete, or once it has held for [`STEADY`].
    /// Records once only.
    pub fn should_record(&mut self, now: Instant, complete: bool) -> Option<u32> {
        if self.recorded || self.voided {
            return None;
        }
        let (opt, since) = self.settled?;
        if complete || now.duration_since(since) >= STEADY {
            self.recorded = true;
            Some(opt)
        } else {
            None
        }
    }
}

/// Holds a host's probe slot (see [`crate::hosts::HostLimits`]) for the
/// life of a download, giving it back however the download ends.
pub struct ProbeSlot {
    limits: std::sync::Arc<crate::hosts::HostLimits>,
    host: String,
}

impl ProbeSlot {
    pub fn new(limits: std::sync::Arc<crate::hosts::HostLimits>, host: String) -> Self {
        ProbeSlot { limits, host }
    }
}

impl Drop for ProbeSlot {
    fn drop(&mut self) {
        self.limits.end_probe(&self.host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    /// A probe at `n` connections bringing `rate` bytes/s, ticked every
    /// 500 ms from `t0`, with the byte counter advancing accordingly.
    /// `remaining` is the work a new connection could still take, held
    /// constant (the scenarios here do not turn on its exact drain).
    fn drive(p: &mut Probe, t0: Instant, secs: u32, rates: &[(u32, u64)]) -> Vec<Act> {
        drive_left(p, t0, secs, rates, u64::MAX)
    }

    fn drive_left(
        p: &mut Probe,
        t0: Instant,
        secs: u32,
        rates: &[(u32, u64)],
        remaining: u64,
    ) -> Vec<Act> {
        let mut acts = Vec::new();
        let mut total: u64 = 0;
        let mut at = t0;
        for _ in 0..secs * 2 {
            at += Duration::from_millis(500);
            let n = p.allowed();
            let r = rates
                .iter()
                .find(|(c, _)| *c == n)
                .map(|(_, r)| *r)
                .unwrap_or(0);
            total += r / 2;
            acts.push(p.on_tick(at, total, false, remaining));
        }
        acts
    }

    #[test]
    fn per_connection_caps_step_to_the_ceiling() {
        // Every connection brings 1 MiB/s of its own: the total doubles
        // with every step, so every step pays and it settles at the cap.
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20), (8, 8 << 20)];
        let acts = drive(&mut p, t0, 20, &rates);
        assert!(acts.contains(&Act::Spawn(4)), "{acts:?}");
        assert!(acts.contains(&Act::Spawn(8)), "{acts:?}");
        assert_eq!(p.settled(), Some(8));
    }

    #[test]
    fn a_shared_link_settles_back_at_the_start() {
        // One link of 8 MiB/s however many connections share it: the step
        // to 4 brings nothing, so the start (2) is the optimum.
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 8 << 20), (4, 8 << 20), (8, 8 << 20)];
        drive(&mut p, t0, 20, &rates);
        assert_eq!(p.settled(), Some(2));
    }

    #[test]
    fn nothing_is_judged_during_warmup_or_short_windows() {
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        assert_eq!(p.on_tick(t0 + S, 10 << 20, false, u64::MAX), Act::None);
        assert_eq!(p.settled(), None);
        // Warmup over: the first tick only opens the window.
        assert_eq!(p.on_tick(t0 + 2 * S, 10 << 20, false, u64::MAX), Act::None);
        // Two seconds into a three-second window: still nothing.
        assert_eq!(p.on_tick(t0 + 4 * S, 20 << 20, false, u64::MAX), Act::None);
        assert_eq!(p.settled(), None);
    }

    #[test]
    fn a_disk_held_window_is_skipped_not_judged() {
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        p.on_tick(t0 + 2 * S, 0, false, u64::MAX); // open the window
        // The window closes with the disk holding: it is restarted, and
        // the (disk-shaped) speed in it sets no bar.
        assert_eq!(p.on_tick(t0 + 5 * S, 1 << 20, true, u64::MAX), Act::None);
        assert_eq!(p.prev_rate, None);
    }

    #[test]
    fn recording_waits_for_steady_or_completion() {
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 8 << 20), (4, 8 << 20)];
        drive(&mut p, t0, 12, &rates);
        let (opt, since) = p.settled.expect("settled");
        assert_eq!(opt, 2);
        // Not yet: mid-download and not steady for STEADY.
        assert_eq!(p.should_record(since + 10 * S, false), None);
        // Steady long enough.
        assert_eq!(p.should_record(since + STEADY, false), Some(2));
        // And only once.
        assert_eq!(p.should_record(since + STEADY, true), None);
    }

    #[test]
    fn completion_records_at_once() {
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 8 << 20), (4, 8 << 20)];
        drive(&mut p, t0, 12, &rates);
        let (_, since) = p.settled.expect("settled");
        assert_eq!(p.should_record(since + S, true), Some(2));
    }

    #[test]
    fn finishing_mid_step_records_the_judged_count() {
        // Per-connection caps, but the download ends during the window at
        // 4 (stepped to, never judged): what is recorded is 2, the count
        // whose window was judged and paid — not the unproven 4.
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20)];
        drive(&mut p, t0, 7, &rates);
        assert_eq!(p.allowed(), 4);
        assert_eq!(p.settled(), None);
        assert_eq!(p.finish(t0 + 7 * S), Some(2));
    }

    #[test]
    fn finishing_unjudged_records_nothing() {
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 2 << 20)];
        drive(&mut p, t0, 3, &rates);
        assert_eq!(p.finish(t0 + 3 * S), None);
    }

    #[test]
    fn a_learned_cap_ends_the_stepping() {
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        p.on_cap(t0 + S, 2);
        assert_eq!(p.settled(), Some(2));
    }

    #[test]
    fn a_cap_above_the_count_still_bounds_the_step() {
        // The host's refusal cap is learned at 3 while the probe sits
        // at 2: the step must land on 3, not double past it to 4, and
        // with nowhere left to step the probe settles at the cap —
        // the host's own answer to how many it allows.
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        p.on_cap(t0, 3);
        let rates = [(2, 2 << 20), (3, 3 << 20), (4, 4 << 20)];
        let acts = drive(&mut p, t0, 20, &rates);
        assert!(acts.contains(&Act::Spawn(3)), "{acts:?}");
        assert!(!acts.contains(&Act::Spawn(4)), "{acts:?}");
        assert_eq!(p.settled(), Some(3));
    }

    #[test]
    fn the_size_gate_admits_only_files_that_can_be_judged() {
        // At the start count of 2 and the reference 1 MiB/s a connection,
        // the warmup-plus-one-window horizon is 5 s ≈ 10 MiB of work.
        assert!(!worth_probing(4 << 20, 2), "a 4 MiB file ends unjudged");
        assert!(
            !worth_probing(10 << 20, 2),
            "exactly the horizon is not enough"
        );
        assert!(worth_probing((10 << 20) + 1, 2));
        assert!(worth_probing(64 << 20, 2));
        assert!(!worth_probing(0, 2), "an unknown length is never probed");
        // The horizon scales with the start count.
        assert!(!worth_probing(5 << 20, 1));
        assert!(worth_probing((5 << 20) + 1, 1));
    }

    #[test]
    fn a_step_onto_too_little_work_settles_instead() {
        // Per-connection caps (every step would pay), but the work left
        // would not fill one window at the measured speed: the step is
        // not taken, and the judged count is what settles.
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20), (8, 8 << 20)];
        let acts = drive_left(&mut p, t0, 10, &rates, 1 << 20);
        assert!(acts.iter().all(|a| *a == Act::None), "{acts:?}");
        assert_eq!(p.settled(), Some(2));
        // The window at 2 was judged, so 2 is honestly recordable.
        assert_eq!(p.finish(t0 + 10 * S), Some(2));
    }

    #[test]
    fn a_step_onto_plenty_of_work_proceeds() {
        // The same rates with work to spare: the gate stays out of the
        // way and the stepping runs to the ceiling.
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20), (8, 8 << 20)];
        let acts = drive_left(&mut p, t0, 20, &rates, 1 << 30);
        assert!(acts.contains(&Act::Spawn(4)), "{acts:?}");
        assert!(acts.contains(&Act::Spawn(8)), "{acts:?}");
        assert_eq!(p.settled(), Some(8));
    }

    #[test]
    fn a_voided_probe_records_nothing() {
        // A shared link settles the probe at 2 with a judged window;
        // then the download turns out to be a single stream (the server
        // ignores ranges): the settled count was never a measurement of
        // a connection count, and nothing may be recorded.
        let t0 = Instant::now();
        let mut p = Probe::new(8, 2, t0);
        let rates = [(2, 8 << 20), (4, 8 << 20)];
        drive(&mut p, t0, 12, &rates);
        assert_eq!(p.settled(), Some(2));
        p.void();
        assert_eq!(
            p.on_tick(t0 + 13 * S, 100 << 20, false, u64::MAX),
            Act::None
        );
        assert_eq!(p.finish(t0 + 13 * S), None);
        assert_eq!(p.should_record(t0 + 13 * S + STEADY, true), None);
    }
}
