"""Каталог моделей, которые ставит whisper-station.

Whisper — CT2-сборки из HuggingFace, их читает faster-whisper. tinyasr — один
INT4-бандл на несколько языков плюс Silero VAD и tinylid. Размер — сколько
занимает каталог модели на диске, а не вес скачивания.
"""

from __future__ import annotations

import subprocess
from dataclasses import dataclass


@dataclass(frozen=True)
class ModelInfo:
    """Одна модель: короткое имя, репозиторий, размер и подсказка для UI."""

    name: str
    repo: str
    size_mb: int
    quality: int
    speed: str
    note: str
    engine: str = "whisper"
    # (путь в репозитории HuggingFace, имя файла в каталоге модели)
    files: tuple[tuple[str, str], ...] = ()

    @property
    def size_gb(self) -> float:
        return round(self.size_mb / 1024, 1)

    def describe(self) -> str:
        """Строка для настроек и `model list`."""
        return f"{self.name} — {self.size_label}, {self.speed}: {self.note}"

    @property
    def size_label(self) -> str:
        if self.size_mb >= 1024:
            return f"{self.size_gb:.1f} ГБ"
        return f"{self.size_mb} МБ"


# Порядок — от самой лёгкой к самой тяжёлой: так удобнее выбирать в списке.
CATALOG: tuple[ModelInfo, ...] = (
    ModelInfo(
        name="tiny",
        repo="Systran/faster-whisper-tiny",
        size_mb=75,
        quality=1,
        speed="мгновенно",
        note="черновики, слабые машины",
    ),
    ModelInfo(
        name="base",
        repo="Systran/faster-whisper-base",
        size_mb=145,
        quality=2,
        speed="очень быстро",
        note="простая речь",
    ),
    ModelInfo(
        name="small",
        repo="Systran/faster-whisper-small",
        size_mb=484,
        quality=3,
        speed="быстро",
        note="разумный выбор для CPU",
    ),
    ModelInfo(
        name="medium",
        repo="Systran/faster-whisper-medium",
        size_mb=1536,
        quality=4,
        speed="средне",
        note="если CPU справляется",
    ),
    ModelInfo(
        name="large-v3-turbo",
        repo="mobiuslabsgmbh/faster-whisper-large-v3-turbo",
        size_mb=1600,
        quality=5,
        speed="быстро для своего размера",
        note="лучший выбор для GPU",
    ),
    ModelInfo(
        name="large-v3",
        repo="Systran/faster-whisper-large-v3",
        size_mb=3100,
        quality=5,
        speed="медленно",
        note="максимум качества, нужна память",
    ),
)

# tinyasr: модель хранит несколько языков, но распознаёт ровно один за вызов.
# Бандл en-ru-uk покрывает все языки, которые сейчас есть в настройках.
TINYASR_CATALOG: tuple[ModelInfo, ...] = (
    ModelInfo(
        name="tinyasr-en-ru-uk",
        repo="TelegramMessenger/TinyASR",
        size_mb=40,
        quality=4,
        speed="быстро на CPU",
        note="tinyasr: русский, английский, украинский; ~120 МБ RAM, без GPU",
        engine="tinyasr",
        files=(
            ("models/en-ru-uk.tzf.gz", "model.tzf"),
            ("models/silero_vad.onnx.gz", "silero_vad.onnx"),
            ("models/tinylid.bin.gz", "tinylid.bin"),
        ),
    ),
)

ALL_CATALOG: tuple[ModelInfo, ...] = CATALOG + TINYASR_CATALOG
BY_NAME: dict[str, ModelInfo] = {info.name: info for info in ALL_CATALOG}

DEFAULT_MODEL = "large-v3-turbo"
CPU_MODEL = "small"
GPU_MODEL = "large-v3-turbo"


def get(name: str) -> ModelInfo | None:
    return BY_NAME.get(name.strip())


def names(engine: str | None = None) -> tuple[str, ...]:
    return tuple(info.name for info in for_engine(engine))


def for_engine(engine: str | None = None) -> tuple[ModelInfo, ...]:
    """Модели одного движка (None — все)."""
    if engine is None:
        return ALL_CATALOG
    return tuple(info for info in ALL_CATALOG if info.engine == engine)


def default_name(device: str = "auto", engine: str = "whisper") -> str:
    """Что предложить по умолчанию: без GPU тяжёлая модель только мешает."""
    if engine == "tinyasr":
        return TINYASR_CATALOG[0].name
    if device == "cuda":
        return GPU_MODEL
    if device == "cpu":
        return CPU_MODEL
    return DEFAULT_MODEL


def detect_device() -> str:
    """Есть ли рабочая CUDA.

    В окружении сервера отвечает ctranslate2 (он и грузит модель), в окружении
    приложения его нет — тогда смотрим на драйвер через nvidia-smi.
    """
    try:
        import ctranslate2

        if int(ctranslate2.get_cuda_device_count()) > 0:
            return "cuda"
        return "cpu"
    except Exception:  # noqa: BLE001 - пакета нет, проверим драйвер
        pass
    try:
        probe = subprocess.run(  # noqa: S603 - фиксированные аргументы
            ["nvidia-smi", "-L"], capture_output=True, timeout=5, check=False
        )
    except (OSError, subprocess.SubprocessError):
        return "cpu"
    if probe.returncode == 0 and b"GPU" in probe.stdout:
        return "cuda"
    return "cpu"
