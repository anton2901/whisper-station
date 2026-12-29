"""Нативный сервер tinyasr: поиск бинарника и проверка установки.

tinyasr — Rust-библиотека с C API, поэтому запускается отдельным процессом,
а не загружается в Qt-приложение. Пакет кладёт бинарник рядом с пакетом
Python; при разработке из репозитория он лежит в `native/tinyasr-server`.
"""

from __future__ import annotations

import os
import shutil
from pathlib import Path

ENV_BINARY = "WHISPER_STATION_TINYASR_SERVER"
BINARY_NAME = "tinyasr-server"


def _root() -> Path:
    return Path(__file__).resolve().parent.parent


def candidates() -> tuple[Path, ...]:
    """Где искать бинарник, в порядке приоритета."""
    override = os.environ.get(ENV_BINARY, "").strip()
    found: list[Path] = []
    if override:
        found.append(Path(override).expanduser())
    root = _root()
    found.extend(
        [
            root / BINARY_NAME,
            root / "native" / "tinyasr-server" / "target" / "release" / "whisper-station-tinyasr",
            root / "native" / "tinyasr-server" / "target" / "debug" / "whisper-station-tinyasr",
        ]
    )
    which = shutil.which("whisper-station-tinyasr")
    if which:
        found.append(Path(which))
    return tuple(found)


def binary_path() -> Path | None:
    """Первый исполняемый бинарник tinyasr-сервера."""
    for candidate in candidates():
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate.resolve()
    return None


def is_installed() -> bool:
    return binary_path() is not None


def install_hint() -> str:
    """Что сказать пользователю, если бинарника нет."""
    return (
        "tinyasr-сервер не найден: установите пакет whisper-station "
        "(в нём бинарник) или соберите из репозитория: "
        "make tinyasr"
    )
