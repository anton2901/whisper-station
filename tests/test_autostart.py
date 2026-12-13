"""Тесты автозапуска: содержимое .desktop, включение, один механизм на выбор."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from unittest import mock

from whisper_station import autostart, systemd_unit


class AutostartTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name) / "autostart" / "whisper-station.desktop"
        self.unit = Path(self.tmp.name) / "systemd" / "whisper-station.service"
        patcher = mock.patch.object(autostart, "autostart_file", return_value=self.path)
        patcher.start()
        self.addCleanup(patcher.stop)
        # Юнит на машине разработчика не должен влиять на тесты.
        unit_patcher = mock.patch.object(systemd_unit, "unit_path", return_value=self.unit)
        unit_patcher.start()
        self.addCleanup(unit_patcher.stop)
        enabled_patcher = mock.patch.object(systemd_unit, "is_enabled", return_value=False)
        enabled_patcher.start()
        self.addCleanup(enabled_patcher.stop)
        set_enabled_patcher = mock.patch.object(systemd_unit, "set_enabled", return_value=True)
        self.set_enabled = set_enabled_patcher.start()
        self.addCleanup(set_enabled_patcher.stop)

    def test_desktop_entry(self) -> None:
        entry = autostart.desktop_entry("/usr/bin/whisper-station")
        self.assertIn("Exec=/usr/bin/whisper-station daemon", entry)
        self.assertIn("Type=Application", entry)
        self.assertIn("Icon=whisper-station", entry)

    def test_enable_and_disable(self) -> None:
        self.assertFalse(autostart.is_enabled())
        autostart.enable("/usr/bin/whisper-station")
        self.assertTrue(autostart.is_enabled())
        self.assertIn("daemon", self.path.read_text(encoding="utf-8"))
        autostart.disable()
        self.assertFalse(autostart.is_enabled())

    def test_disable_is_idempotent(self) -> None:
        autostart.disable()
        autostart.disable()
        self.assertFalse(autostart.is_enabled())

    def test_apply_follows_flag(self) -> None:
        self.assertEqual(autostart.apply(True, "/usr/bin/whisper-station"), autostart.DESKTOP)
        self.assertTrue(autostart.is_enabled())
        self.assertEqual(autostart.apply(False), autostart.OFF)
        self.assertFalse(autostart.is_enabled())

    def test_unit_is_preferred_over_desktop(self) -> None:
        """Юнит установлен, но старая галочка уже записала .desktop — дубль убираем."""
        self.unit.parent.mkdir(parents=True)
        self.unit.write_text("[Unit]\n", encoding="utf-8")
        autostart.enable("/usr/bin/whisper-station")
        with mock.patch.object(systemd_unit, "is_enabled", return_value=True):
            self.assertEqual(autostart.mechanism(), autostart.SYSTEMD)
            self.assertEqual(autostart.apply(True), autostart.SYSTEMD)
        self.assertFalse(self.path.exists())

    def test_enable_installed_but_disabled_unit(self) -> None:
        self.unit.parent.mkdir(parents=True)
        self.unit.write_text("[Unit]\n", encoding="utf-8")
        self.assertEqual(autostart.apply(True), autostart.SYSTEMD)
        self.set_enabled.assert_called_once_with(True)
        self.assertFalse(self.path.exists())

    def test_disable_turns_unit_off_without_stopping_daemon(self) -> None:
        self.unit.parent.mkdir(parents=True)
        self.unit.write_text("[Unit]\n", encoding="utf-8")
        autostart.enable("/usr/bin/whisper-station")
        state = {"enabled": True}

        def set_enabled(value: bool) -> bool:
            state["enabled"] = value
            return True

        with (
            mock.patch.object(systemd_unit, "is_enabled", side_effect=lambda: state["enabled"]),
            mock.patch.object(systemd_unit, "set_enabled", side_effect=set_enabled) as called,
        ):
            self.assertEqual(autostart.apply(False), autostart.OFF)
        called.assert_called_once_with(False)
        self.assertEqual(state["enabled"], False)
        self.assertFalse(self.path.exists())

    def test_reconcile_removes_desktop_duplicate(self) -> None:
        self.unit.parent.mkdir(parents=True)
        self.unit.write_text("[Unit]\n", encoding="utf-8")
        autostart.enable("/usr/bin/whisper-station")
        with mock.patch.object(systemd_unit, "is_enabled", return_value=True):
            self.assertEqual(autostart.reconcile(), autostart.SYSTEMD)
        self.assertFalse(self.path.exists())

    def test_reconcile_keeps_desktop_without_unit(self) -> None:
        autostart.enable("/usr/bin/whisper-station")
        self.assertEqual(autostart.reconcile(), autostart.DESKTOP)
        self.assertTrue(self.path.exists())

    def test_broken_systemctl_falls_back_to_desktop(self) -> None:
        self.unit.parent.mkdir(parents=True)
        self.unit.write_text("[Unit]\n", encoding="utf-8")
        self.set_enabled.return_value = False
        self.assertEqual(autostart.apply(True, "/usr/bin/whisper-station"), autostart.DESKTOP)
        self.assertTrue(self.path.exists())


if __name__ == "__main__":
    unittest.main()
