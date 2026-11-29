//! Which edition of MDM this build is: the one place that says what differs between them.
//!
//! The Android app comes in two (android/app/build.gradle.kts, its `editions`): `full`, on
//! GitHub and F-Droid, with everything the desktop has; and `play`, for Google Play, built with
//! the `play` feature. Play's rules shape that one: no downloads from YouTube (its terms of
//! service, which Play enforces), and no updating itself or its helper programs from outside
//! Play: its yt-dlp, Python, ffmpeg and QuickJS are the APK's, frozen at build time and updated
//! only with the app (`mdm_tools::freeze_helpers`). Every other build is the full one.
//!
//! Code that differs by edition asks here, never `cfg!(feature = "play")` itself, so the next
//! difference (part 3's self-updater, `full` only) is one more line here.

/// The Google Play edition ([`self`]).
pub const PLAY: bool = cfg!(feature = "play");

/// Whether MDM may update itself, or its helper programs, from outside the store it came from.
pub const SELF_UPDATE: bool = !PLAY;

/// Whether MDM looks for its new versions by itself (Help → Check for updates' automatic check,
/// which offers the desktop's installers). Not on Android yet: the full edition's own updater
/// comes with its release build, the Play edition never has one ([`SELF_UPDATE`]).
pub const UPDATE_CHECK: bool = SELF_UPDATE && !cfg!(target_os = "android");

/// The sites the Play edition doesn't download from, each with its subdomains.
const PLAY_REFUSED: [&str; 6] = [
    "youtube.com",
    "youtu.be",
    "music.youtube.com",
    "m.youtube.com",
    "youtube-nocookie.com",
    "googlevideo.com",
];

/// Whether `host` is one of `sites` or under one (`www.youtube.com`), whatever its case or a
/// trailing dot.
fn host_in(host: &str, sites: &[&str]) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    sites.iter().any(|site| {
        host == *site
            || host
                .strip_suffix(site)
                .is_some_and(|rest| rest.ends_with('.'))
    })
}

/// The site of `address` when this edition doesn't download from it: None for every address in
/// the full edition.
fn refused_site(address: &str, play: bool) -> Option<String> {
    if !play {
        return None;
    }
    let url = url::Url::parse(address.trim()).ok()?;
    let host = url.host_str()?;
    host_in(host, &PLAY_REFUSED).then(|| host.trim_start_matches("www.").to_owned())
}

/// Why this edition doesn't download `address`, in the interface's language, or None when it
/// does. Asked wherever an address comes in (shared, opened with MDM, copied, typed, a video
/// page looked up) and again when a download starts.
pub fn refused(address: &str) -> Option<String> {
    let site = refused_site(address, PLAY)?;
    Some(crate::i18n::fmt(
        // i18n: why the Google Play version of MDM doesn't download an address; {site} = the site ("youtube.com")
        crate::i18n::t(
            "This version of Mister Download Manager, from Google Play, doesn't download from {site}.",
        ),
        &[("site", &crate::i18n::ltr(&site))],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_play_edition_refuses_youtube_and_its_hosts_only() {
        for a in [
            "https://www.youtube.com/watch?v=x",
            "https://youtube.com/shorts/x",
            "https://m.youtube.com/watch?v=x",
            "https://music.youtube.com/watch?v=x",
            "https://youtu.be/x",
            "https://www.youtube-nocookie.com/embed/x",
            "https://rr3---sn-abc.googlevideo.com/videoplayback?x",
            "HTTPS://WWW.YOUTUBE.COM./watch",
        ] {
            assert!(refused_site(a, true).is_some(), "{a}");
            assert!(refused_site(a, false).is_none(), "{a}");
        }
        for a in [
            "https://example.com/a.zip",
            "https://notyoutube.com/a.zip",
            "https://youtube.com.example.net/a.zip",
            "https://example.com/?u=https://youtube.com/watch",
            "magnet:?xt=urn:btih:abc",
            "not an address",
        ] {
            assert!(refused_site(a, true).is_none(), "{a}");
        }
        assert_eq!(
            refused_site("https://www.youtube.com/watch", true).as_deref(),
            Some("youtube.com")
        );
    }
}
