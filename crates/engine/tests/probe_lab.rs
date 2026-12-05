//! #1240 (1) probing prototype against the lab server: the four scenarios
//! of the maintainer's lab-first caution on the approved sketch
//! (per-connection cap, shared link cap, refusals past a connection
//! count, a speed limit). Same parameters as the baseline runs on main
//! (`probe_baseline.rs`, results in the prototype record); run with
//! `--test-threads=1` for comparable timings.

use mdm_engine::{Destination, Download, Options, Request};
use mdm_labserver::{Config, Faults, LabServer, LogEntry, content};
use std::sync::Arc;
use std::time::Instant;

async fn server(faults: &str) -> LabServer {
    LabServer::start(Config {
        faults: Faults::parse(faults).unwrap(),
        ..Config::default()
    })
    .await
    .unwrap()
}

fn fast_opts() -> Options {
    Options {
        retry_delay: std::time::Duration::from_millis(50),
        ..Options::default()
    }
}

fn content_ok(path: &std::path::Path, seed: u64, size: u64) -> bool {
    use std::io::Read;
    let mut file = std::fs::File::open(path).unwrap();
    let (mut got, mut want) = (vec![0; 4 << 20], vec![0; 4 << 20]);
    let mut at = 0u64;
    loop {
        let n = file.read(&mut got).unwrap();
        if n == 0 {
            return at == size;
        }
        content::fill(seed, at, &mut want[..n]);
        if got[..n] != want[..n] {
            return false;
        }
        at += n as u64;
    }
}

struct Run {
    secs: f64,
    max_conc: usize,
    n503: usize,
}

async fn run(s: &LabServer, path: &str, seed: u64, size: u64, opts: Options) -> Run {
    s.clear_log();
    let dir = tempfile::tempdir().unwrap();
    let req = Request {
        url: s.url(path).parse().unwrap(),
        headers: Default::default(),
        dest: Destination::Dir(dir.path().to_owned()),
    };
    let t = Instant::now();
    let out = Download::start(req, opts)
        .wait()
        .await
        .expect("download succeeds");
    let secs = t.elapsed().as_secs_f64();
    assert!(content_ok(&out.path, seed, size), "content mismatch");
    tokio::time::timeout(std::time::Duration::from_secs(20), s.settled())
        .await
        .expect("every request ends");
    let log = s.log();
    Run {
        secs,
        max_conc: max_concurrent(&log),
        n503: log.iter().filter(|e| e.status == 503).count(),
    }
}

fn max_concurrent(log: &[LogEntry]) -> usize {
    let mut edges: Vec<(u64, i32)> = log
        .iter()
        .flat_map(|e| [(e.t_start_ms, 1), (e.t_end_ms, -1)])
        .collect();
    edges.sort();
    edges
        .iter()
        .scan(0, |n, (_, d)| {
            *n += d;
            Some(*n)
        })
        .max()
        .unwrap_or(0) as usize
}

/// `/redirect?to=<target>` with the target percent-encoded (the same
/// helper as e2e's).
fn redirect_path(target: &str) -> String {
    let enc: String = target
        .chars()
        .map(|c| match c {
            ':' => "%3A".to_owned(),
            '/' => "%2F".to_owned(),
            '?' => "%3F".to_owned(),
            '=' => "%3D".to_owned(),
            '&' => "%26".to_owned(),
            c => c.to_string(),
        })
        .collect();
    format!("/redirect?to={enc}")
}

fn limits_opts() -> (Arc<mdm_engine::hosts::HostLimits>, Options) {
    let limits = Arc::new(mdm_engine::hosts::HostLimits::default());
    let opts = Options {
        host_limits: Some(limits.clone()),
        ..fast_opts()
    };
    (limits, opts)
}

/// (a) Every connection capped on its own (rate=1M): more connections
/// help, so the stepping should climb to the ceiling of 8 and record
/// it. With the confirmation gate (proof-pack A2) the first record
/// only counts as an observation: the second download probes again,
/// settles at the same count, and thereby confirms it; the third
/// download is the first to start at the learned count at once. The
/// cost is visible in the timings: the stepping is paid on the first
/// two downloads, not just the first.
/// The learning key the engine derives for this lab's URLs
/// (host + effective port, hosts::key_for).
fn key(s: &LabServer) -> String {
    s.addr().to_string()
}

#[tokio::test]
async fn probe_a_per_conn_rate() {
    let s = server("rate=1M").await;
    let (limits, opts) = limits_opts();
    let r1 = run(&s, "/gen/64M/a.bin?seed=41", 41, 64 << 20, opts.clone()).await;
    let recorded = limits.recorded_optimal(&key(&s));
    let applied = limits.optimal(&key(&s));
    let r2 = run(&s, "/gen/64M/b.bin?seed=42", 42, 64 << 20, opts.clone()).await;
    let confirmed = limits.optimal(&key(&s));
    let r3 = run(&s, "/gen/64M/c.bin?seed=46", 46, 64 << 20, opts).await;
    println!(
        "PROBE A rate=1M 64MiB: first {:.2}s max_conc={} 503={} recorded={:?} applied={:?} | second {:.2}s max_conc={} 503={} confirmed={:?} | third {:.2}s max_conc={} 503={}",
        r1.secs,
        r1.max_conc,
        r1.n503,
        recorded,
        applied,
        r2.secs,
        r2.max_conc,
        r2.n503,
        confirmed,
        r3.secs,
        r3.max_conc,
        r3.n503
    );
    assert_eq!(recorded, Some(8), "the ceiling paid at every step");
    assert_eq!(applied, None, "one observation does not apply (A2)");
    assert_eq!(confirmed, Some(8), "the second probe agrees and confirms");
    assert_eq!(
        r3.max_conc, 8,
        "the third download starts at the confirmed count"
    );
    // The first two downloads pay the stepping (windows at 2 and 4
    // before 8); the third runs at the confirmed count from the start.
    // The margin is seconds, not a photo finish.
    assert!(
        r3.secs < r1.secs,
        "third ({:.2}s) should beat first ({:.2}s)",
        r3.secs,
        r1.secs
    );
}

/// (b) One shared link (link_rate=8M): extra connections bring nothing,
/// so the stepping should settle back at the start count and record it.
#[tokio::test]
async fn probe_b_shared_link() {
    let s = server("link_rate=8M").await;
    let (limits, opts) = limits_opts();
    let r1 = run(&s, "/gen/64M/a.bin?seed=43", 43, 64 << 20, opts).await;
    let opt = limits.recorded_optimal(&key(&s));
    println!(
        "PROBE B link_rate=8M 64MiB: {:.2}s max_conc={} 503={} recorded={:?}",
        r1.secs, r1.max_conc, r1.n503, opt
    );
    assert_eq!(opt, Some(2), "a shared link settles at the start count");
    assert_eq!(
        limits.optimal(&key(&s)),
        None,
        "one observation does not apply (A2)"
    );
    assert!(
        r1.max_conc <= 4,
        "it stepped once to look, no further: max_conc={}",
        r1.max_conc
    );
}

/// (c) The host refuses past 4 connections (max_conns answers 503, the
/// lab's refusal). Since the remaining-work gate (fix round, 2026-11-28)
/// the stepping no longer meets the refusal on this file: the steps to 4
/// pay, but by then the work left (~5 MiB) would not fill one window at
/// the measured speed, so the step to 8 — the one that used to trip the
/// refusal and teach the cap — is not taken. No connection is refused,
/// the refusal cap is not learned here, and the judged count settles
/// and is recorded as the optimum. The trade is the gate's design: a
/// step that cannot be judged is not bought with a refusal either; the
/// cap remains learnable on any download whose over-cap step comes
/// while a window's worth of work remains.
#[tokio::test]
async fn probe_c_max_conns() {
    let s = server("rate=512K&max_conns=4").await;
    let (limits, opts) = limits_opts();
    let r1 = run(&s, "/gen/16M/a.bin?seed=44", 44, 16 << 20, opts).await;
    println!(
        "PROBE C rate=512K&max_conns=4 16MiB: {:.2}s max_conc={} 503={} cap={:?} recorded={:?}",
        r1.secs,
        r1.max_conc,
        r1.n503,
        limits.cap(&key(&s)),
        limits.recorded_optimal(&key(&s))
    );
    assert_eq!(r1.n503, 0, "the gate never opens past the cap on this file");
    assert_eq!(
        limits.cap(&key(&s)),
        None,
        "no refusal happened, so no refusal cap can be learned"
    );
    assert_eq!(limits.recorded_optimal(&key(&s)), Some(4));
}

/// (d) A speed limit is on: the measured speed would be the limit, not
/// the host — no probing, and nothing is recorded as an optimum (the
/// maintainer's caution on the approved sketch, #1240 comment
/// 6961812724: never probe under a speed limit or a debrid cap).
/// How many connections the download itself opens under a limit is the
/// planner's own call, not this scenario's contract: upstream #2400
/// (044be096, "connections ask only for what they need") made the
/// planner stop splitting parts a connection finishes quickly at the
/// current pace (`worth_splitting`), so under a 2 MiB/s limit a 16 MiB
/// download now settles at 2 concurrent connections where it used to
/// open 5 (bisected 2026-12-05: parent 39b332d3 -> 5, 044be096 -> 2;
/// the limited time is unchanged, ~8.4 s either way). An earlier
/// version of this test asserted max_conc >= 4 ("connections opened as
/// usual"); that encoded the old planner's habit, not a design rule,
/// so the floor is gone. What stays asserted: nothing is learned, the
/// limit really applies, and probing never pushes concurrency past
/// the configured maximum.
#[tokio::test]
async fn probe_d_speed_limit() {
    let s = server("").await;
    let (limits, mut opts) = limits_opts();
    opts.speed_limit = Some(2 << 20);
    let r1 = run(&s, "/gen/16M/a.bin?seed=45", 45, 16 << 20, opts).await;
    println!(
        "PROBE D speed_limit=2MiB/s 16MiB: {:.2}s max_conc={} 503={} recorded={:?}",
        r1.secs,
        r1.max_conc,
        r1.n503,
        limits.recorded_optimal(&key(&s))
    );
    assert_eq!(
        limits.recorded_optimal(&key(&s)),
        None,
        "nothing learned under a limit"
    );
    assert!(
        r1.secs > 7.0,
        "the limit really applied: {:.2}s for 16 MiB at 2 MiB/s",
        r1.secs
    );
    assert!(
        r1.max_conc <= 8,
        "no probing: never more than the configured 8 connections, max_conc={}",
        r1.max_conc
    );
}

/// (e) A download that arrives by redirect (the shape of every
/// GitHub/Hugging Face release link: a front address 302s to the CDN
/// host that serves the bytes) learns under the host that serves the
/// file, not the host that redirected to it. The engine's target is
/// the address after redirects (`final_url`), and supervise keys by
/// it — keyed by the address the user pasted instead, the optimum
/// measured on the serving host would be filed under a host that
/// never served a byte, and every later download from the same front
/// would re-pay the stepping while the serving host's other users
/// learned nothing. Here the front server only redirects; the back
/// server caps every connection at 1M, as in scenario A, so the
/// stepping settles at the ceiling of 8 and records it.
#[tokio::test]
async fn probe_e_redirect_keys_the_serving_host() {
    let front = server("").await;
    let back = server("rate=1M").await;
    let (limits, opts) = limits_opts();
    let target = back.url("/gen/64M/r.bin?seed=47");
    let dir = tempfile::tempdir().unwrap();
    let req = Request {
        url: front.url(&redirect_path(&target)).parse().unwrap(),
        headers: Default::default(),
        dest: Destination::Dir(dir.path().to_owned()),
    };
    let t = Instant::now();
    let out = Download::start(req, opts)
        .wait()
        .await
        .expect("download succeeds");
    let secs = t.elapsed().as_secs_f64();
    assert!(content_ok(&out.path, 47, 64 << 20), "content mismatch");
    tokio::time::timeout(std::time::Duration::from_secs(20), back.settled())
        .await
        .expect("every request ends");
    println!(
        "PROBE E redirect 64MiB: {:.2}s recorded(back)={:?} recorded(front)={:?}",
        secs,
        limits.recorded_optimal(&key(&back)),
        limits.recorded_optimal(&key(&front))
    );
    assert_eq!(
        limits.recorded_optimal(&key(&back)),
        Some(8),
        "the serving host is what was measured, so it is what is learned"
    );
    assert_eq!(
        limits.recorded_optimal(&key(&front)),
        None,
        "the redirecting host served nothing and learns nothing"
    );
    assert_eq!(limits.cap(&key(&front)), None);
    assert!(
        limits.learned().is_empty(),
        "one observation applies nothing yet (A2)"
    );
}
