#!/usr/bin/env python3
"""PLAN-064 B-A29 / AC-A29 acceptance suite for auto-scape (native Rust RQ app).

Covers:
  1. Cargo workspace links auto-ui-runtime (ace-bridge), ace-core, ace-av, and
     target/debug/auto-scape.exe is built.
  2. autoscape_desktop_composition: real RQ registration, composed frame,
     input/focus routing, close cleanup, and standalone/fallback evidence.
  3. autoscape_native_gallery: Gallery frames, input persistence, and close cleanup.
  4. autoscape_downloads_view: native download handoff preserving principal &
     permission constraints, rejecting invalid credentials, and clean daemon lifecycle.
"""

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
AUTO_OS_ROOT = Path(os.environ.get("AUTO_OS_ROOT", "D:/autostack/auto-os"))
EXE = ROOT / "target" / "debug" / "auto-scape.exe"


def _run_checked(args: list[str], env: dict[str, str]) -> subprocess.CompletedProcess:
    with tempfile.TemporaryFile(mode="w+b") as out_f, tempfile.TemporaryFile(
        mode="w+b"
    ) as err_f:
        proc = subprocess.run(
            args,
            cwd=str(ROOT),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=out_f,
            stderr=err_f,
        )
        out_f.seek(0)
        err_f.seek(0)
        stdout = out_f.read().decode("utf-8", errors="replace")
        stderr = err_f.read().decode("utf-8", errors="replace")
    if proc.returncode != 0:
        raise AssertionError(
            f"command failed ({proc.returncode}): {' '.join(args)}\n"
            f"--- stdout ---\n{stdout[-4000:]}\n"
            f"--- stderr ---\n{stderr[-4000:]}"
        )
    return subprocess.CompletedProcess(args, proc.returncode, stdout, stderr)


class AutoScapeAceAcceptanceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        if not EXE.is_file():
            raise AssertionError(f"missing built binary: {EXE}")
        rustc_ver = subprocess.check_output(
            ["rustc", "--version"], text=True, encoding="utf-8"
        ).strip()
        cls.env = os.environ.copy()
        cls.env["AUTO_OS_ROOT"] = str(AUTO_OS_ROOT)
        cls.env["ACE_NODE_DESKTOP_PREPARED_RUSTC"] = rustc_ver
        cls.env["AUTO_UI_ASE_M0_E2E"] = "1"
        _run_checked([str(EXE), "--prep-only"], cls.env)

    def test_01_cargo_links_ace_crates_and_binary_exists(self) -> None:
        cargo_toml = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        self.assertIn("auto-ui-runtime", cargo_toml)
        self.assertIn("ace-bridge", cargo_toml)
        self.assertIn("ace-core", cargo_toml)
        self.assertIn("ace-av", cargo_toml)
        self.assertTrue(EXE.is_file())

    def test_02_desktop_composition_rq_registration_and_close_cleanup(self) -> None:
        proc = _run_checked(
            [
                "cargo",
                "test",
                "--test",
                "autoscape_desktop_composition",
                "--",
                "--test-threads=1",
            ],
            self.env,
        )
        self.assertIn("test result: ok.", proc.stdout)

    def test_03_native_gallery_frames_and_cleanup(self) -> None:
        proc = _run_checked(
            [
                "cargo",
                "test",
                "--test",
                "autoscape_native_gallery",
                "--",
                "--test-threads=1",
            ],
            self.env,
        )
        self.assertIn("test result: ok.", proc.stdout)

    def test_04_downloads_handoff_principal_and_credential_rejection(self) -> None:
        proc = _run_checked(
            [
                "cargo",
                "test",
                "--test",
                "autoscape_downloads_view",
                "--",
                "--test-threads=1",
            ],
            self.env,
        )
        self.assertIn("test result: ok.", proc.stdout)


if __name__ == "__main__":
    unittest.main()
