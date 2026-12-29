#!/usr/bin/env bash
# Установка whisper-station на CachyOS/Arch: зависимости, пакет, сервер, модель.
#
#   ./install.sh                 # GPU — Whisper, CPU — tinyasr (по умолчанию)
#   ./install.sh --cpu           # без CUDA; новая установка возьмёт tinyasr
#   ./install.sh --model small   # явная модель (small или tinyasr-en-ru-uk)
#   ./install.sh --dry-run       # только показать план (macOS/Linux)
#   ./install.sh --autostart     # включить автозапуск при обновлении
#   ./install.sh --no-autostart  # сохранить текущее состояние автозапуска
#
# Скрипт идемпотентен: уже установленное пропускает.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DEPS=(pyside6 python-dbus python-gobject pipewire pipewire-audio wl-clipboard libnotify ydotool)
BUILD_DEPS=(rust)
CUDA=auto            # auto|yes|no
MODEL=""             # пусто — выбрать по устройству
AUTOSTART=auto
DRY_RUN=no
ASSUME_YES=no

# Команды до установки пакета: запускаем из репозитория, чтобы не поймать
# старую установленную версию (bin/ сам выставляет PYTHONPATH).
WS="$REPO_DIR/bin/whisper-station"

# JSON-поля из CLI: grep по всему выводу ловит лишнее (например, "configured").
json_field() {
    python3 -c 'import json,sys; data=json.load(sys.stdin); print(data.get(sys.argv[1]))' "$1"
}

model_installed() {
    "$WS" model status 2>/dev/null \
        | python3 -c 'import json,sys; data=json.load(sys.stdin); print(sys.argv[1] in data.get("installed", []))' "$MODEL" \
        | grep -q True
}

say() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
warn() { printf '\033[33m%s\033[0m\n' "$*"; }
die() { printf '\033[31m%s\033[0m\n' "$*" >&2; exit 1; }

usage() {
    sed -n '2,11p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 0
}

while [ $# -gt 0 ]; do
    case "$1" in
        --cuda) CUDA=yes ;;
        --cpu) CUDA=no ;;
        --model) MODEL="${2:?--model требует имя}"; shift ;;
        --autostart) AUTOSTART=yes ;;
        --no-autostart) AUTOSTART=no ;;
        --dry-run) DRY_RUN=yes ;;
        -y|--yes) ASSUME_YES=yes ;;
        -h|--help) usage ;;
        *) die "Неизвестный аргумент: $1 (см. --help)" ;;
    esac
    shift
done

# План доступен и на macOS, без pacman, Python, Qt и вызовов приложения.
if [ "$DRY_RUN" = yes ]; then
    say "План установки: CUDA=$CUDA, модель=${MODEL:-auto}, автозапуск=$AUTOSTART"
    printf '   Каталог: %s\n' "$REPO_DIR"
    cat <<'EOF'
   CachyOS/Arch: проверить и установить недостающие зависимости (pacman)
   Собрать пакет из этой версии (makepkg, нужен rust для tinyasr-сервера)
   Остановить демон и установить пакет (pacman -U)
   Для CPU-машины выбрать tinyasr (без venv), для GPU — Whisper; проверить модель
   Сохранить настройки и модели; восстановить активный user-юнит systemd
   Настроить автозапуск при новой установке или с --autostart
   Запустить whisper-station doctor
EOF
    exit 0
fi

# --- проверки окружения ------------------------------------------------
[ "$(id -u)" -eq 0 ] && die "Не запускайте от root: пакет соберётся с root-правами."

if [ -r /etc/os-release ]; then
    # shellcheck disable=SC1091
    . /etc/os-release
    case " ${ID:-} ${ID_LIKE:-} " in
        *arch*) ;;
        *)
            warn "Похоже, это не Arch-based дистрибутив (${PRETTY_NAME:-неизвестно})."
            warn "Проект проверен только на CachyOS/Arch + KDE Plasma 6 + Wayland."
            [ "$ASSUME_YES" = yes ] || read -r -p "Продолжить? [y/N] " answer
            [ "${answer:-n}" = y ] || exit 1
            ;;
    esac
fi

if [ -z "${XDG_SESSION_TYPE:-}" ] || [ "${XDG_SESSION_TYPE}" != "wayland" ]; then
    warn "Сессия не Wayland (${XDG_SESSION_TYPE:-нет}): хоткей и вставка рассчитаны на Wayland."
fi

command -v makepkg >/dev/null || die "Нет makepkg: поставьте base-devel (sudo pacman -S base-devel)."
command -v pacman >/dev/null || die "Нет pacman — это не Arch."

# --- CUDA ---------------------------------------------------------------
if [ "$CUDA" = auto ]; then
    if command -v nvidia-smi >/dev/null && nvidia-smi -L >/dev/null 2>&1; then
        CUDA=yes
    elif [ -e /dev/nvidiactl ]; then
        CUDA=yes
    else
        CUDA=no
    fi
fi
version=$(sed -n 's/^pkgver=//p' "$REPO_DIR/PKGBUILD")
release=$(sed -n 's/^pkgrel=//p' "$REPO_DIR/PKGBUILD")
installed=$(pacman -Q whisper-station 2>/dev/null | awk '{print $2}' || true)
if [ "$AUTOSTART" = auto ] && [ -z "$installed" ]; then
    AUTOSTART=yes
fi

say "План: CUDA=$CUDA, модель=${MODEL:-auto}, автозапуск=$AUTOSTART, каталог=$REPO_DIR"

if [ -f "$HOME/.config/whisper-dictate/config.toml" ]; then
    warn "Найден старый конфиг ~/.config/whisper-dictate — настройки перенесутся из него."
    warn "Для чистого старта удалите: ~/.config/whisper-dictate ~/.config/whisper-station"
fi

# --- 1. зависимости -----------------------------------------------------
say "Зависимости"
missing=$(pacman -T "${DEPS[@]}" "${BUILD_DEPS[@]}" 2>/dev/null || true)
if [ -n "$missing" ]; then
    # shellcheck disable=SC2086
    sudo pacman -S --needed --noconfirm $missing
else
    echo "   всё уже стоит"
fi

# --- 2. пакет -----------------------------------------------------------
say "Пакет whisper-station"
restart_systemd() {
    systemctl --user start whisper-station.service
}
restore_unit=no
if [ "$installed" = "$version-$release" ]; then
    echo "   уже установлен $installed"
else
    ( cd "$REPO_DIR" && makepkg -f --nocheck )
    pkg=$(cd "$REPO_DIR" && makepkg --packagelist)
    [ -f "$pkg" ] || die "Пакет не найден: $pkg"
    if command -v systemctl >/dev/null && systemctl --user is-active --quiet whisper-station.service; then
        systemctl --user stop whisper-station.service
        restore_unit=yes
        trap restart_systemd EXIT
    else
        "$WS" quit
    fi
    sudo pacman -U --noconfirm "$pkg"
fi

# --- 3. движок и модель ------------------------------------------------
CONFIG_PATH=$("$WS" config | sed -n '1p')
HAS_CONFIG=no
[ -f "$CONFIG_PATH" ] && HAS_CONFIG=yes
if [ -n "$MODEL" ]; then
    case "$MODEL" in
        tinyasr-*) ENGINE=tinyasr ;;
        *) ENGINE=whisper ;;
    esac
elif [ "$HAS_CONFIG" = yes ]; then
    ENGINE=$("$WS" model status | json_field engine)
    MODEL=$("$WS" model status | json_field configured)
elif [ "$CUDA" = yes ]; then
    ENGINE=whisper
    MODEL=large-v3-turbo
else
    # На CPU-машине по умолчанию лёгкий tinyasr: без venv и 40 МБ модели.
    ENGINE=tinyasr
    MODEL=tinyasr-en-ru-uk
fi
say "Движок $ENGINE, модель $MODEL"

# --- 4. окружение сервера ----------------------------------------------
if [ "$ENGINE" = tinyasr ]; then
    say "Окружение сервера (tinyasr)"
    echo "   не нужно: нативный tinyasr-сервер входит в пакет"
else
    say "Окружение сервера (faster-whisper)"
    if [ "$("$WS" server status | json_field installed)" = "True" ]; then
        if [ "$CUDA" = yes ] && [ "$("$WS" server status | json_field cuda)" != "True" ]; then
            "$WS" server install --cuda
        else
            echo "   уже установлено"
        fi
    elif [ "$CUDA" = yes ]; then
        "$WS" server install --cuda
    else
        "$WS" server install
    fi
fi

# --- 5. модель ----------------------------------------------------------
"$WS" model use --name "$MODEL"
say "Модель $MODEL"
if model_installed; then
    echo "   уже скачана"
else
    "$WS" model download --name "$MODEL" --yes
fi

# --- 6. автозапуск ------------------------------------------------------
if [ "$AUTOSTART" = yes ]; then
    say "Автозапуск при входе"
    "$WS" autostart on
fi

# --- 7. проверка --------------------------------------------------------
say "Проверка окружения"
if [ "$restore_unit" = yes ]; then
    trap - EXIT
    restart_systemd
fi
if ! "$WS" doctor; then
    warn "doctor нашёл замечания — смотрите вывод выше."
fi

say "Готово"
cat <<EOF
Запуск:            whisper-station            (иконка в трее, хоткей по умолчанию Meta+Alt+D)
Настройки:         whisper-station settings   (хоткей, модель, вставка)
Лог:               whisper-station log
Повторная проверка: whisper-station doctor
EOF
