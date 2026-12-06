//! #1240, part 1, against the lab server: learning a host's best number of connections
//! (`mdm_engine::stepping`) as a download does it. What these tests check holds however fast
//! the machine is: the switch off changes nothing, the user's number stays the ceiling, a
//! climb to that ceiling is never recorded, nothing is learned under a speed limit, and what is
//! measured is kept on disk and applied.
//! The stepping's decisions themselves (which count it settles on for which speeds) are the
//! unit tests' in `src/stepping.rs`, with time handed in.

use mdm_engine::hosts::HostLimits;
use mdm_engine::{Destination, Download, Options, Request};
use mdm_labserver::{Config, Faults, LabServer, content};
use std::sync::Arc;

async fn server(faults: &str) -> LabServer {
    LabServer::start(Config {
        faults: Faults::parse(faults).unwrap(),
        ..Config::default()
    })
    .await
    .unwrap()
}

/// The learning key the engine derives for the lab's addresses: host and port.
fn key(s: &LabServer) -> String {
    s.addr().to_string()
}

fn opts(limits: &Arc<HostLimits>, connections: u32, learn: bool) -> Options {
    Options {
        max_connections: connections,
        host_limits: Some(limits.clone()),
        learn_connections: learn,
        retry_delay: std::time::Duration::from_millis(50),
        ..Options::default()
    }
}

/// Download `path` (`seed`, `size` bytes) from `s` to its end: its last snapshot (events,
/// connections), after checking every byte.
async fn run(
    s: &LabServer,
    path: &str,
    seed: u64,
    size: u64,
    opts: Options,
) -> mdm_engine::Snapshot {
    let dir = tempfile::tempdir().unwrap();
    let req = Request {
        url: s.url(path).parse().unwrap(),
        headers: Default::default(),
        dest: Destination::Dir(dir.path().to_owned()),
    };
    let dl = Download::start(req, opts);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let snap = loop {
        let snap = dl.snapshot();
        if matches!(
            snap.state,
            mdm_engine::download::State::Done | mdm_engine::download::State::Failed
        ) {
            break snap;
        }
        assert!(std::time::Instant::now() < deadline, "never ended");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    let out = dl.wait().await.expect("download succeeds");
    let mut want = vec![0; size as usize];
    content::fill(seed, 0, &mut want);
    assert!(
        std::fs::read(&out.path).unwrap() == want,
        "content mismatch"
    );
    snap
}

fn said(snap: &mdm_engine::Snapshot, part: &str) -> bool {
    snap.events.iter().any(|e| e.text.contains(part))
}

/// Connections the download opened (each has its own id; a healthy server needs no more).
fn opened(snap: &mdm_engine::Snapshot) -> usize {
    snap.connections.len()
}

/// The switch off (the default): a best count learned before neither bounds the download nor
/// shows, and nothing is stepped or learned. It opens what the user set, as before.
#[tokio::test]
async fn switched_off_a_download_goes_as_it_always_did() {
    let s = server("rate=1M").await;
    let limits = Arc::new(HostLimits::default());
    limits.record_optimal(&key(&s), 2);
    limits.record_optimal(&key(&s), 2);
    let snap = run(
        &s,
        "/gen/16M/off.bin?seed=61",
        61,
        16 << 20,
        opts(&limits, 8, false),
    )
    .await;
    assert!(!said(&snap, "learning its best"), "{:?}", snap.events);
    assert!(!said(&snap, "fastest at"), "{:?}", snap.events);
    assert!(
        opened(&snap) > 2,
        "the learned 2 bounds nothing: opened {}",
        opened(&snap)
    );
    assert!(
        limits.learned(false).is_empty(),
        "nothing shown with the switch off"
    );
}

/// The switch on, a best count of 2 confirmed for the host: the download opens no more than
/// that, says why, and doesn't step.
#[tokio::test]
async fn a_learned_count_bounds_the_download() {
    let s = server("rate=1M").await;
    let limits = Arc::new(HostLimits::default());
    limits.record_optimal(&key(&s), 2);
    limits.record_optimal(&key(&s), 2);
    let snap = run(
        &s,
        "/gen/16M/on.bin?seed=62",
        62,
        16 << 20,
        opts(&limits, 8, true),
    )
    .await;
    assert!(
        said(&snap, "is fastest at 2 connection(s) (learned)"),
        "{:?}",
        snap.events
    );
    assert!(!said(&snap, "learning its best"), "{:?}", snap.events);
    assert!(opened(&snap) <= 2, "opened {}", opened(&snap));
}

/// The user's number stays the ceiling: a download set to 1 opens one, however much was
/// learned above it.
#[tokio::test]
async fn the_users_number_stays_the_ceiling() {
    let s = server("rate=1M").await;
    let limits = Arc::new(HostLimits::default());
    limits.record_optimal(&key(&s), 4);
    limits.record_optimal(&key(&s), 4);
    let snap = run(
        &s,
        "/gen/4M/one.bin?seed=63",
        63,
        4 << 20,
        opts(&limits, 1, true),
    )
    .await;
    assert_eq!(opened(&snap), 1);
}

/// Under a speed limit the speed measured would be the limit's, not the server's: with the
/// switch on, nothing is stepped and nothing is recorded. (The gate is decided before the
/// first connection, so this holds at any machine's speed.)
#[tokio::test]
async fn a_speed_limit_rules_the_learning_out() {
    let s = server("rate=1M").await;
    let limits = Arc::new(HostLimits::default());
    let snap = run(
        &s,
        "/gen/16M/limited.bin?seed=67",
        67,
        16 << 20,
        Options {
            speed_limit: Some(4 << 20),
            ..opts(&limits, 8, true)
        },
    )
    .await;
    assert!(!said(&snap, "learning its best"), "{:?}", snap.events);
    assert_eq!(limits.recorded_optimal(&key(&s)), None);
}

/// Every connection capped on its own (rate=1M) and the user's 4: the stepping starts at 2 and
/// may go to 4, never past it. However the steps are judged on this machine, what it records
/// is never the ceiling: a climb that paid all the way only says "4 or more", and recorded, it
/// would hold back a user who later allows 16. (2 may be recorded, if the step to 4 didn't
/// pay here.)
#[tokio::test]
async fn the_stepping_stays_under_the_setting_and_never_records_the_ceiling() {
    let s = server("rate=1M").await;
    let limits = Arc::new(HostLimits::default());
    let snap = run(
        &s,
        "/gen/32M/step.bin?seed=64",
        64,
        32 << 20,
        opts(&limits, 4, true),
    )
    .await;
    assert!(said(&snap, "learning its best"), "{:?}", snap.events);
    assert!(opened(&snap) <= 4, "opened {}", opened(&snap));
    let recorded = limits.recorded_optimal(&key(&s));
    assert!(matches!(recorded, None | Some(2)), "recorded {recorded:?}");
}

/// One shared line of 1 MiB/s that two connections of 512 KiB/s each already fill
/// (rate=512K&link_rate=1M, slow enough for any machine to keep up with): more connections
/// bring nothing, so the stepping measures a best count below the user's 8 and keeps it in
/// `hosts.json`. Read back as after a restart, confirmed by a second measurement, it bounds the
/// next download. (The file leaves room to judge a second step, should a busy moment make the
/// first one look like it paid.)
#[tokio::test]
async fn a_measured_count_is_kept_on_disk_and_applied() {
    let s = server("rate=512K&link_rate=1M").await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hosts.json");
    let limits = Arc::new(HostLimits::open(file.clone()));
    let snap = run(
        &s,
        "/gen/24M/a.bin?seed=65",
        65,
        24 << 20,
        opts(&limits, 8, true),
    )
    .await;
    assert!(said(&snap, "learning its best"), "{:?}", snap.events);
    let best = limits
        .recorded_optimal(&key(&s))
        .unwrap_or_else(|| panic!("a best count below 8 was measured: {:?}", snap.events));
    assert!(best < 8, "measured {best}");
    // A restart: the file holds it, not yet confirmed.
    let reopened = HostLimits::open(file.clone());
    assert_eq!(reopened.recorded_optimal(&key(&s)), Some(best));
    assert_eq!(reopened.optimal(&key(&s)), None);
    // A second, agreeing measurement confirms it; after another restart it applies.
    reopened.record_optimal(&key(&s), best);
    let limits = Arc::new(HostLimits::open(file));
    assert_eq!(limits.optimal(&key(&s)), Some(best));
    let snap = run(
        &s,
        "/gen/8M/b.bin?seed=66",
        66,
        8 << 20,
        opts(&limits, 8, true),
    )
    .await;
    assert!(said(&snap, "(learned)"), "{:?}", snap.events);
    assert!(!said(&snap, "learning its best"), "{:?}", snap.events);
    assert!(
        opened(&snap) <= best as usize,
        "opened {} of {best}",
        opened(&snap)
    );
}
