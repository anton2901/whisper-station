"""Живой предпросмотр распознавания в HUD.

Для Whisper, как и раньше, раз в 1.8 с отправляется последний кусок аудио
отдельным WAV-запросом. Для tinyasr используется потоковая сессия: аудио
дописывается небольшими кусками, а сервер возвращает накопленный текст.
Целевое окно, буфер обмена и вставка этого модуля не касаются: финальный
текст по-прежнему появляется у пользователя только после остановки записи.

Выключить: `[preview] live = false` (или галочка в настройках).
"""

from __future__ import annotations

import logging
import threading
import uuid

from PySide6.QtCore import QObject, QTimer, Signal

from .config import Config
from .recorder import Recorder, pcm_to_wav
from .stt import SttError, stream_audio, transcribe

log = logging.getLogger(__name__)

INTERVAL_MS = 1800
STREAM_INTERVAL_MS = 700
MAX_SECONDS = 8.0
TIMEOUT = 20.0


def _words(items: list[str]) -> list[str]:
    return [item.strip(".,!?;:—-\"'«»()").lower() for item in items]


def merge_text(previous: str, fresh: str) -> str:
    """Склеить новый фрагмент с накопленным по перекрытию слов.

    Окно предпросмотра скользит, поэтому каждый ответ начинается не с начала
    фразы. Ищем максимальное перекрытие «хвост старого == начало нового» и
    дописываем только новую часть. Без перекрытия: короткий ответ считаем
    артефактом тишины и оставляем прежний текст (строка застывает).
    """
    fresh = fresh.strip()
    if not fresh:
        return previous
    if not previous:
        return fresh
    if fresh.startswith(previous):
        return fresh
    if previous.startswith(fresh):
        return previous
    old_words, new_words = previous.split(), fresh.split()
    limit = min(len(old_words), len(new_words))
    for size in range(limit, 0, -1):
        if _words(old_words[-size:]) == _words(new_words[:size]):
            return " ".join(old_words + new_words[size:])
    if len(new_words) * 2 < len(old_words):
        return previous
    return fresh


class Preview(QObject):
    """Живой предпросмотр накопленного аудио — только для HUD."""

    text_ready = Signal(str)

    def __init__(self, cfg: Config, parent: QObject | None = None) -> None:
        super().__init__(parent)
        self.cfg = cfg
        self._recorder: Recorder | None = None
        self._busy = False
        self._text = ""
        self._stream = False
        self._session: str | None = None
        self._offset = 0
        self._generation = 0
        self._timer = QTimer(self)
        self._timer.setInterval(INTERVAL_MS)
        self._timer.timeout.connect(self._tick)

    @property
    def active(self) -> bool:
        return self._recorder is not None

    def begin(self, recorder: Recorder) -> None:
        self._generation += 1
        self._recorder = recorder
        self._busy = False
        self._text = ""
        self._offset = 0
        self._stream = self.cfg.model_engine == "tinyasr"
        if self._stream:
            self._session = uuid.uuid4().hex
            self._timer.setInterval(STREAM_INTERVAL_MS)
        else:
            self._session = None
            self._timer.setInterval(INTERVAL_MS)
        self._timer.start()

    def end(self) -> None:
        self._timer.stop()
        session, self._session = self._session, None
        self._generation += 1
        self._recorder = None
        self._busy = False
        self._text = ""
        self._stream = False
        if session:
            self._cancel_async(session)

    def _cancel_async(self, session: str) -> None:
        cfg = self.cfg
        threading.Thread(
            target=self._cancel_work, args=(cfg, session), name="preview-cancel", daemon=True
        ).start()

    @staticmethod
    def _cancel_work(cfg: Config, session: str) -> None:
        try:
            stream_audio(b"", cfg, session, cancel=True, timeout=5.0)
        except Exception:  # noqa: BLE001 - отмена предпросмотра не должна шуметь
            log.debug("preview: не удалось закрыть потоковую сессию", exc_info=True)

    def _tick(self) -> None:
        recorder = self._recorder
        if recorder is None or self._busy:
            return
        if recorder.bytes_captured == 0:
            return
        if self._stream:
            pcm = recorder.pcm_from(self._offset)
            if not pcm:
                return
            self._offset += len(pcm)
            self._busy = True
            session = self._session
            if session is None:
                self._busy = False
                return
            log.debug("preview: потоковый кусок, %.1f с аудио", len(pcm) / 2 / 16000)
            threading.Thread(
                target=self._stream_work,
                args=(pcm, session, self._generation),
                name="tinyasr-preview",
                daemon=True,
            ).start()
            return
        self._busy = True
        pcm = recorder.snapshot(MAX_SECONDS)
        log.debug("preview: запрос, %.1f с аудио", len(pcm) / 2 / 16000)
        threading.Thread(target=self._work, args=(pcm,), daemon=True).start()

    def _stream_work(self, pcm: bytes, session: str, generation: int) -> None:
        try:
            text = stream_audio(pcm, self.cfg, session).strip()
            if generation != self._generation or not self._stream:
                return
            if text and text != self._text:
                self._text = text
                self.text_ready.emit(text)
        except SttError as exc:
            log.debug("preview: поток недоступен, возвращаюсь к окнам: %s", exc)
            if generation == self._generation:
                self._stream = False
                self._session = None
                self._timer.setInterval(INTERVAL_MS)
        except Exception:  # noqa: BLE001 - предпросмотр не должен ломать запись
            log.debug("preview: ошибка потока", exc_info=True)
            if generation == self._generation:
                self._stream = False
                self._session = None
                self._timer.setInterval(INTERVAL_MS)
        finally:
            if generation == self._generation:
                self._busy = False

    def _work(self, pcm: bytes) -> None:
        try:
            result = transcribe(
                pcm_to_wav(pcm), self.cfg, timeout=TIMEOUT, retries=0
            )
            merged = merge_text(self._text, result.text)
            if merged and merged != self._text:
                self._text = merged
                self.text_ready.emit(merged)
        except SttError as exc:
            log.debug("preview: %s", exc)
        except Exception:  # noqa: BLE001 - предпросмотр не должен ломать запись
            log.debug("preview: ошибка", exc_info=True)
        finally:
            self._busy = False
