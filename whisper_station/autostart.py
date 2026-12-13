"""Автозапуск при входе: user-юнит systemd или ~/.config/autostart/*.desktop.

Механизм ровно один. Если юнит включён, файл автозапуска не пишем: иначе оба
стартуют одновременно, демон поднимается дважды, и в трее появляются две иконки.
"""

from __future__ import annotations

import logging
import shutil
import subprocess
import sys
from pathlib import Path

from . import APP_NAME, APP_TITLE
from .paths import autostart_file

log = logging.getLogger(__name__)

SYSTEMD = "systemd"
DESKTOP = "desktop"
OFF = "off"


def launcher_command() -> str:
    """Команда запуска демона: установленный бинарь, иначе текущий Python."""
    installed = shutil.which(APP_NAME)
    if installed:
        return installed
    return f"{sys.executable} -m whisper_station"


def desktop_entry(command: str | None = None) -> str:
    command = command or launcher_command()
    return (
        "[Desktop Entry]\n"
        "Type=Application\n"
        f"Name={APP_TITLE}\n"
        "Comment=Локальная диктовка: запись, распознавание, вставка текста\n"
        f"Exec={command} daemon\n"
        f"Icon={APP_NAME}\n"
        "Terminal=false\n"
        "X-GNOME-Autostart-enabled=true\n"
        "X-KDE-autostart-after=panel\n"
    )


def enable(command: str | None = None) -> Path:
    path = autostart_file()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(desktop_entry(command), encoding="utf-8")
    path.chmod(0o644)
    log.info("autostart: включён (%s)", path)
    return path


def disable() -> None:
    path = autostart_file()
    try:
        path.unlink()
        log.info("autostart: выключен (%s)", path)
    except FileNotFoundError:
        pass


def _unit_installed() -> bool:
    from . import systemd_unit

    try:
        return systemd_unit.unit_path().exists()
    except OSError:
        return False


def _unit_enabled() -> bool:
    """Включён ли user-юнит. Без systemctl — просто «нет»."""
    from . import systemd_unit

    try:
        return _unit_installed() and systemd_unit.is_enabled()
    except (OSError, subprocess.SubprocessError):
        return False


def mechanism() -> str:
    """Действующий способ автозапуска: systemd, desktop или off."""
    if _unit_enabled():
        return SYSTEMD
    if autostart_file().exists():
        return DESKTOP
    return OFF


def is_enabled() -> bool:
    return mechanism() != OFF


def reconcile() -> str:
    """Убрать второй механизм автозапуска, оставшийся с прошлых версий."""
    if mechanism() == SYSTEMD and autostart_file().exists():
        disable()
        log.info("autostart: .desktop убран — автозапуск уже через user-юнит systemd")
    return mechanism()


def apply(enabled: bool, command: str | None = None) -> str:
    """Привести автозапуск к одному механизму; вернуть фактическое состояние.

    Установленный юнит systemd — основной способ: файл автозапуска рядом с ним
    дал бы второй демон при входе. При выключении гасим только автозапуск,
    работающий процесс не трогаем.
    """
    if not enabled:
        if _unit_installed():
            from . import systemd_unit

            systemd_unit.set_enabled(False)
        disable()
        return mechanism()
    if _unit_installed():
        from . import systemd_unit

        if _unit_enabled() or systemd_unit.set_enabled(True):
            disable()
            return SYSTEMD
    enable(command)
    return DESKTOP
