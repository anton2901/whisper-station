# whisper-station

[English](README.md) | [Русский](README.ru.md)

Локальная диктовка для KDE Plasma 6 на Wayland: глобальный хоткей → микрофон → локальная
модель распознавания (Whisper или tinyasr) → текст в активном окне. Без облака и телеметрии: сеть только на `127.0.0.1`.

**Статус:** 0.5.1, публикуется как инструмент для **CachyOS/Arch + KDE Plasma 6 + Wayland**.
Другие дистрибутивы и GNOME/Hyprland не проверялись; X11 не поддерживается.

![HUD во время записи](docs/screenshot-hud.png)

## Возможности

- **Глобальный хоткей** через `org.kde.kglobalaccel` с нажатием и отпусканием: режим
  переключения и push-to-talk.
- **HUD** с осциллограммой, таймером, живым предпросмотром распознавания и отменой по `Esc`;
  позицию окна задаёт правило KWin.
- **Текст после распознавания**: свой словарь с нечётким совпадением, удаление филлеров,
  схлопывание повторов, пробел в конце. Словарь также уходит в модель: как
  `initial_prompt` в Whisper или как hotwords в tinyasr.
- **Вставка** через буфер и эмуляцию вставки (`ydotool` поверх `uinput`), `Ctrl+V` или
  `Ctrl+Shift+V` для терминалов, восстановление буфера, режимы `type` и `clipboard`.
- **Два движка распознавания**: Whisper (faster-whisper, CUDA/CPU, шесть моделей) и
  **tinyasr** (INT4, только CPU, одна лёгкая модель ~40 МБ на русский, английский и
  украинский). Движок переключается в настройках. Сервер живёт отдельным процессом,
  выгружается по простою; чужой сервер на том же порту переиспользуется и не убивается.
- **Трей, настройки, автозапуск, systemd user-юнит, `doctor`, CLI.**

## Что нужно

Основной сценарий — CachyOS/Arch, KDE Plasma 6, Wayland (проверено на Plasma 6.8):

- Python 3.12+ с `PySide6`, `dbus-python`, `PyGObject`;
- `pipewire` и `pipewire-audio` (`pw-record`/`pw-play`; `parec` из `libpulse` — запасной
  вариант), `wl-clipboard`, `libnotify`;
- `ydotool` и доступ к `/dev/uinput` — для вставки через `Ctrl+V` (на CachyOS ACL уже есть);
- tinyasr-сервер входит в пакет и отдельного окружения не требует; для Whisper
  приложение ставит venv с faster-whisper. Модели скачиваются по явной команде
  (tinyasr — напрямую с HuggingFace). Для сборки пакета нужен `rust`.

Готовность проверить одной командой: `bin/whisper-station doctor`.

## Установка

### Одной командой

```sh
git clone --branch v0.5.1 --single-branch https://github.com/anton2901/whisper-station.git whisper-station
cd whisper-station
./install.sh
```

Скрипт идемпотентен: ставит зависимости, собирает и устанавливает пакет и скачивает
подходящую модель. На **CPU-машине новая установка выбирает tinyasr** (`tinyasr-en-ru-uk`,
~40 МБ) и не ставит окружение faster-whisper; на машине с NVIDIA — Whisper
(`large-v3-turbo` + CUDA). Существующий конфиг сохраняет выбранный движок. В конце
запускается `doctor`. Ничего не меняя, посмотреть план: `./install.sh --dry-run`.
Варианты: `--cpu`, `--model medium`, `--autostart`, `--no-autostart`, `-y`.

Обновление и откат описаны в [инструкции по релизам](docs/RELEASE.md). Выберите опубликованный тег, настройки и модели останутся в пользовательских каталогах.

### Вручную

```sh
# зависимости (если ещё не стоят)
sudo pacman -S --needed pyside6 python-dbus python-gobject pipewire wl-clipboard libnotify ydotool

makepkg -sf                      # собрать; -s доставит недостающие зависимости
sudo pacman -U whisper-station-*.pkg.tar.zst
```

Пакет кладёт код в `/usr/lib/whisper-station`, обёртку — в `/usr/bin/whisper-station`,
`.desktop` и иконку — в `/usr/share`. Дальше выберите движок и скачайте модель:

```sh
# CPU: tinyasr, без venv
whisper-station model use --name tinyasr-en-ru-uk
whisper-station model download --name tinyasr-en-ru-uk --yes

# Whisper (CPU или CUDA): отдельное окружение
whisper-station server install                     # venv + faster-whisper, ~2 минуты
whisper-station server install --cuda              # для NVIDIA, ~1.4 ГБ колёс
whisper-station model use --name small             # для GPU — large-v3-turbo
whisper-station model download --name small --yes

whisper-station doctor
whisper-station                                     # демон (трей)
whisper-station autostart on                        # автозапуск при входе
```

Модель скачивается только явной командой (или установкой) — сервер сам её не качает.

## Как пользоваться

1. Запустите `whisper-station` (трей) — или включите автозапуск в настройках.
2. Нажмите `Meta+Alt+D`, говорите, нажмите ещё раз. Появится компактный HUD с
   осциллограммой голоса и таймером.
3. Текст распознаётся и вставляется в активное окно (буфер + `Ctrl+V`).
4. `Esc` в HUD — отмена без вставки; кнопки «Стоп»/«Отмена» делают то же самое.

Два режима хоткея (настройки → «Хоткей» → «Режим»):

- **Переключение** (по умолчанию): нажал — говоришь, нажал — стоп и вставка.
- **Удержание** (push-to-talk): держишь клавишу, пока говоришь, отпускаешь — стоп и вставка.
  Отпускание короче 0.35 с считается случайным тапом и просто отменяется.

Живой предпросмотр (включён по умолчанию): пока идёт запись, распознанный текст бегущей
строкой показывается в HUD, но в окно попадает только после остановки. Для tinyasr это
потоковая сессия на сервере, для Whisper — периодические WAV-запросы. Выключить — галочка
в настройках или `[preview] live = false`.

В терминалах вставка — **Ctrl+Shift+V**, а не Ctrl+V: переключите «Сочетание вставки» в
настройках, когда диктуете в консоль. Буфер по умолчанию **не восстанавливается**, поэтому
если вставка не сработала, продиктованный текст остаётся в буфере — его можно вставить вручную.

Если сервер не запущен, приложение поднимет свой (для tinyasr — бинарник из пакета, для
Whisper — venv), дождётся `/health` и погасит его при выходе. Чужой сервер на порту не
убивается и переиспользуется, но только если он того же движка.

## Модель и сервер

Модель и устройство выбираются в настройках → «Модель распознавания» или в конфиге:

```toml
[model]
engine = "whisper" # whisper или tinyasr
name = "small"     # для whisper: tiny, base, small, medium, large-v3-turbo, large-v3
device = "auto"    # auto: CUDA, если видна, иначе CPU (только whisper)
compute = "auto"   # auto: float16 на GPU, int8 на CPU (только whisper)
threads = 0        # 0 — авто: физические ядра для tinyasr, ядра минус два для Whisper
```

| Модель | Размер | Для кого |
|---|---|---|
| `tiny` | 75 МБ | черновики, слабый ноутбук |
| `base` | 145 МБ | простая речь |
| `small` | 0.5 ГБ | разумный выбор для CPU-Whisper |
| `medium` | 1.5 ГБ | сильный CPU, качество выше |
| `large-v3-turbo` | 1.6 ГБ | **по умолчанию для GPU** |
| `large-v3` | 3.1 ГБ | максимум качества, нужна память |
| `tinyasr-en-ru-uk` | 40 МБ | tinyasr: CPU, русский/английский/украинский, ~120 МБ RAM |

### tinyasr: лёгкий движок для CPU

`engine = "tinyasr"` включает нативный Rust-движок tinyasr. Он не использует GPU и
устройство/`compute` из секции `[model]`; `threads` задаёт число потоков CPU. Сервер
`/usr/lib/whisper-station/tinyasr-server` входит в пакет (из репозитория собирается
командой `make tinyasr`) и отдаёт тот же OpenAI-совместимый API, поэтому HUD,
предпросмотр и вставка работают без изменений. Живой предпросмотр использует потоковый
API tinyasr (`/v1/audio/stream`), а не повторные запросы по 8 секунд. По умолчанию
tinyasr слушает отдельный порт `127.0.0.1:8766`: на 8765 может уже работать общий
Whisper-сервер. Если на порту отвечает сервер другого движка, приложение скажет об этом
и не станет его переиспользовать.

```sh
whisper-station model use --name tinyasr-en-ru-uk
whisper-station model download --name tinyasr-en-ru-uk --yes
```

Модель содержит Silero VAD и `tinylid`; при `language = auto` язык определяется по
речи. tinyasr понимает ровно один язык за распознавание, поэтому для рабочей диктовки
лучше явно указать `ru` или `en`. Словарь уходит в tinyasr как hotwords, а затем
проходит обычную пост-коррекцию `textproc.py`.

Сравнения tinyasr с Whisper в upstream нет (есть только с MLKit и Apple Speech), поэтому
на своём материале качество надо проверять отдельно. На GPU Whisper `large-v3-turbo`,
скорее всего, останется точнее; tinyasr выигрывает на CPU, слабых машинах, малом объёме
и быстром старте.

Без NVIDIA всё работает, но на CPU: `ctranslate2` не умеет Intel/AMD GPU, поэтому
`device = "auto"` даёт CPU + `int8`. Замер на 10 потоках (2.4 с речи): `small` — ~1.0 с,
`large-v3-turbo` — ~3.6 с, то есть на CPU большая модель считается медленнее реального
времени. Берите `small` или `medium`. На RTX 3060 (`float16`) та же фраза — **276 мс**.

Для NVIDIA нужны cuBLAS и cuDNN версии 12/9 — системных обычно нет, поэтому
`server install --cuda` доставляет их колёсами NVIDIA в venv. Если библиотек нет, сервер не
падает: при старте делает пробный прогон, уходит на CPU и пишет причину в `/health`
(`fallback`).

Сервер Whisper — свой, в `~/.local/share/whisper-station/server-venv`; tinyasr-сервер
становится рядом с пакетом и venv не требует:

```sh
whisper-station server install|status|start|uninstall
whisper-station model list|status|download|remove|use
```

`/health` показывает загруженную модель и устройство, сервер сам выгружается после 30 минут
простоя (`WHISPER_IDLE_SECONDS`). Чужой сервер по-прежнему поддерживается: если он уже
слушает порт, приложение его использует и не убивает, а свою команду запуска можно задать в
`[transcribe] server_command`. Для tinyasr свой сервер — отдельный бинарник
`tinyasr-server`; при отсутствии сервера приложение сообщает, что именно не найдено.

## Настройки

`~/.config/whisper-station/config.toml` или окно «Настройки…» в трее: хоткей, движок и
модель, устройство, язык, адрес и команда сервера, способ вставки
(`paste`/`type`/`clipboard`), восстановление буфера, словарь терминов и чистка текста,
автозапуск, звуковой сигнал, длительности записи. Словарь уходит в модель как `prompt`
(до 20 терминов, для tinyasr — как hotwords) и дополнительно правит текст после
распознавания.

Хоткей также виден в System Settings → Shortcuts → Whisper Station: менять можно там.
Резервный вариант для любой сессии — назначить сочетание на команду `whisper-station toggle`.

![Окно настроек](docs/screenshot-settings.png)

## Команды

`toggle`, `start`, `stop`, `cancel`, `repaste`, `settings`, `status`, `transcribe FILE`,
`doctor`, `config`, `log`, `autostart on|off|status`, `server install|status|start|uninstall`,
`model list|status|download|remove|use`, `systemd install|enable|disable|status`,
`service status|start`, `quit`, `daemon`.

- `repaste` и пункт трея «Вставить последний текст» — повторная вставка последней диктовки.
- `server install` — окружение Whisper-сервера (venv + faster-whisper), `model use` —
  выбор движка и модели, `model download` — модель (в том числе `tinyasr-en-ru-uk`),
  `model list` показывает модели обоих движков;
  из HuggingFace; обе команды спрашивают подтверждение (`--yes`).
- `systemd enable` — запуск через user-юнит с автоперезапуском; autostart при этом отключается.
- `autostart on` включает ровно один способ: если установлен user-юнит systemd — его,
  иначе `~/.config/autostart/whisper-station.desktop`. Две копии одновременно не бывает.
- Длительность записи: по умолчанию 5 минут, максимум 30 (`[audio] max_seconds`).

## Ограничения (честно)

- Пока это KDE-приложение: хоткей работает через `org.kde.kglobalaccel` — проверено на
  Plasma 6.8 (KWin), XDG-портал `GlobalShortcuts` не используется. На GNOME/Hyprland
  назначьте `whisper-station toggle` на клавишу вручную — остальное заработает.
- X11 не поддерживается: запись и вставка построены на PipeWire и `wl-copy`.
- GPU только NVIDIA: `ctranslate2` не поддерживает Intel/AMD, там будет CPU.
- HUD на время записи забирает фокус (KWin не даёт клавиатуру окну без фокуса, иначе
  не работают `Esc` и кнопки). Перед вставкой HUD прячется, фокус возвращается в окно.
- Позиция HUD задаётся правилом KWin «Whisper Station HUD» (верх экрана по центру):
  Wayland не позволяет клиенту двигать окна. Правило видно и удаляется в
  System Settings → Window Rules; отключается галочкой в настройках приложения.
- Запись идёт через `pw-record`: `parec` на PipeWire не отдаёт данные в pipe, поэтому он
  оставлен только как запасной вариант.
- Короткое нажатие хоткея (меньше 0.25 с) и тишина не считаются ошибкой и не показывают
  уведомлений; запись ниже порога тишины не отправляется в модель, а типовые
  «субтитры/музыка» от Whisper отфильтровываются.
- Восстановление буфера отложено на 1.5 с: Wayland отдаёт данные вставки асинхронно.
- Трей — StatusNotifierItem средствами Qt; на KDE работает без `libayatana-appindicator`.

## Удаление

```sh
whisper-station server uninstall --yes     # окружение сервера
sudo pacman -R whisper-station
rm -rf ~/.config/whisper-station ~/.local/state/whisper-station ~/.local/share/whisper-station
```

Настройки версий до 0.3 лежат в `~/.config/whisper-dictate` и переносятся при запуске;
удалите и его, если нужен полностью чистый старт.

## Документы

Иконка, которая ставится пакетом, — `packaging/whisper-station.svg`. Характер,
типографика, правила HUD и голос интерфейса — [docs/DESIGN.md](docs/DESIGN.md).
Скриншоты для README: `QT_QPA_PLATFORM=offscreen python3 tools/screenshots.py`.

Архитектура и решения — [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md),
[docs/DECISIONS.md](docs/DECISIONS.md), проверки — [docs/VERIFICATION.md](docs/VERIFICATION.md),
план — [docs/ROADMAP.md](docs/ROADMAP.md), публикация — [docs/RELEASE.md](docs/RELEASE.md),
вклад — [CONTRIBUTING.ru.md](CONTRIBUTING.ru.md). Глубокие документы по дизайну пока
по-русски; английская версия — только эта страница и `CONTRIBUTING.md`.

Лицензия: **GNU GPL v3** (`LICENSE`).
