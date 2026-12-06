//! Learning a host's best number of connections (#1240, part 1), when Options → Connection's
//! "Learn the best number of connections for each server" is on (off by default:
//! `Options::learn_connections`).
//!
//! A download from a host with nothing learned yet starts at two connections and doubles them
//! (2 → 4 → 8) while each step still buys total speed, never past the download's own ceiling:
//! the user's number of connections or a site's exception, a learned refusal cap, the file's
//! size. (The engine already calls a download's first request "the probe",
//! `Ctx::probe_answered`; this stepping is another thing, hence its own name.)
//!
//! - A step is judged over [`OBSERVE`] (3 s), which opens [`WARMUP`] (2 s, the engine's own
//!   `SHED_GRACE` in download.rs) after the step: the new connections' connect, TLS and slow
//!   start are not averaged into the window that judges them.
//! - One stepping per host at a time, across downloads (the slot is in
//!   [`crate::hosts::HostLimits`]), and only while no other download runs: downloads sharing a
//!   line would read each other's traffic as their own (download.rs's `supervise` voids the
//!   stepping when another download starts).
//! - Only an *interior* best is recorded: a step that did not pay, taken below the ceiling. A
//!   climb that paid all the way to the ceiling only says "at least that many"; a refusal cap
//!   or the end of the work says nothing about speed. None of those records anything, so a
//!   recorded count never holds back a user who later allows more.
//! - What is learned is committed when the download completes, or once its count has held for
//!   [`STEADY`] of steady download.
//! - A window in which a connection stood still for the disk is skipped (the bytes then say
//!   what the disk let through); a server found to ignore ranges, or a switch to another
//!   address, voids the stepping ([`Stepper::void`]).
//!
//! The state machine is pure (time and byte counts are handed in), so every decision is unit
//! tested here without a network.

use std::time::{Duration, Instant};

/// No judging before the connections have had the engine's own grace to reach their pace
/// (`SHED_GRACE` in download.rs is 2 s), at the start and after every step.
const WARMUP: Duration = Duration::from_secs(2);
/// How long one connection count is watched before it is judged.
pub(crate) const OBSERVE: Duration = Duration::from_secs(3);
/// A step up is kept only when the total speed grew by at least this much (6 %).
const GAIN: f64 = 1.06;
/// A settled count must hold this long, mid-download, before it is recorded; a completed
/// download records it at once.
const STEADY: Duration = Duration::from_secs(30);

/// The speed of one connection the size gate reckons with (1 MiB/s, the lab's usual
/// per-connection cap). A slower host only makes a gated-out file go as it would without the
/// learning; a faster one is what the gate is for: the file would be gone before one window
/// could be judged.
const REF_CONN_SPEED: u64 = 1 << 20;

/// Whether a download of `size` bytes, starting at `start` connections, can teach anything:
/// it must outlive [`WARMUP`] plus one [`OBSERVE`] window at the start count (at the reference
/// speed). An unknown length (0) never is.
pub(crate) fn worth_stepping(size: u64, start: u32) -> bool {
    size > u64::from(start.max(1)) * REF_CONN_SPEED * (WARMUP + OBSERVE).as_secs()
}

/// What may rule the stepping out for one download, decided before it starts (the size and
/// the room to step are checked beside it).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Gate {
    /// The switch is on for this download (`Options::learn_connections`): off by default, off
    /// for a site with its own number of connections and for a debrid service's link.
    pub on: bool,
    /// A speed limit of any kind: the speed measured would be the limit's.
    pub limited: bool,
    /// A per-request byte cap (a chunked video stream): its requests aren't opened by count.
    pub request_cap: bool,
    /// FTP: its connections aren't opened by count either.
    pub ftp: bool,
    /// A POST, or the browser-like connection (#668): held to one connection until a 206
    /// shows the server takes ranges. A second POST may do a form's work twice.
    pub held: bool,
    /// The server is known to ignore ranges: one stream, no count to measure.
    pub single_stream: bool,
    /// Part of the file was already here (a resume): it goes on at the full count.
    pub resumed: bool,
    /// Another download is running: the line is shared.
    pub others_running: bool,
    /// A learned best count already applies to this host.
    pub learned: bool,
}

impl Gate {
    /// Nothing rules the stepping out.
    pub(crate) fn open(&self) -> bool {
        self.on
            && !self.limited
            && !self.request_cap
            && !self.ftp
            && !self.held
            && !self.single_stream
            && !self.resumed
            && !self.others_running
            && !self.learned
    }
}

/// What the supervisor should do after a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// Nothing changes.
    None,
    /// Open connections up to this total.
    Spawn(u32),
}

/// One download's stepping. Pure: the supervisor hands in the time, the bytes received so far
/// and whether the disk held a connection still inside the window.
#[derive(Debug)]
pub struct Stepper {
    /// Never open more than this (the download's own ceiling).
    ceiling: u32,
    /// Connections allowed open now.
    allowed: u32,
    /// The start, or the last step: no window opens before [`WARMUP`] after it.
    since: Instant,
    /// The window under way: when it began and the bytes received by then.
    window: Option<(Instant, u64)>,
    /// The total speed of the last judged window, bytes/s.
    prev_rate: Option<u64>,
    /// The count the last step was taken from: the best one when that step did not pay.
    prev_step_from: Option<u32>,
    /// The count settled on, and since when.
    settled: Option<(u32, Instant)>,
    /// The settled count is a measured best: a step from it did not pay, below the ceiling.
    /// Only such a count is recorded.
    interior: bool,
    /// The latest refusal cap seen for this host during the stepping: no step opens past it.
    cap_seen: Option<u32>,
    recorded: bool,
    /// The download turned out to be no multi-connection download: nothing it does measures
    /// a connection count.
    voided: bool,
}

impl Stepper {
    /// Stepping a download that may open `ceiling` connections, starting with `start`.
    pub fn new(ceiling: u32, start: u32, now: Instant) -> Self {
        Stepper {
            ceiling: ceiling.max(1),
            allowed: start.clamp(1, ceiling.max(1)),
            since: now,
            window: None,
            prev_rate: None,
            prev_step_from: None,
            settled: None,
            interior: false,
            cap_seen: None,
            recorded: false,
            voided: false,
        }
    }

    /// The download isn't what it seemed (a single stream, another address): no more steps,
    /// nothing recorded, whatever was settled on before.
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

    /// Judge the window under way. `total` is every byte received so far; `disk_held` says a
    /// connection stood still for the disk inside this window, which voids the window;
    /// `remaining` is the work a new connection could still take (the planner's unclaimed
    /// bytes): a step onto less than one window's worth at the speed just measured could not
    /// be judged, so it isn't taken.
    pub fn on_tick(&mut self, now: Instant, total: u64, disk_held: bool, remaining: u64) -> Act {
        if self.voided || self.settled.is_some() {
            return Act::None;
        }
        if now.duration_since(self.since) < WARMUP {
            return Act::None;
        }
        let Some((wstart, wbytes)) = self.window else {
            self.window = Some((now, total));
            return Act::None;
        };
        let took = now.duration_since(wstart);
        if took < OBSERVE {
            return Act::None;
        }
        self.window = Some((now, total));
        if disk_held {
            return Act::None;
        }
        let speed = crate::download::rate(total.saturating_sub(wbytes), took);
        let paid = match self.prev_rate {
            // The first judged window only sets the bar.
            None => true,
            Some(prev) => prev > 0 && (speed as f64) >= (prev as f64) * GAIN,
        };
        self.prev_rate = Some(speed);
        if paid {
            return self.step_or_settle(now, remaining, speed);
        }
        // The last step did not pay: the count it was taken from is the best, and it is a
        // measured one (the stepping went past it and gained nothing).
        let best = self.prev_step_from.unwrap_or(self.allowed);
        self.settled = Some((best, now));
        self.interior = best < self.ceiling;
        Act::None
    }

    /// Step up, unless the work left would be gone before the stepped-to count could be
    /// judged. Settling there measures nothing: it isn't recorded.
    fn step_or_settle(&mut self, now: Instant, remaining: u64, speed: u64) -> Act {
        if speed > 0 && remaining < speed.saturating_mul(OBSERVE.as_secs()) {
            self.settled = Some((self.allowed, now));
            return Act::None;
        }
        self.step(now)
    }

    /// Double the allowed count, within the ceiling and a refusal cap seen meanwhile; at the
    /// ceiling (every step paid) the stepping ends without a measured best.
    fn step(&mut self, now: Instant) -> Act {
        let mut next = self.allowed.saturating_mul(2).min(self.ceiling);
        if let Some(cap) = self.cap_seen {
            next = next.min(cap);
        }
        if next <= self.allowed {
            self.settled = Some((self.allowed, now));
            return Act::None;
        }
        self.prev_step_from = Some(self.allowed);
        self.allowed = next;
        // The next window opens once the new connections had their grace.
        self.since = now;
        self.window = None;
        Act::Spawn(next)
    }

    /// A refusal cap learned meanwhile: at or below the count under judgement it ends the
    /// stepping there (the host said its limit, which is no speed measurement: nothing is
    /// recorded); above it, it bounds the next step.
    pub fn on_cap(&mut self, now: Instant, cap: u32) {
        if cap >= 1 {
            self.cap_seen = Some(cap);
            if self.settled.is_none() && cap <= self.allowed {
                self.settled = Some((cap, now));
            }
        }
    }

    /// The download completed: the measured best, if there is one to record.
    pub fn finish(&mut self, now: Instant) -> Option<u32> {
        self.should_record(now, true)
    }

    /// The measured best to record now: at once when the download is complete, or once it
    /// has held for [`STEADY`]. Once only, and never a count that wasn't measured as a best.
    pub fn should_record(&mut self, now: Instant, complete: bool) -> Option<u32> {
        if self.recorded || self.voided || !self.interior {
            return None;
        }
        let (best, since) = self.settled?;
        if complete || now.duration_since(since) >= STEADY {
            self.recorded = true;
            Some(best)
        } else {
            None
        }
    }
}

/// Holds a host's stepping slot (see [`crate::hosts::HostLimits`]) for the life of a
/// download, giving it back however the download ends.
pub struct StepSlot {
    limits: std::sync::Arc<crate::hosts::HostLimits>,
    host: String,
}

impl StepSlot {
    pub fn new(limits: std::sync::Arc<crate::hosts::HostLimits>, host: String) -> Self {
        StepSlot { limits, host }
    }
}

impl Drop for StepSlot {
    fn drop(&mut self) {
        self.limits.end_stepping(&self.host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    /// A stepping at `n` connections bringing `rate` bytes/s, ticked every 500 ms from `t0`.
    fn drive(p: &mut Stepper, t0: Instant, secs: u32, rates: &[(u32, u64)]) -> Vec<Act> {
        drive_left(p, t0, secs, rates, u64::MAX)
    }

    fn drive_left(
        p: &mut Stepper,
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
    fn a_climb_to_the_ceiling_records_nothing() {
        // Every connection brings 1 MiB/s of its own: every step pays, up to the ceiling. That
        // only says "8 or more": recorded, it would hold back a user who later allows 16.
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20), (8, 8 << 20)];
        let acts = drive(&mut p, t0, 40, &rates);
        assert!(acts.contains(&Act::Spawn(4)), "{acts:?}");
        assert!(acts.contains(&Act::Spawn(8)), "{acts:?}");
        assert_eq!(p.settled(), Some(8));
        assert_eq!(p.should_record(t0 + 100 * S, false), None);
        assert_eq!(p.finish(t0 + 100 * S), None);
    }

    #[test]
    fn a_shared_link_records_the_start_count() {
        // One link of 8 MiB/s however many share it: the step to 4 brings nothing, so 2 is the
        // measured best, below the ceiling.
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        let rates = [(2, 8 << 20), (4, 8 << 20), (8, 8 << 20)];
        let acts = drive(&mut p, t0, 30, &rates);
        assert!(!acts.contains(&Act::Spawn(8)), "{acts:?}");
        assert_eq!(p.settled(), Some(2));
        assert_eq!(p.finish(t0 + 30 * S), Some(2));
    }

    #[test]
    fn an_interior_best_is_recorded() {
        // 2 → 4 pays, 4 → 8 doesn't: 4 is the best, under a ceiling of 16.
        let t0 = Instant::now();
        let mut p = Stepper::new(16, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20), (8, 4 << 20), (16, 4 << 20)];
        let acts = drive(&mut p, t0, 40, &rates);
        assert!(acts.contains(&Act::Spawn(8)), "{acts:?}");
        assert!(!acts.contains(&Act::Spawn(16)), "{acts:?}");
        assert_eq!(p.settled(), Some(4));
        assert_eq!(p.finish(t0 + 40 * S), Some(4));
    }

    #[test]
    fn a_step_to_the_ceiling_that_did_not_pay_records_the_count_below() {
        // The step from 4 to the ceiling of 8 brought nothing: 4 is measured, below it.
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20), (8, 4 << 20)];
        drive(&mut p, t0, 40, &rates);
        assert_eq!(p.settled(), Some(4));
        assert_eq!(p.finish(t0 + 40 * S), Some(4));
    }

    #[test]
    fn nothing_is_judged_during_warmup_or_short_windows() {
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        assert_eq!(p.on_tick(t0 + S, 10 << 20, false, u64::MAX), Act::None);
        // Warmup over: the first tick only opens the window.
        assert_eq!(p.on_tick(t0 + 2 * S, 10 << 20, false, u64::MAX), Act::None);
        // Two seconds into a three-second window: still nothing.
        assert_eq!(p.on_tick(t0 + 4 * S, 20 << 20, false, u64::MAX), Act::None);
        assert_eq!(p.settled(), None);
        // The window closes: the first judgement sets the bar and steps.
        assert_eq!(
            p.on_tick(t0 + 5 * S, 30 << 20, false, u64::MAX),
            Act::Spawn(4)
        );
    }

    #[test]
    fn a_step_is_judged_only_after_its_connections_warmed_up() {
        // The step to 4 at 5 s: no window opens before 7 s, so the slow seconds right after
        // the step (here: nothing at all) are not what judges it.
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        p.on_tick(t0 + 2 * S, 0, false, u64::MAX);
        assert_eq!(
            p.on_tick(t0 + 5 * S, 6 << 20, false, u64::MAX),
            Act::Spawn(4)
        );
        // 5..7 s: the new connections connect and bring nothing.
        assert_eq!(p.on_tick(t0 + 6 * S, 6 << 20, false, u64::MAX), Act::None);
        // 7 s: the window opens; 10 s: it closes, at 4 MiB/s, which paid.
        assert_eq!(p.on_tick(t0 + 7 * S, 6 << 20, false, u64::MAX), Act::None);
        assert_eq!(
            p.on_tick(t0 + 10 * S, 18 << 20, false, u64::MAX),
            Act::Spawn(8)
        );
    }

    #[test]
    fn a_disk_held_window_is_skipped_not_judged() {
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        p.on_tick(t0 + 2 * S, 0, false, u64::MAX); // open the window
        assert_eq!(p.on_tick(t0 + 5 * S, 1 << 20, true, u64::MAX), Act::None);
        assert_eq!(p.prev_rate, None);
    }

    #[test]
    fn recording_waits_for_steady_or_completion() {
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        let rates = [(2, 8 << 20), (4, 8 << 20)];
        drive(&mut p, t0, 15, &rates);
        let (best, since) = p.settled.expect("settled");
        assert_eq!(best, 2);
        assert_eq!(p.should_record(since + 10 * S, false), None);
        assert_eq!(p.should_record(since + STEADY, false), Some(2));
        // Once only.
        assert_eq!(p.should_record(since + STEADY, true), None);
    }

    #[test]
    fn finishing_mid_step_records_nothing() {
        // The download ends inside the window at 4 (stepped to, never judged): the step from 2
        // paid, so 2 is no best, and 4 was never measured.
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20)];
        drive(&mut p, t0, 7, &rates);
        assert_eq!(p.allowed(), 4);
        assert_eq!(p.settled(), None);
        assert_eq!(p.finish(t0 + 7 * S), None);
    }

    #[test]
    fn finishing_unjudged_records_nothing() {
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        drive(&mut p, t0, 3, &[(2, 2 << 20)]);
        assert_eq!(p.finish(t0 + 3 * S), None);
    }

    #[test]
    fn a_refusal_cap_ends_the_stepping_and_records_nothing() {
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        p.on_cap(t0 + S, 2);
        assert_eq!(p.settled(), Some(2));
        assert_eq!(p.finish(t0 + 60 * S), None, "a cap is no speed measurement");
    }

    #[test]
    fn a_cap_above_the_count_still_bounds_the_step() {
        // The cap is learned at 3 while the stepping sits at 2: the step lands on 3, not 4,
        // and with nowhere left to step it settles there, recording nothing.
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        p.on_cap(t0, 3);
        let rates = [(2, 2 << 20), (3, 3 << 20), (4, 4 << 20)];
        let acts = drive(&mut p, t0, 30, &rates);
        assert!(acts.contains(&Act::Spawn(3)), "{acts:?}");
        assert!(!acts.contains(&Act::Spawn(4)), "{acts:?}");
        assert_eq!(p.settled(), Some(3));
        assert_eq!(p.finish(t0 + 30 * S), None);
    }

    #[test]
    fn the_size_gate_admits_only_files_that_can_be_judged() {
        // At 2 connections and 1 MiB/s each, warmup plus one window is 5 s ≈ 10 MiB.
        assert!(!worth_stepping(4 << 20, 2), "a 4 MiB file ends unjudged");
        assert!(
            !worth_stepping(10 << 20, 2),
            "exactly the horizon isn't enough"
        );
        assert!(worth_stepping((10 << 20) + 1, 2));
        assert!(worth_stepping(64 << 20, 2));
        assert!(!worth_stepping(0, 2), "an unknown length is never stepped");
        assert!(!worth_stepping(5 << 20, 1));
        assert!(worth_stepping((5 << 20) + 1, 1));
    }

    #[test]
    fn a_step_onto_too_little_work_settles_and_records_nothing() {
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        let rates = [(2, 2 << 20), (4, 4 << 20), (8, 8 << 20)];
        let acts = drive_left(&mut p, t0, 10, &rates, 1 << 20);
        assert!(acts.iter().all(|a| *a == Act::None), "{acts:?}");
        assert_eq!(p.settled(), Some(2));
        assert_eq!(p.finish(t0 + 10 * S), None);
    }

    #[test]
    fn a_voided_stepping_records_nothing() {
        let t0 = Instant::now();
        let mut p = Stepper::new(8, 2, t0);
        let rates = [(2, 8 << 20), (4, 8 << 20)];
        drive(&mut p, t0, 15, &rates);
        assert_eq!(p.settled(), Some(2));
        p.void();
        assert_eq!(
            p.on_tick(t0 + 16 * S, 100 << 20, false, u64::MAX),
            Act::None
        );
        assert_eq!(p.finish(t0 + 16 * S), None);
        assert_eq!(p.should_record(t0 + 16 * S + STEADY, true), None);
    }

    #[test]
    fn the_gate_opens_only_when_nothing_rules_the_stepping_out() {
        let open = Gate {
            on: true,
            ..Gate::default()
        };
        assert!(open.open());
        assert!(!Gate::default().open(), "off by default");
        let ruled_out: [fn(&mut Gate); 8] = [
            |g| g.limited = true,
            |g| g.request_cap = true,
            |g| g.ftp = true,
            // A POST or the browser-like connection: never extra connections while held.
            |g| g.held = true,
            |g| g.single_stream = true,
            |g| g.resumed = true,
            |g| g.others_running = true,
            |g| g.learned = true,
        ];
        for (i, rule) in ruled_out.iter().enumerate() {
            let mut g = open;
            rule(&mut g);
            assert!(!g.open(), "rule {i} must close the gate");
        }
    }
}
