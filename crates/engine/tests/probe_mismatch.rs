//! #1240 (1) mismatch follow-up (prototype side): what the stepping
//! buys when the fixed setting is wrong for the host. Paired with
//! `probe_mismatch_baseline.rs` on main under identical conditions
//! (same machine, file sizes, fault parameters, retry_delay; the only
//! variables are the wanted ceiling and the stepping itself).
//! Run with `--test-threads=1` for comparable timings.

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

fn limits_opts(max_connections: u32) -> (Arc<mdm_engine::hosts::HostLimits>, Options) {
    let limits = Arc::new(mdm_engine::hosts::HostLimits::default());
    let opts = Options {
        host_limits: Some(limits.clone()),
        max_connections,
        retry_delay: std::time::Duration::from_millis(50),
        ..Options::default()
    };
    (limits, opts)
}

/// (e) The host pays per connection (rate=1M) and the wanted ceiling
/// is the usual 8, but the prototype starts at 2 and steps. The fixed
/// baseline pair runs the same host pinned at wanted=2 (a setting too
/// low for this host) — this side shows what the stepping recovers
/// inside a single first download.
/// The learning key the engine derives for this lab's URLs
/// (host + effective port, hosts::key_for).
fn key(s: &LabServer) -> String {
    s.addr().to_string()
}

#[tokio::test]
async fn mismatch_e_setting_too_low() {
    let s = server("rate=1M").await;
    let (limits, opts) = limits_opts(8);
    let r = run(&s, "/gen/64M/e.bin?seed=51", 51, 64 << 20, opts).await;
    println!(
        "MISMATCH E PROTO rate=1M 64MiB ceiling=8: {:.2}s max_conc={} 503={} recorded={:?}",
        r.secs,
        r.max_conc,
        r.n503,
        limits.recorded_optimal(&key(&s))
    );
    assert_eq!(limits.recorded_optimal(&key(&s)), Some(8));
}

/// (f) The host refuses past 4 connections (rate=512K&max_conns=4,
/// the scenario-C faults) and the wanted ceiling is 16 — twice the
/// usual default, four times the host's cap. Before the remaining-work
/// gate the stepping walked 2 → 4 → 8, ate 5 refusals at 8 and learned
/// the cap; since the gate (fix round, 2026-11-28) the step to 8 is
/// not taken — the work left would not fill a window — so nothing is
/// refused, no cap is learned, and the judged 4 settles as the optimum.
/// What changed and what it cost is recorded as observed.
#[tokio::test]
async fn mismatch_f_setting_too_high() {
    let s = server("rate=512K&max_conns=4").await;
    let (limits, opts) = limits_opts(16);
    let r = run(&s, "/gen/16M/f.bin?seed=52", 52, 16 << 20, opts).await;
    println!(
        "MISMATCH F PROTO rate=512K&max_conns=4 16MiB ceiling=16: {:.2}s max_conc={} 503={} cap={:?} recorded={:?}",
        r.secs,
        r.max_conc,
        r.n503,
        limits.cap(&key(&s)),
        limits.recorded_optimal(&key(&s))
    );
    assert_eq!(r.n503, 0, "the gate never opens past the cap on this file");
    assert_eq!(limits.cap(&key(&s)), None);
    assert_eq!(limits.recorded_optimal(&key(&s)), Some(4));
}
