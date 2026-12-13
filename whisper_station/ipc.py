"""IPC между CLI и демоном: UNIX-сокет в XDG_RUNTIME_DIR."""

from __future__ import annotations

import fcntl
import json
import logging
import socket
from pathlib import Path
from typing import IO

from .paths import ipc_lock_file, ipc_socket

log = logging.getLogger(__name__)


def send(command: str, timeout: float = 15.0) -> str | None:
    """Отправить команду демону. None — демон не отвечает."""
    socket_path = ipc_socket()
    if not socket_path.exists():
        return None
    client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    client.settimeout(timeout)
    try:
        client.connect(str(socket_path))
    except OSError:
        client.close()
        return None
    try:
        client.sendall((command + "\n").encode("utf-8"))
        chunks: list[bytes] = []
        while True:
            data = client.recv(65536)
            if not data:
                break
            chunks.append(data)
            if b"\n" in data:
                break
        return b"".join(chunks).decode("utf-8", "replace").strip()
    except OSError:
        return None
    finally:
        client.close()


def status(timeout: float = 2.0) -> dict | None:
    """Живой ли демон: возвращает его статус или None."""
    reply = send("status", timeout=timeout)
    if reply is None:
        return None
    try:
        data = json.loads(reply)
    except json.JSONDecodeError:
        return None
    return data if isinstance(data, dict) and data.get("daemon") else None


class InstanceLock:
    """Единственный экземпляр демона: flock на файл в runtime-каталоге.

    Проверка `status()` перед стартом неатомарна. Два автозапуска (user-юнит
    systemd и .desktop из ~/.config/autostart) поднимались в одну миллисекунду,
    оба проходили проверку — и в трее появлялись две иконки, а хоткей
    регистрировался дважды. flock достаётся ровно одному процессу и снимается
    ядром при любом завершении, включая SIGKILL.
    """

    def __init__(self, path: Path | None = None) -> None:
        self._path = path
        self._handle: IO[str] | None = None

    def acquire(self) -> bool:
        path = self._path or ipc_lock_file()
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            handle = open(path, "a+", encoding="utf-8")  # noqa: SIM115 - живёт до release()
            try:
                fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            except OSError:
                handle.close()
                return False
        except OSError as exc:
            # Без XDG_RUNTIME_DIR локальный /tmp общий: чужой файл не наш.
            # Блокировка тут недоступна, но запуск не запрещаем.
            log.warning("lock: не удалось взять %s: %s", path, exc)
            return True
        self._handle = handle
        return True

    def release(self) -> None:
        handle, self._handle = self._handle, None
        if handle is None:
            return
        try:
            fcntl.flock(handle.fileno(), fcntl.LOCK_UN)
        finally:
            handle.close()


def socket_exists() -> bool:
    return ipc_socket().exists()


def listening(timeout: float = 0.3) -> bool:
    """Кто-то принимает соединения на нашем сокете."""
    socket_path = ipc_socket()
    if not socket_path.exists():
        return False
    probe = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    probe.settimeout(timeout)
    try:
        probe.connect(str(socket_path))
    except OSError:
        return False
    finally:
        probe.close()
    return True
