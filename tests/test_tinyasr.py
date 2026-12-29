"""Тесты поиска нативного tinyasr-сервера."""

from __future__ import annotations

import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from whisper_station import tinyasr


class TinyAsrBinaryTest(unittest.TestCase):
    def test_env_override(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "tinyasr-server"
            path.write_text("#!/bin/sh\n", encoding="utf-8")
            path.chmod(0o755)
            with mock.patch.dict(os.environ, {tinyasr.ENV_BINARY: str(path)}):
                self.assertEqual(tinyasr.binary_path(), path)
                self.assertTrue(tinyasr.is_installed())

    def test_missing_binary(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            missing = Path(tmp) / "nope"
            with mock.patch.object(tinyasr, "candidates", return_value=(missing,)):
                self.assertIsNone(tinyasr.binary_path())
                self.assertFalse(tinyasr.is_installed())

    def test_not_executable_is_ignored(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "tinyasr-server"
            path.write_text("no\n", encoding="utf-8")
            path.chmod(0o644)
            with mock.patch.object(tinyasr, "candidates", return_value=(path,)):
                self.assertIsNone(tinyasr.binary_path())

    def test_install_hint(self) -> None:
        self.assertIn("make tinyasr", tinyasr.install_hint())


if __name__ == "__main__":
    unittest.main()
