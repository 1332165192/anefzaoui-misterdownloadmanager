#!/usr/bin/env python3
"""windows-link for Windows 7's build comes from the owner's fork, anefzaoui/windows-link (branch
mdm-win7), pinned by commit in Cargo.toml's [patch.crates-io], which can't be limited to one
target: it is compiled into every build. Cargo.lock carries no checksum for a git source, so CI
checks the pinned commit instead:

- Cargo.toml's patch and Cargo.lock's windows-link entry name the fork and the commit below;
- the published crate (its .crate file from static.crates.io) has the SHA-256 Cargo.lock had for
  it before the patch;
- the commit's tree (GitHub's archive of it) holds the crate in crates/libs/link, every file the
  published crate's byte for byte but src/lib.rs, and nothing else beside it but the README;
- src/lib.rs differs from the published one only by its header comment (the `//` lines before
  `#![doc`) and the `"combase.dll"` arm at the top of each `link!` macro, exactly as written below.

Moving to another commit (a new windows-link version) changes REV here and in Cargo.toml together.

A [patch] replaces only the versions semver-compatible with its own (0.2.x here). Another line in
the tree (windows-sys 0.101 brings windows-link 0.101) comes from crates.io as published, with
Cargo.lock's checksum, and is allowed beside the fork: its `link!` names combase.dll as Windows 8
has it, and tools/win7/imports.py fails Windows 7's build on any combase.dll import it brings in
(the DLL isn't in win7-imports.tsv). When that happens, the fork takes that line too.

    python tools/win7/check_windows_link.py
"""

import hashlib
import io
import os
import sys
import tarfile
import tomllib
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
FORK = "https://github.com/anefzaoui/windows-link.git"
REV = "e2d5bea2b4d391d0a430a4fd69c07441c6535126"
VERSION = "0.2.1"
# Cargo.lock's checksum for the published crate (main before the patch).
CRATE_SHA256 = "f0805222e57f7521d6a62e36fa9163bc891acd422f971defe97d64e70d0a4fe5"
# Where the fork keeps the crate (windows-rs's own path for it), and the one file beside it.
CRATE_DIR = "crates/libs/link"
BESIDE = {"README.md"}
# What crates.io adds to a published crate, which the fork leaves out.
PACKAGING = {".cargo_vcs_info.json", "Cargo.lock", "Cargo.toml.orig"}

ARM = '''    // Windows 7's build: combase.dll's functions from ole32.dll (see the top of the file).
    ("combase.dll" $abi:literal $($link_name:literal)? fn $($function:tt)*) => (
        #[cfg_attr(target_vendor = "win7", link(name = "ole32.dll", kind = "raw-dylib", modifiers = "+verbatim"{attrs}))]
        #[cfg_attr(not(target_vendor = "win7"), link(name = "combase.dll", kind = "raw-dylib", modifiers = "+verbatim"{attrs}))]
        extern {abi} {{
            $(#[link_name=$link_name])?
            pub fn $($function)*;
        }}
    );
'''
# The arm as each `link!` macro has it: (x86's import_name_type, the extern ABI the version writes).
ARMS = {
    ARM.format(attrs=attrs, abi=abi)
    for attrs in ('', ', import_name_type = "undecorated"')
    for abi in ("$abi", '"C"')
}


def fetch(url):
    req = urllib.request.Request(url, headers={"User-Agent": "mdm-ci-check"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read()


def files_of(data, prefix):
    """A .tar.gz's regular files under `prefix`, by their path below it; other entries refused."""
    files, problems = {}, []
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        for m in tar.getmembers():
            if m.isdir() and m.name + "/" == prefix:
                continue
            if not m.name.startswith(prefix):
                problems.append(f"{m.name}: outside {prefix}")
            elif m.isfile():
                files[m.name[len(prefix):]] = tar.extractfile(m).read()
            elif not m.isdir():
                problems.append(f"{m.name}: neither a file nor a folder")
        comment = tar.pax_headers.get("comment")
    return files, problems, comment


def without_changes(text):
    """lib.rs without MDM's header comment and arms; the arms taken out, in order."""
    lines = text.splitlines(keepends=True)
    i = 0
    while i < len(lines) and lines[i].startswith("//"):
        i += 1
    if i and i < len(lines) and lines[i].strip() == "":
        i += 1
    body = "".join(lines[i:])
    taken = []
    marker = "    // Windows 7's build: combase.dll's functions from ole32.dll"
    while marker in body:
        start = body.index(marker)
        end = body.index("    );\n", start) + len("    );\n")
        taken.append(body[start:end])
        body = body[:start] + body[end:]
    return body, taken


def check_pins(cargo_toml, cargo_lock):
    """Cargo.toml's patch and Cargo.lock's entry against FORK, REV and VERSION."""
    problems = []
    patch = tomllib.loads(cargo_toml).get("patch", {}).get("crates-io", {}).get("windows-link")
    if patch != {"git": FORK, "rev": REV}:
        problems.append(f"Cargo.toml: [patch.crates-io] windows-link is {patch!r}, "
                        f"want {{ git = \"{FORK}\", rev = \"{REV}\" }}")
    entries = [p for p in tomllib.loads(cargo_lock).get("package", [])
               if p.get("name") == "windows-link"]
    want = {"name": "windows-link", "version": VERSION, "source": f"git+{FORK}?rev={REV}#{REV}"}
    others = [e for e in entries if e != want]
    if len(entries) - len(others) != 1:
        problems.append(f"Cargo.lock: windows-link is {entries!r}, want {want!r} once")
    for e in others:
        # Only a line the patch can't reach (another 0.x minor), from crates.io with a checksum.
        if (e.get("version", "").split(".")[:2] == VERSION.split(".")[:2]
                or e.get("source") != "registry+https://github.com/rust-lang/crates.io-index"
                or not e.get("checksum") or set(e) != {"name", "version", "source", "checksum"}):
            problems.append(f"Cargo.lock: windows-link {e!r} beside the fork: only another "
                            "version line from crates.io, with its checksum, may be")
    return problems


def check_tree(tree, published):
    """The fork's files (path -> bytes, from the repository's root) against the published crate's."""
    problems = []
    want = {k: v for k, v in published.items() if k not in PACKAGING}
    crate = {}
    for path, data in tree.items():
        if path.startswith(CRATE_DIR + "/"):
            crate[path[len(CRATE_DIR) + 1:]] = data
        elif path not in BESIDE:
            problems.append(f"{path}: the fork's commit holds a file beside the crate")
    for rel in sorted(set(want) - set(crate)):
        problems.append(f"{CRATE_DIR}/{rel}: in the published crate, not in the fork's")
    for rel, ours in sorted(crate.items()):
        if rel not in want:
            problems.append(f"{CRATE_DIR}/{rel}: isn't in the published crate")
        elif rel == "src/lib.rs":
            theirs = want[rel].decode("utf-8")
            body, arms = without_changes(ours.decode("utf-8"))
            if body != theirs:
                problems.append("src/lib.rs differs from the crate's beyond the header comment "
                                "and the combase.dll arms")
            if len(arms) != theirs.count("macro_rules! link") - 1:
                problems.append(f"src/lib.rs has {len(arms)} combase.dll arm(s), want one per "
                                "Windows link! macro")
            for arm in arms:
                if arm not in ARMS:
                    problems.append("a combase.dll arm isn't the one tools/win7 checks for")
        elif ours != want[rel]:
            problems.append(f"{CRATE_DIR}/{rel} differs from the published crate's")
    return problems


def main():
    def read(name):
        with open(os.path.join(ROOT, name), encoding="utf-8") as f:
            return f.read()

    problems = check_pins(read("Cargo.toml"), read("Cargo.lock"))

    data = fetch(f"https://static.crates.io/crates/windows-link/windows-link-{VERSION}.crate")
    got = hashlib.sha256(data).hexdigest()
    if got != CRATE_SHA256:
        problems.append(f"windows-link-{VERSION}.crate's SHA-256 is {got}, Cargo.lock had "
                        f"{CRATE_SHA256}")
    else:
        published, refused, _ = files_of(data, f"windows-link-{VERSION}/")
        problems += refused
        repo = FORK.removesuffix(".git").removeprefix("https://github.com/")
        archive = fetch(f"https://codeload.github.com/{repo}/tar.gz/{REV}")
        tree, refused, comment = files_of(archive, f"windows-link-{REV}/")
        problems += refused
        # GitHub writes the archived commit in the archive's header.
        if comment != REV:
            problems.append(f"the fork's archive is of commit {comment!r}, not {REV}")
        problems += check_tree(tree, published)

    for p in problems:
        print(p)
    if problems:
        return 1
    print(f"windows-link {VERSION} from {FORK} at {REV}: the published crate, with only the "
          "Windows 7 change")
    return 0


if __name__ == "__main__":
    sys.exit(main())
