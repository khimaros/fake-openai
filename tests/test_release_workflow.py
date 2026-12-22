#!/usr/bin/env python3
"""static checks on .github/workflows/release.yml to catch release bugs precommit."""

import os
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github/workflows/release.yml"
RELEASE_NOTES = ROOT / ".github/release-notes.md"
MAKEFILE = ROOT / "Makefile"
MISE_TOML = ROOT / "mise.toml"
README = ROOT / "README.md"
HERO_PNG = ROOT / "docs/media/hero.png"
HERO_TAPE = ROOT / "docs/media/hero.tape"
BUMP_SCRIPT = ROOT / "scripts/bump.py"
SHA_USES = re.compile(r"^\s*-?\s*uses:\s*([^\s#]+)")
FULL_SHA = re.compile(r"^[^@]+@[0-9a-f]{40}$")
BAD_TAG_GLOB = re.compile(r"v\[0-9\]\+")
LOCAL_PATH = re.compile(r"(/home/|/Users/)")


class ReleaseWorkflowTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = WORKFLOW.read_text(encoding="utf-8")

    def test_exists_and_ascii(self):
        self.assertTrue(WORKFLOW.is_file())
        self.assertTrue(self.text.isascii(), "workflow must be ASCII only")

    def test_no_local_paths(self):
        self.assertIsNone(
            LOCAL_PATH.search(self.text),
            "workflow must not contain local home directory paths",
        )

    def test_tag_glob_has_no_regex_plus(self):
        top = self.text.split("\njobs:", 1)[0]
        self.assertIsNone(
            BAD_TAG_GLOB.search(top),
            "github actions tag filters use glob syntax, not regex '+'",
        )
        self.assertIn("v[0-9]*.[0-9]*.[0-9]*", top)

    def test_actions_pinned_to_full_sha(self):
        uses = [
            m.group(1)
            for line in self.text.splitlines()
            if (m := SHA_USES.match(line))
        ]
        self.assertTrue(uses, "expected at least one uses: step")
        for ref in uses:
            self.assertRegex(ref, FULL_SHA, f"action not pinned to 40-char sha: {ref}")

    def test_concurrency_and_least_privilege(self):
        self.assertIn("cancel-in-progress: false", self.text)
        # top-level permissions must be read-only (write belongs only on publish)
        top = self.text.split("\njobs:", 1)[0]
        self.assertIn("contents: read", top)
        self.assertNotIn("contents: write", top)

    def test_no_workflow_level_secrets(self):
        top = self.text.split("\njobs:", 1)[0]
        self.assertNotIn("secrets.", top, "scope secrets to individual steps, not workflow env")

    def test_uses_gh_release_and_checksums(self):
        self.assertNotIn("softprops/action-gh-release", self.text)
        self.assertIn("gh release create", self.text)
        self.assertIn("SHA256SUMS", self.text)

    def test_cargo_build_locked_and_remapped(self):
        if "cargo build" in self.text:
            self.assertIn("--locked", self.text)
            self.assertIn("--remap-path-prefix", self.text)

    def test_posix_target_matrix(self):
        for target in (
            "x86_64-unknown-linux-musl",
            "aarch64-unknown-linux-musl",
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
        ):
            self.assertIn(target, self.text)
        self.assertNotIn("windows-msvc", self.text)
        self.assertNotIn("windows-latest", self.text)
        self.assertNotIn("package zip", self.text)

    def test_manifest_version_matches_tag(self):
        self.assertIn("GITHUB_REF_NAME#v", self.text, "check job must verify manifest version == tag")
        self.assertIn("Cargo.toml", self.text, "check job must read Cargo.toml version")

    def test_no_build_rs_version_override(self):
        self.assertFalse((ROOT / "build.rs").exists(), "use CARGO_PKG_VERSION directly without build.rs")

    def test_release_notes_template_and_publish_wiring(self):
        self.assertTrue(RELEASE_NOTES.is_file(), ".github/release-notes.md must exist")
        notes = RELEASE_NOTES.read_text(encoding="utf-8")
        self.assertTrue(notes.isascii(), "release notes must be ASCII only")
        self.assertIsNone(LOCAL_PATH.search(notes), "release notes must not contain local paths")
        self.assertIn("## install", notes)
        self.assertIn("reap install github.com/khimaros/fake-openai", notes)
        self.assertIn("SHA256SUMS", notes)
        self.assertIn("## quick start", notes)
        publish = self.text.split("\n  publish:", 1)[1]
        self.assertIn("actions/checkout@", publish, "publish job must checkout .github/release-notes.md")
        self.assertIn(".github/release-notes.md", publish)
        self.assertIn("--generate-notes", publish)

    def test_reap_linux_archive_layout(self):
        self.assertIn('name="fake-openai-${GITHUB_REF_NAME}-${{ matrix.target }}"', self.text)
        self.assertIn('tar -C dist -czf "dist/${name}.tar.gz" "${name}"', self.text)
        self.assertIn("LC_ALL=C sha256sum fake-openai-* > SHA256SUMS", self.text)

    def test_makefile_canonical_targets_and_mise_pins(self):
        mk = MAKEFILE.read_text(encoding="utf-8")
        for target in (
            "build",
            "lint",
            "test",
            "test-e2e",
            "precommit",
            "bump",
            "media",
            "release",
            "clean",
            "clean-intermediates",
        ):
            self.assertRegex(mk, rf"(?m)^{re.escape(target)}:", f"Makefile missing target: {target}")
        self.assertRegex(mk, r"(?m)^test-e2e:.*\bbuild\b", "test-e2e must depend on build")
        self.assertRegex(mk, r"(?m)^media:.*\bbuild\b", "media must depend on build")
        self.assertRegex(mk, r"(?m)^release:.*\bbuild\b", "release must depend on build")
        mise = MISE_TOML.read_text(encoding="utf-8")
        self.assertRegex(mise, r'(?m)^rust\s*=\s*"[0-9]+\.[0-9]+\.[0-9]+"')
        self.assertRegex(mise, r'(?m)^python\s*=\s*"[0-9]+\.[0-9]+\.[0-9]+"')
        self.assertRegex(mise, r'(?m)^vhs\s*=\s*"[0-9]+\.[0-9]+\.[0-9]+"')
        self.assertRegex(mise, r'(?m)^ttyd\s*=\s*"[0-9]+\.[0-9]+\.[0-9]+"')

    def test_hero_media_asset_and_readme_embed(self):
        self.assertTrue(HERO_TAPE.is_file(), "docs/media/hero.tape must exist")
        tape = HERO_TAPE.read_text(encoding="utf-8")
        self.assertTrue(tape.isascii(), "hero.tape must be ASCII only")
        self.assertIsNone(LOCAL_PATH.search(tape), "hero.tape must not contain local paths")
        self.assertTrue(HERO_PNG.is_file(), "docs/media/hero.png must exist")
        data = HERO_PNG.read_bytes()
        self.assertLessEqual(len(data), 350 * 1024, "hero.png exceeds 350 KB budget")
        self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n", "hero.png must be a valid PNG")
        width, height = struct.unpack(">II", data[16:24])
        self.assertEqual((width, height), (1280, 800), "hero.png must be 1280x800 (16:10)")
        readme = README.read_text(encoding="utf-8")
        self.assertIn("![fake-openai CLI demo](docs/media/hero.png)", readme)


class BumpScriptTest(unittest.TestCase):
    def _run_bump(
        self, initial_ver: str, *extra_args: str, env_override: dict[str, str] | None = None
    ) -> tuple[str, str]:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            cargo_toml = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
            cargo_toml = re.sub(
                r'(?m)^version\s*=\s*"[^"]+"',
                f'version = "{initial_ver}"',
                cargo_toml,
                count=1,
            )
            (root / "Cargo.toml").write_text(cargo_toml, encoding="utf-8")
            orig_lock = (ROOT / "Cargo.lock").read_text(encoding="utf-8")
            (root / "Cargo.lock").write_text(orig_lock, encoding="utf-8")
            shutil.copy2(ROOT / "mise.toml", root / "mise.toml")
            (root / "src").mkdir()
            (root / "src/main.rs").write_text("fn main() {}\n", encoding="utf-8")
            env = os.environ.copy()
            if env_override:
                env.update(env_override)
            proc = subprocess.run(
                [sys.executable, str(BUMP_SCRIPT), "--root", str(root), *extra_args],
                env=env,
                capture_output=True,
                text=True,
                check=True,
            )
            updated_toml = (root / "Cargo.toml").read_text(encoding="utf-8")
            updated_lock = (root / "Cargo.lock").read_text(encoding="utf-8")
            m = re.search(r'(?m)^version\s*=\s*"([^"]+)"', updated_toml)
            self.assertIsNotNone(m)
            new_ver = m.group(1)
            self.assertIn(f'name = "fake-openai"\nversion = "{new_ver}"', updated_lock)
            # third-party packages must remain untouched
            self.assertEqual(
                updated_lock.replace(
                    f'name = "fake-openai"\nversion = "{new_ver}"',
                    'name = "fake-openai"\nversion = "0.1.0"',
                ),
                orig_lock,
            )
            return new_ver, proc.stdout

    def test_default_minor_bump_resets_patch(self):
        new_ver, out = self._run_bump("0.9.6")
        self.assertEqual(new_ver, "0.10.0")
        self.assertIn("git tag v0.10.0", out)

    def test_patch_major_and_explicit_version(self):
        self.assertEqual(self._run_bump("1.2.3", "--level", "patch")[0], "1.2.4")
        self.assertEqual(self._run_bump("1.2.3", "--level", "major")[0], "2.0.0")
        self.assertEqual(self._run_bump("1.2.3", "--version", "v3.4.5")[0], "3.4.5")

    def test_works_with_empty_cargo_home(self):
        with tempfile.TemporaryDirectory() as empty_home:
            new_ver, out = self._run_bump("0.1.0", env_override={"CARGO_HOME": empty_home})
            self.assertEqual(new_ver, "0.2.0")
            self.assertIn("git tag v0.2.0", out)


if __name__ == "__main__":
    unittest.main()
