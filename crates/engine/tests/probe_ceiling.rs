//! #1240 (1) ceiling evidence (prototype side, lab-only): scenario A
//! (`rate=1M` per connection) with the wanted ceiling raised to 16
//! and 32, to measure how far the doubling steps climb when the
//! ceiling does not bind, and what the extra steps cost. The
//! ceiling=8 pair for the same scenario is `probe_lab.rs` scenario A
//! / `probe_mismatch.rs` scenario E. Same machine, same file, same
//! faults; the only variable is `max_connections`.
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

async fn run_ceiling(ceiling: u32, seed: u64, mib: u64) {
    let s = server("rate=1M").await;
    let limits = Arc::new(mdm_engine::hosts::HostLimits::default());
    let opts = Options {
        host_limits: Some(limits.clone()),
        max_connections: ceiling,
        retry_delay: std::time::Duration::from_millis(50),
        ..Options::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let req = Request {
        url: s
            .url(&format!("/gen/{mib}M/c.bin?seed={seed}"))
            .parse()
            .unwrap(),
        headers: Default::default(),
        dest: Destination::Dir(dir.path().to_owned()),
    };
    let t = Instant::now();
    let out = Download::start(req, opts)
        .wait()
        .await
        .expect("download succeeds");
    let secs = t.elapsed().as_secs_f64();
    assert!(content_ok(&out.path, seed, mib << 20), "content mismatch");
    tokio::time::timeout(std::time::Duration::from_secs(20), s.settled())
        .await
        .expect("every request ends");
    let log = s.log();
    println!(
        "CEILING {ceiling} rate=1M {mib}MiB: {:.2}s max_conc={} 503={} recorded={:?}",
        secs,
        max_concurrent(&log),
        log.iter().filter(|e| e.status == 503).count(),
        limits.recorded_optimal(&key(&s))
    );
    assert!(
        limits.recorded_optimal(&key(&s)).is_some(),
        "an optimum is learned"
    );
}

/// The learning key the engine derives for this lab's URLs
/// (host + effective port, hosts::key_for).
fn key(s: &LabServer) -> String {
    s.addr().to_string()
}

#[tokio::test]
async fn ceiling_16_climb() {
    run_ceiling(16, 61, 64).await;
}

#[tokio::test]
async fn ceiling_32_climb() {
    run_ceiling(32, 62, 64).await;
}

/// The 256 MiB tier of the ceiling question (fullrun §4.4 follow-up):
/// at 64 MiB the remaining-work gate binds before the ceiling does,
/// so 16 and 32 both settle at 8 and the tier cannot tell whether
/// stepping would climb past 8 given room. At 256 MiB each step has
/// a window's worth of work left for far longer. Ignored by
/// default: one pass is three 256 MiB lab downloads (minutes); run
/// explicitly with `--ignored` when gathering ceiling evidence.
/// The numbers feed the safety-cap question for the maintainer
/// (fullrun §4.5); nothing in the engine reads them.
#[tokio::test]
#[ignore]
async fn ceiling_256m_climb() {
    run_ceiling(8, 71, 256).await;
    run_ceiling(16, 72, 256).await;
    run_ceiling(32, 73, 256).await;
}
