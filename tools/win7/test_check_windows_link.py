#!/usr/bin/env python3
"""tools/win7/check_windows_link.py's pin check against small Cargo.toml/Cargo.lock texts (no
network).

    python -I tools/win7/test_check_windows_link.py
"""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import check_windows_link as c  # noqa: E402

TOML = f'''[patch.crates-io]
windows-link = {{ git = "{c.FORK}", rev = "{c.REV}" }}
'''
FORKED = f'''[[package]]
name = "windows-link"
version = "{c.VERSION}"
source = "git+{c.FORK}?rev={c.REV}#{c.REV}"
'''
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def published(version, source=REGISTRY, checksum="ab" * 32):
    text = f'[[package]]\nname = "windows-link"\nversion = "{version}"\nsource = "{source}"\n'
    return text + (f'checksum = "{checksum}"\n' if checksum else "")


class Pins(unittest.TestCase):
    def test_the_fork_alone(self):
        self.assertEqual(c.check_pins(TOML, FORKED), [])

    def test_another_line_from_crates_io_beside_it(self):
        # windows-sys 0.101 brings windows-link 0.101, which the 0.2 patch can't reach.
        self.assertEqual(c.check_pins(TOML, FORKED + published("0.101.0")), [])

    def test_the_patched_line_from_crates_io(self):
        # A 0.2.x from crates.io means the patch didn't apply to it.
        self.assertTrue(c.check_pins(TOML, FORKED + published("0.2.9")))

    def test_without_the_fork(self):
        self.assertTrue(c.check_pins(TOML, published("0.101.0")))
        self.assertTrue(c.check_pins(TOML, published(c.VERSION)))

    def test_another_source(self):
        self.assertTrue(c.check_pins(TOML, FORKED + published(
            "0.101.0", source="git+https://example.invalid/windows-link.git#abc")))

    def test_without_a_checksum(self):
        self.assertTrue(c.check_pins(TOML, FORKED + published("0.101.0", checksum=None)))

    def test_another_patch(self):
        toml = TOML.replace(c.REV, "0" * 40)
        self.assertTrue(c.check_pins(toml, FORKED))


if __name__ == "__main__":
    unittest.main()
