//! Microsoft's update that Windows 7's yt-dlp needs ([`crate::win7`]): KB3063858, which brings
//! `AddDllDirectory` and `RemoveDllDirectory` to Windows 7 SP1's kernel32. The Python inside the
//! yt-dlp built for Windows 7 imports both; on a Windows 7 SP1 without them its starter prints the
//! update's number and Microsoft's link, and exits with code 3 before Python starts. (KB2533623
//! brought them first and was replaced by KB3063858; the SHA-2 update KB4474419 brings them too,
//! so the app looks for the functions, never for an update's number.)
//!
//! MDM downloads Microsoft's own package of it (`.msu`) from Microsoft's Download Center
//! (download.microsoft.com: Windows 7's KB3063858 is no longer in the Microsoft Update Catalog)
//! through its own engine, and keeps it only when its SHA-256 is the one pinned here (each checked
//! by hand: Authenticode-signed by Microsoft Corporation). Running it is the app's
//! (`wusa.exe`, with Windows' administrator prompt), never this crate's.

use std::path::{Path, PathBuf};

use crate::Error;

/// One package of Microsoft's update, for one kind of Windows 7.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Package {
    /// The update's number, as Microsoft names it.
    pub kb: &'static str,
    /// Its file's name, as Microsoft publishes it.
    pub name: &'static str,
    /// Where Microsoft publishes it.
    pub url: &'static str,
    /// Its SHA-256, in hex.
    pub sha256: &'static str,
    /// Its size, in bytes.
    pub size: u64,
}

/// The update for 64-bit Windows 7 (and Windows Server 2008 R2).
pub const KB3063858_X64: Package = Package {
    kb: "KB3063858",
    name: "Windows6.1-KB3063858-x64.msu",
    url: "https://download.microsoft.com/download/0/8/e/08e0386b-f6af-4651-8d1b-c0a95d2731f0/Windows6.1-KB3063858-x64.msu",
    sha256: "6fec4e38cdcbdaa334937a2ef38bad6800e9c80cb513183451b4049e84479a85",
    size: 1_785_445,
};

/// The update for 32-bit Windows 7.
pub const KB3063858_X86: Package = Package {
    kb: "KB3063858",
    name: "Windows6.1-KB3063858-x86.msu",
    url: "https://download.microsoft.com/download/c/9/6/c96cd606-3e05-4e1c-b201-51211ae80b1e/Windows6.1-KB3063858-x86.msu",
    sha256: "a95dda6b57b8012b0ada9543ba667f48a99de8fe93030a8fe8c9d5c2e5c038c1",
    size: 925_956,
};

/// The package for a Windows 7 that is 64-bit (`os_64_bit`, whatever MDM's own build: a 32-bit
/// MDM on 64-bit Windows needs the 64-bit update) or 32-bit.
pub fn package(os_64_bit: bool) -> &'static Package {
    if os_64_bit {
        &KB3063858_X64
    } else {
        &KB3063858_X86
    }
}

/// The folder MDM keeps the downloaded package in, in the tools folder `dir`.
fn folder(dir: &Path) -> PathBuf {
    dir.join("windows-update")
}

/// Downloads `package` into the tools folder `dir` through MDM's engine (its connection settings,
/// `net`), and returns its path: kept only when its SHA-256 is the pinned one
/// ([`Error::BadChecksum`] otherwise, the file gone). One downloaded before and still intact is
/// used again.
pub async fn fetch(
    dir: &Path,
    package: &Package,
    net: &mdm_engine::Options,
    progress: Option<&crate::update::Progress>,
) -> Result<PathBuf, Error> {
    let expected: [u8; 32] = hex::decode(package.sha256)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| Error::BadRelease(format!("{}: its pinned SHA-256", package.name)))?;
    let folder = folder(dir);
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(package.name);
    if path.is_file() && crate::sha256_of(&path)? == expected {
        return Ok(path);
    }
    let _ = std::fs::remove_file(&path);
    let part = folder.join(format!("{}.download", package.name));
    crate::fetch_verified(package.url, &part, expected, net, progress).await?;
    std::fs::rename(&part, &path)?;
    tracing::info!(
        "{} ({}) downloaded from Microsoft and checked against its pinned SHA-256",
        package.kb,
        package.name
    );
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_windows_gets_its_own_package_from_microsoft() {
        assert_eq!(package(true).name, "Windows6.1-KB3063858-x64.msu");
        assert_eq!(package(false).name, "Windows6.1-KB3063858-x86.msu");
        for p in [KB3063858_X64, KB3063858_X86] {
            assert_eq!(p.kb, "KB3063858");
            assert!(
                p.url
                    .starts_with("https://download.microsoft.com/download/")
            );
            assert!(p.url.ends_with(&format!("/{}", p.name)), "{}", p.url);
            let sum = hex::decode(p.sha256).unwrap();
            assert_eq!(sum.len(), 32);
            assert!(p.size > 500_000);
        }
    }

    /// Against a lab server: the pinned file is kept (and used again without a download); one
    /// whose SHA-256 isn't the pinned one is refused and nothing is left of it.
    #[tokio::test]
    async fn keeps_only_the_pinned_file() {
        let files = tempfile::tempdir().unwrap();
        let body = b"Microsoft's update, as a test";
        std::fs::write(files.path().join("good.msu"), body).unwrap();
        std::fs::write(files.path().join("bad.msu"), b"something else").unwrap();
        let lab = mdm_labserver::LabServer::start(mdm_labserver::Config {
            files: Some(files.path().to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
        let sum = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(body));
        let sum: &'static str = Box::leak(sum.into_boxed_str());
        let good_url: &'static str = Box::leak(lab.url("/files/good.msu").into_boxed_str());
        let good = Package {
            kb: "KB0000001",
            name: "good.msu",
            url: good_url,
            sha256: sum,
            size: body.len() as u64,
        };
        let dir = tempfile::tempdir().unwrap();
        let net = crate::net(mdm_engine::Proxy::None);
        let got = fetch(dir.path(), &good, &net, None).await.unwrap();
        assert_eq!(std::fs::read(&got).unwrap(), body);
        // Kept: the second time downloads nothing (the server gone, it still answers).
        drop(lab);
        assert_eq!(fetch(dir.path(), &good, &net, None).await.unwrap(), got);
        let lab = mdm_labserver::LabServer::start(mdm_labserver::Config {
            files: Some(files.path().to_owned()),
            ..Default::default()
        })
        .await
        .unwrap();
        let bad = Package {
            name: "bad.msu",
            url: Box::leak(lab.url("/files/bad.msu").into_boxed_str()),
            ..good
        };
        assert!(matches!(
            fetch(dir.path(), &bad, &net, None).await,
            Err(Error::BadChecksum)
        ));
        let left: Vec<_> = std::fs::read_dir(folder(dir.path()))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, vec![std::ffi::OsString::from("good.msu")]);
    }
}
