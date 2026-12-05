#!/usr/bin/env python3
"""Rebuild data/user-agents.json, the computer browsers' User-Agents a video look-up may ask
with (#2559), from the browsers' own release feeds:

- Chrome: Google's VersionHistory API, the stable channel's releases serving now, for Windows
  and macOS (https://developer.chrome.com/docs/web-platform/versionhistory/reference);
- Firefox: Mozilla's product details, its latest release and the day its major version came
  out (https://product-details.mozilla.org/1.0/).

Each browser's User-Agent is written the way it sends it today: Chrome's reduced one
(`Chrome/<major>.0.0.0`), Firefox's (`rv:<major>.0 … Firefox/<major>.0`). The file is data only,
read by MDM (crates/tools/src/agents.rs, which checks every entry again), newest first.

    python tools/useragents/update.py           # rewrite the file if a browser changed
    python tools/useragents/update.py --check   # exit 1 if it would change, write nothing

The file is left alone when no User-Agent changed, so `updated` says when one last did (the
daily workflow .github/workflows/user-agents.yml opens a pull request only then).
"""

import argparse
import datetime
import json
import pathlib
import sys
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[2]
FILE = ROOT / "data" / "user-agents.json"
SCHEMA = 1

CHROME = (
    "https://versionhistory.googleapis.com/v1/chrome/platforms/{platform}/channels/stable/"
    "versions/all/releases?filter=endtime=none"
)
FIREFOX_VERSIONS = "https://product-details.mozilla.org/1.0/firefox_versions.json"
FIREFOX_MAJORS = "https://product-details.mozilla.org/1.0/firefox_history_major_releases.json"

CHROME_UA = {
    "Windows": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) "
    "Chrome/{major}.0.0.0 Safari/537.36",
    "macOS": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36",
}
FIREFOX_UA = {
    "Windows": "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:{major}.0) Gecko/20100101 "
    "Firefox/{major}.0",
    "macOS": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:{major}.0) Gecko/20100101 "
    "Firefox/{major}.0",
}


def get_json(url):
    request = urllib.request.Request(url, headers={"User-Agent": "MisterDownloadManager-tools"})
    with urllib.request.urlopen(request, timeout=30) as answer:
        return json.load(answer)


def major_of(version):
    major = version.split(".")[0]
    if not major.isdigit():
        raise ValueError(f"not a version: {version!r}")
    return int(major)


def chrome(os_name, platform):
    """Chrome's newest stable major serving on `platform`, and the day its first build there
    started serving."""
    releases = get_json(CHROME.format(platform=platform)).get("releases", [])
    serving = [
        (major_of(r["version"]), r["serving"]["startTime"][:10])
        for r in releases
        if r.get("version") and r.get("serving", {}).get("startTime")
    ]
    if not serving:
        raise ValueError(f"no stable Chrome release serving on {platform}")
    major = max(m for m, _ in serving)
    since = min(day for m, day in serving if m == major)
    return {
        "ua": CHROME_UA[os_name].format(major=major),
        "browser": f"Chrome {major}",
        "os": os_name,
        "since": since,
    }


def firefox():
    latest = get_json(FIREFOX_VERSIONS)["LATEST_FIREFOX_VERSION"]
    major = major_of(latest)
    since = get_json(FIREFOX_MAJORS).get(f"{major}.0")
    if not since:
        raise ValueError(f"no release day for Firefox {major}")
    return [
        {
            "ua": FIREFOX_UA[os_name].format(major=major),
            "browser": f"Firefox {major}",
            "os": os_name,
            "since": since,
        }
        for os_name in ("Windows", "macOS")
    ]


def agents():
    found = [chrome("Windows", "win"), chrome("macOS", "mac")] + firefox()
    # Newest first; on the same day Chrome (the most used), then Windows, as listed above.
    order = {id(a): i for i, a in enumerate(found)}
    return sorted(found, key=lambda a: (-datetime.date.fromisoformat(a["since"]).toordinal(), order[id(a)]))


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--check", action="store_true", help="exit 1 if the file would change")
    args = parser.parse_args()
    new = agents()
    old = json.loads(FILE.read_text(encoding="utf-8")) if FILE.exists() else {}
    if old.get("version") == SCHEMA and old.get("agents") == new:
        print("user-agents.json: no change")
        return 0
    if args.check:
        print("user-agents.json would change")
        return 1
    data = {
        "version": SCHEMA,
        "updated": datetime.date.today().isoformat(),
        "agents": new,
    }
    FILE.parent.mkdir(parents=True, exist_ok=True)
    FILE.write_text(json.dumps(data, indent=2, ensure_ascii=True) + "\n", encoding="utf-8", newline="\n")
    for a in new:
        print(f"{a['since']}  {a['browser']:<12} {a['os']:<8} {a['ua']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
