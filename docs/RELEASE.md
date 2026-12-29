# Релизы и установка (CachyOS/Arch)

GitHub — источник исходников и пакетов. Разработка с macOS и Linux ведётся через
`origin/main`: перед работой `git pull --ff-only`, после проверок — коммит и push.
Установка выполняется на Arch/CachyOS в пользовательской сессии KDE Wayland.

## Выпуск

1. Поднять версию в `pyproject.toml`, `PKGBUILD`, `whisper_station/__init__.py`,
   добавить раздел `## [X.Y.Z]` в `CHANGELOG.md`, обновить примеры тега в README.
2. Проверить `make lint && make test && make test-native`, на Arch — `makepkg -f --nocheck`
   (нужен `rust`), `./install.sh --dry-run` и `whisper-station doctor` в графической сессии.
3. Закоммитить изменения и отправить их на GitHub. Из чистого дерева выполнить
   `make release`: тег запускает Actions, сборку пакета и создание черновика.
4. Проверить черновик GitHub Release и опубликовать его вручную (Publish).

## Установка и обновление

Использовать отдельный checkout, выбрать опубликованный тег из GitHub Releases.
Пример первого запуска и последующего обновления (заменить тег на нужный):

```sh
git clone --branch v0.5.1 --single-branch https://github.com/anton2901/whisper-station.git ws-install
cd ws-install
./install.sh --dry-run
./install.sh
# При следующем обновлении:
test -z "$(git status --porcelain)" && git fetch origin --tags && \
    git checkout --detach v0.5.2 && ./install.sh --dry-run && ./install.sh
whisper-station doctor
```

Перед переходом на другую версию сохранить текущий конфиг `config.toml` из
`${XDG_CONFIG_HOME:-$HOME/.config}/whisper-station/` в отдельный каталог вне Git.
Модели и окружение хранятся в пользовательском XDG data. После обновления запустить
приложение из меню, если демон был остановлен; активный systemd-юнит восстанавливается.
Проверить диктовку, HUD, Esc и вставку текста. Для проверки живого локального
сервера после первой диктовки использовать `whisper-station service status`.

## Откат

В чистом checkout выбрать предыдущий тег и снова выполнить установку, например:

```sh
test -z "$(git status --porcelain)" && git fetch origin --tags && \
    git checkout --detach v0.5.0 && ./install.sh --no-autostart
whisper-station doctor
```

Версию пакета проверить через `pacman -Q whisper-station`. Если предыдущий пакет
уже сохранён, можно остановить демон `whisper-station quit` и установить пакет
через `sudo pacman -U /путь/к/предыдущему.pkg.tar.zst`. После отката запустить
приложение или ранее активный user-юнит. При необходимости вернуть резервную
копию конфига. Полную чистую установку проверять в отдельной тестовой среде.

Публикация в AUR запланирована отдельно: `source` и `sha256sums` из архива релиза,
`makepkg --printsrcinfo`, отдельный AUR checkout и проверка в чистом chroot.
