"""Тесты блокировки единственного экземпляра демона."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from unittest import mock

from whisper_station import ipc


class InstanceLockTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name) / "whisper-station.lock"

    def test_second_instance_is_refused(self) -> None:
        first = ipc.InstanceLock(self.path)
        self.assertTrue(first.acquire())
        second = ipc.InstanceLock(self.path)
        self.assertFalse(second.acquire())
        first.release()
        self.assertTrue(second.acquire())
        second.release()

    def test_lock_file_is_created(self) -> None:
        lock = ipc.InstanceLock(self.path)
        self.assertTrue(lock.acquire())
        self.addCleanup(lock.release)
        self.assertTrue(self.path.exists())

    def test_release_is_idempotent(self) -> None:
        lock = ipc.InstanceLock(self.path)
        self.assertTrue(lock.acquire())
        lock.release()
        lock.release()
        again = ipc.InstanceLock(self.path)
        self.assertTrue(again.acquire())
        again.release()

    def test_unwritable_lock_does_not_block_startup(self) -> None:
        with mock.patch("builtins.open", side_effect=PermissionError("denied")):
            lock = ipc.InstanceLock(self.path)
            self.assertTrue(lock.acquire())
        lock.release()

    def test_different_files_do_not_conflict(self) -> None:
        other = Path(self.tmp.name) / "other.lock"
        first = ipc.InstanceLock(self.path)
        second = ipc.InstanceLock(other)
        self.addCleanup(first.release)
        self.addCleanup(second.release)
        self.assertTrue(first.acquire())
        self.assertTrue(second.acquire())


if __name__ == "__main__":
    unittest.main()
