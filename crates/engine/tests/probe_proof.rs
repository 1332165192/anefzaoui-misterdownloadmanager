//! Proof-pack benchmarks for #1240 (1) (see mdm-1240-item1-proof-pack.md):
//! big-file tuition amortization, small-file cost with no size gate, and
//! the no-range (single-stream) path. Same harness and timing method as
//! `probe_lab.rs`; run with `--test-threads=1`.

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
    n_req: usize,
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
        n_req: log.len(),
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

fn limits_opts() -> (Arc<mdm_engine::hosts::HostLimits>, Options) {
    let limits = Arc::new(mdm_engine::hosts::HostLimits::default());
    let opts = Options {
        host_limits: Some(limits.clone()),
        ..fast_opts()
    };
    (limits, opts)
}

/// Big file, per-connection cap: does the fixed stepping tuition shrink
/// as a share of the total when the file is 4x scenario A's?
/// The learning key the engine derives for this lab's URLs
/// (host + effective port, hosts::key_for).
fn key(s: &LabServer) -> String {
    s.addr().to_string()
}

#[tokio::test]
async fn proof_big_file_amortization() {
    let s = server("rate=1M").await;
    let (limits, opts) = limits_opts();
    let r = run(&s, "/gen/256M/a.bin?seed=61", 61, 256 << 20, opts).await;
    println!(
        "PROOF BIG rate=1M 256MiB: {:.2}s max_conc={} req={} 503={} recorded={:?}",
        r.secs,
        r.max_conc,
        r.n_req,
        r.n503,
        limits.recorded_optimal(&key(&s))
    );
}

/// Small file, per-connection cap, no size gate in the prototype: what
/// does starting at 2 cost a 4 MiB download, and is anything recorded?
#[tokio::test]
async fn proof_small_file_cost() {
    let s = server("rate=1M").await;
    let (limits, opts) = limits_opts();
    let r = run(&s, "/gen/4M/a.bin?seed=62", 62, 4 << 20, opts).await;
    println!(
        "PROOF SMALL rate=1M 4MiB: {:.2}s max_conc={} req={} 503={} recorded={:?}",
        r.secs,
        r.max_conc,
        r.n_req,
        r.n503,
        limits.recorded_optimal(&key(&s))
    );
}

/// No-range server (every request answered 200 with the whole file):
/// the download is single-stream in effect. Does the probe engage, and
/// does it record an "optimum" no second connection ever measured?
#[tokio::test]
async fn proof_no_range_attribution() {
    let s = server("no_range=1&rate=1M").await;
    let (limits, opts) = limits_opts();
    let r = run(&s, "/gen/16M/a.bin?seed=63", 63, 16 << 20, opts).await;
    println!(
        "PROOF NORANGE no_range=1&rate=1M 16MiB: {:.2}s max_conc={} req={} 503={} cap={:?} recorded={:?}",
        r.secs,
        r.max_conc,
        r.n_req,
        r.n503,
        limits.cap(&key(&s)),
        limits.recorded_optimal(&key(&s))
    );
}
