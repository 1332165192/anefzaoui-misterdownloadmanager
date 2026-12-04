//! A download's mirrors (#1693): parts of the file come from other addresses of the same file,
//! each used only once it proved to be that file, none of the download's credentials sent to
//! it, and a mirror that fails or differs dropped while the download goes on.

use std::time::Duration;

use mdm_engine::download::{Error, State};
use mdm_engine::{Destination, Download, MirrorProblem, MirrorState, Options, Request, Snapshot};
use mdm_labserver::{Config, Faults, LabServer, content};
use reqwest::header::{self, HeaderMap, HeaderValue};

async fn server(faults: &str) -> LabServer {
    LabServer::start(Config {
        faults: Faults::parse(faults).unwrap(),
        ..Config::default()
    })
    .await
    .unwrap()
}

fn opts(mirrors: &[&LabServer], path: &str) -> Options {
    Options {
        mirrors: mirrors
            .iter()
            .map(|s| s.url(path).parse().unwrap())
            .collect(),
        retry_delay: Duration::from_millis(50),
        ..Options::default()
    }
}

/// The download's own request, with the site's credentials a mirror must never get.
fn own_headers() -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(header::COOKIE, HeaderValue::from_static("session=secret"));
    h.insert(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer abcdefgh"),
    );
    h.insert(
        header::REFERER,
        HeaderValue::from_static("https://site.test/page"),
    );
    h
}

/// Every byte of the file at `path` is the generator's for `seed`.
fn whole(path: &std::path::Path, seed: u64, size: u64) {
    let got = std::fs::read(path).unwrap();
    assert_eq!(got.len() as u64, size);
    let mut want = vec![0; got.len()];
    content::fill(seed, 0, &mut want);
    assert!(got == want, "the file's bytes are the file's");
}

/// Runs `dl` to its end, calling `during` with each snapshot (every 20 ms); the last snapshot.
async fn run(dl: Download, mut during: impl FnMut(&Snapshot)) -> (Snapshot, std::path::PathBuf) {
    let last = loop {
        let s = dl.snapshot();
        during(&s);
        if matches!(s.state, State::Done | State::Failed | State::Cancelled) {
            break s;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let out = dl.wait().await.expect("the download succeeds");
    (last, out.path)
}

fn start(own: &LabServer, path: &str, opts: Options, dir: &tempfile::TempDir) -> Download {
    Download::start(
        Request {
            url: own.url(path).parse().unwrap(),
            headers: own_headers(),
            dest: Destination::Dir(dir.path().to_owned()),
        },
        opts,
    )
}

#[tokio::test]
async fn parts_come_from_the_mirror_too_and_the_file_is_whole() {
    let own = server("rate=4M").await;
    // Another server's copy: its own ETag and date, as a real mirror's.
    let mirror = server("rate=4M&node=2").await;
    let path = "/gen/16M/m.bin?seed=5";
    let dir = tempfile::tempdir().unwrap();
    let dl = start(&own, path, opts(&[&mirror], path), &dir);
    let (last, file) = run(dl, |_| {}).await;
    whole(&file, 5, 16 << 20);
    let m = &last.mirrors[0];
    assert!(matches!(m.state, MirrorState::InUse), "{:?}", m.state);
    assert!(
        m.bytes > 2 << 20 && m.bytes < 14 << 20,
        "both servers sent a good part: {} from the mirror",
        m.bytes
    );
    assert!(mirror.log().iter().any(|e| e.status == 206));
}

/// Nothing of the site's request goes to a mirror on another host: no Cookie, Authorization or
/// Referer (#1693). Two host names on one lab server, reached through it as the download's HTTP
/// proxy (the lab listens on 127.0.0.1 only; its log says which host each request was for).
/// The site's cookie is the download's cookie jar's, kept to its host as a browser keeps it.
#[tokio::test]
async fn a_mirror_on_another_host_gets_none_of_the_sites_credentials() {
    let lab = server("rate=4M").await;
    let dir = tempfile::tempdir().unwrap();
    let path = "/gen/8M/m.bin?seed=11";
    let opts = Options {
        mirrors: vec![format!("http://mirror.test{path}").parse().unwrap()],
        proxy: mdm_engine::Proxy::Manual {
            url: lab.url(""),
            login: None,
            http: true,
            https: true,
        },
        retry_delay: Duration::from_millis(50),
        ..Options::default()
    };
    let dl = Download::start(
        Request {
            url: format!("http://site.test{path}").parse().unwrap(),
            headers: own_headers(),
            dest: Destination::Dir(dir.path().to_owned()),
        },
        opts,
    );
    let (last, file) = run(dl, |_| {}).await;
    whole(&file, 11, 8 << 20);
    assert!(matches!(last.mirrors[0].state, MirrorState::InUse));
    assert!(last.mirrors[0].bytes > 0);
    let log = lab.log();
    let to = |host: &str| -> Vec<_> {
        log.iter()
            .filter(|e| e.host.as_deref().is_some_and(|h| h.starts_with(host)))
            .collect()
    };
    let (site, mirror) = (to("site.test"), to("mirror.test"));
    assert!(mirror.iter().any(|e| e.status == 206), "parts came from it");
    for e in &mirror {
        assert_eq!(e.cookie, None, "no cookie of the site's");
        assert_eq!(e.authorization, None, "no login of the site's");
        assert_eq!(e.referer, None, "no page of the site's");
    }
    assert!(!site.is_empty());
    assert!(
        site.iter()
            .all(|e| e.cookie.as_deref() == Some("session=secret")
                && e.referer.as_deref() == Some("https://site.test/page")),
        "the site's own requests keep theirs"
    );
}

#[tokio::test]
async fn a_mirror_with_other_bytes_of_the_same_size_is_never_used() {
    let own = server("rate=8M").await;
    let mirror = server("rate=8M&node=2").await;
    let dir = tempfile::tempdir().unwrap();
    let path = "/gen/8M/m.bin?seed=5";
    // The same size and name, another file.
    let other = "/gen/8M/m.bin?seed=6";
    let dl = start(&own, path, opts(&[&mirror], other), &dir);
    let (last, file) = run(dl, |_| {}).await;
    whole(&file, 5, 8 << 20);
    let m = &last.mirrors[0];
    assert!(
        matches!(m.state, MirrorState::Dropped(MirrorProblem::NotTheFile)),
        "{:?}",
        m.state
    );
    assert_eq!(m.bytes, 0, "nothing of it went into the file");
    assert!(mirror.log().len() <= 3, "only the comparison's parts");
}

/// A mirror whose copy is taken down midway: from then on it answers 410 to every request, while
/// the answers it had already begun finish as they were (the lab's `refuse` turns away new
/// requests only). Each connection asks once for its whole share (#2400), so the mirror is asked
/// again only when a connection of its own comes back for more: here it is the faster source,
/// as a mirror is meant to be, and its connections finish their shares first and come back to
/// split the site's, which still have most of theirs ahead. (At the site's speed nobody came
/// back: its four answers were all it was ever asked, and it never refused anything.)
#[tokio::test]
async fn a_mirror_that_fails_midway_is_dropped_and_the_others_finish() {
    let own = server("rate=2M").await;
    let mirror = server("rate=8M&node=2").await;
    let dir = tempfile::tempdir().unwrap();
    let path = "/gen/16M/m.bin?seed=9";
    let dl = start(&own, path, opts(&[&mirror], path), &dir);
    let mut failed = false;
    let (last, file) = run(dl, |s| {
        // Once it sent a good part, the mirror turns everything away.
        if !failed && s.mirrors.first().is_some_and(|m| m.bytes >= 1 << 20) {
            mirror.set_faults(Faults::parse("rate=8M&node=2&refuse=410").unwrap());
            failed = true;
        }
    })
    .await;
    assert!(failed, "the mirror was in use before it failed");
    whole(&file, 9, 16 << 20);
    let m = &last.mirrors[0];
    // What happened, for when it doesn't go as it should.
    let dump = |l: Vec<mdm_labserver::LogEntry>| -> String {
        l.iter()
            .map(|e| {
                format!(
                    "\n  #{} {}..{} ms {} {:?} sent {} {}",
                    e.req, e.t_start_ms, e.t_end_ms, e.status, e.range, e.bytes_sent, e.outcome
                )
            })
            .collect()
    };
    let events: String = last
        .events
        .iter()
        .map(|e| format!("\n  {}", e.text))
        .collect();
    let told = format!(
        "{:?}\nmirror log:{}\nown log:{}\nevents:{}",
        m.state,
        dump(mirror.log()),
        dump(own.log()),
        events
    );
    assert!(
        mirror.log().iter().any(|e| e.status == 410),
        "it was asked again after it began to refuse: {told}"
    );
    assert!(
        matches!(
            &m.state,
            MirrorState::Dropped(MirrorProblem::Failed(Error::Status(s))) if s.as_u16() == 410
        ),
        "dropped for its refusal: {told}"
    );
    assert!(m.bytes >= 1 << 20 && m.bytes < 16 << 20, "{}", m.bytes);
    assert!(
        last.events
            .iter()
            .any(|e| e.text.contains("no more parts from it")),
        "the log says so: {told}"
    );
    // A refusal drops it at once: it is never tried again, as a hiccup is (`mirrors::TRIES`).
    assert!(
        !last
            .events
            .iter()
            .any(|e| e.text.contains("trying it again")),
        "dropped at its first refusal: {told}"
    );
}

#[tokio::test]
async fn a_mirror_that_keeps_dropping_is_given_up_and_the_download_finishes() {
    let own = server("rate=4M").await;
    // Every answer of the mirror ends after 64 KiB.
    let mirror = server("rate=4M&node=2&drop_after=64K").await;
    let dir = tempfile::tempdir().unwrap();
    let path = "/gen/8M/m.bin?seed=3";
    let dl = start(&own, path, opts(&[&mirror], path), &dir);
    let (last, file) = run(dl, |_| {}).await;
    whole(&file, 3, 8 << 20);
    assert!(
        matches!(last.mirrors[0].state, MirrorState::Dropped(_)),
        "{:?}",
        last.mirrors[0].state
    );
}

#[tokio::test]
async fn a_mirror_without_ranges_is_not_used() {
    let own = server("rate=8M").await;
    let mirror = server("no_range=1").await;
    let dir = tempfile::tempdir().unwrap();
    let path = "/gen/4M/m.bin?seed=2";
    let dl = start(&own, path, opts(&[&mirror], path), &dir);
    let (last, file) = run(dl, |_| {}).await;
    whole(&file, 2, 4 << 20);
    assert!(
        matches!(
            last.mirrors[0].state,
            MirrorState::Dropped(MirrorProblem::NoRanges)
        ),
        "{:?}",
        last.mirrors[0].state
    );
    assert_eq!(last.mirrors[0].bytes, 0);
}

#[tokio::test]
async fn without_mirrors_nothing_changes() {
    let own = server("rate=8M").await;
    let dir = tempfile::tempdir().unwrap();
    let path = "/gen/4M/m.bin?seed=4";
    let dl = start(&own, path, opts(&[], path), &dir);
    let (last, file) = run(dl, |_| {}).await;
    whole(&file, 4, 4 << 20);
    assert!(last.mirrors.is_empty());
    assert!(last.connections.iter().all(|c| c.mirror.is_none()));
    assert!(
        !last.events.iter().any(|e| e.text.contains("irror")),
        "no word of mirrors"
    );
}
