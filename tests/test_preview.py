"""Тесты живого предпросмотра: только HUD, без вставки и буфера."""

from __future__ import annotations

import unittest
from unittest import mock

from PySide6.QtCore import QCoreApplication

from whisper_station import preview as preview_module
from whisper_station.config import Config
from whisper_station.controller import Controller
from whisper_station.preview import Preview


class FakeServer:
    def ensure(self, **_kwargs):  # noqa: ANN003
        raise AssertionError("сервер не должен запускаться")


class FakeRecorder:
    def __init__(self, captured: int = 4000) -> None:
        self.bytes_captured = captured
        self.offset = 0

    def snapshot(self, _seconds: float) -> bytes:
        return b"\x00\x00" * 100

    def pcm_from(self, offset: int) -> bytes:
        self.offset = offset
        return b"\x00\x00" * 50


class MergeTest(unittest.TestCase):
    def test_extends(self) -> None:
        self.assertEqual(preview_module.merge_text("привет", "привет как дела"), "привет как дела")

    def test_overlap_words(self) -> None:
        self.assertEqual(
            preview_module.merge_text("раз два три", "три четыре пять"),
            "раз два три четыре пять",
        )

    def test_short_noise_keeps_previous(self) -> None:
        self.assertEqual(
            preview_module.merge_text("раз два три четыре", "да"), "раз два три четыре"
        )

    def test_empty_keeps_previous(self) -> None:
        self.assertEqual(preview_module.merge_text("текст", ""), "текст")

    def test_regression_keeps_longer(self) -> None:
        self.assertEqual(preview_module.merge_text("раз два три", "раз два"), "раз два три")


class PreviewTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.app = QCoreApplication.instance() or QCoreApplication([])

    def test_work_emits_text(self) -> None:
        preview = Preview(Config())
        got: list[str] = []
        preview.text_ready.connect(got.append)
        result = type("T", (), {"text": "привет", "elapsed_ms": 10})()
        with mock.patch.object(preview_module, "transcribe", return_value=result):
            preview._work(b"\x00\x00" * 100)
        self.assertEqual(got, ["привет"])

    def test_work_swallows_errors(self) -> None:
        preview = Preview(Config())
        with mock.patch.object(preview_module, "transcribe", side_effect=preview_module.SttError("нет")):
            preview._work(b"")  # не должно падать
        preview.end()

    def test_tick_without_recorder_is_silent(self) -> None:
        preview = Preview(Config())
        preview._tick()
        self.assertFalse(preview.active)

    def test_begin_and_end(self) -> None:
        preview = Preview(Config())
        preview.begin(FakeRecorder())
        self.assertTrue(preview.active)
        preview.end()
        self.assertFalse(preview.active)

    def test_stream_mode_emits_cumulative_text(self) -> None:
        cfg = Config(model_engine="tinyasr")
        preview = Preview(cfg)
        got: list[str] = []
        preview.text_ready.connect(got.append)
        recorder = FakeRecorder()
        preview.begin(recorder)
        self.assertTrue(preview._stream)
        preview._offset = 0
        preview._busy = False
        with mock.patch.object(preview_module, "stream_audio", return_value="привет") as stream:
            preview._stream_work(b"\x00\x00", preview._session, preview._generation)
            preview.end()
        self.assertEqual(got, ["привет"])
        self.assertGreaterEqual(stream.call_count, 1)

    def test_stream_error_falls_back_to_windows(self) -> None:
        cfg = Config(model_engine="tinyasr")
        preview = Preview(cfg)
        preview.begin(FakeRecorder())
        self.assertTrue(preview._stream)
        generation = preview._generation
        session = preview._session
        with mock.patch.object(
            preview_module, "stream_audio", side_effect=preview_module.SttError("нет")
        ):
            preview._stream_work(b"\x00\x00", session, generation)
        self.assertFalse(preview._stream)
        preview.end()

    def test_tick_stream_sends_delta(self) -> None:
        cfg = Config(model_engine="tinyasr")
        preview = Preview(cfg)
        recorder = FakeRecorder()
        preview.begin(recorder)
        with mock.patch.object(preview_module, "stream_audio", return_value="") as stream:
            preview._tick()
            # Фоновый поток мог ещё не успеть; проверяем сам факт вызова через join.
            import time
            for _ in range(30):
                if stream.called:
                    break
                time.sleep(0.01)
            preview.end()
        self.assertTrue(stream.called)
        self.assertEqual(preview._offset, 100)

    def test_controller_cancel_stops_preview(self) -> None:
        controller = Controller(Config(), FakeServer())
        calls: list[str] = []
        fake = type("P", (), {"end": lambda self: calls.append("end"),
                              "begin": lambda self, _r: calls.append("begin"),
                              "cfg": None})()
        controller._preview = fake
        controller.cancel()
        self.assertEqual(calls, ["end"])


if __name__ == "__main__":
    unittest.main()
