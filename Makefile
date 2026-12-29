PYTHON ?= python3
SRC := .
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' pyproject.toml)

.PHONY: help run daemon test test-native tinyasr lint doctor package clean release

help:
	@echo "make run      — запустить демон из репозитория"
	@echo "make daemon   — то же через bin/whisper-station"
	@echo "make test     — юнит-тесты Python (unittest)"
	@echo "make test-native — тесты нативного tinyasr-сервера (cargo)"
	@echo "make tinyasr  — собрать tinyasr-сервер для запуска из репозитория"
	@echo "make lint     — мини-линтер без внешних зависимостей"
	@echo "make doctor   — проверить окружение (хоткей, вставка, сервер)"
	@echo "make package  — собрать пакет через PKGBUILD"
	@echo "make release  — проверить, поставить тег v$(VERSION) и запустить релиз на GitHub"

run:
	PYTHONPATH=$(SRC) $(PYTHON) -m whisper_station daemon

daemon:
	bin/whisper-station daemon

test:
	PYTHONPATH=$(SRC) $(PYTHON) -m unittest discover -s tests -t . -v

test-native:
	cargo test --manifest-path native/tinyasr-server/Cargo.toml --locked

tinyasr:
	cargo build --release --locked --manifest-path native/tinyasr-server/Cargo.toml

lint:
	$(PYTHON) tools/check.py

doctor:
	bin/whisper-station doctor

package:
	makepkg -f --nocheck

# Черновик релиза собирает GitHub Actions (.github/workflows/release.yml):
# остаётся нажать Publish.
release:
	@test -z "$$(git status --porcelain)" || { echo "Сначала закоммитьте изменения"; exit 1; }
	@if git rev-parse -q --verify "refs/tags/v$(VERSION)" >/dev/null; then \
		echo "Тег v$(VERSION) уже есть: поднимите версию в pyproject.toml/PKGBUILD"; exit 1; fi
	$(MAKE) lint test
	git tag -a "v$(VERSION)" -m "whisper-station $(VERSION)"
	git push origin "v$(VERSION)"
	@echo "Тег v$(VERSION) отправлен: черновик релиза появится в Actions, останется нажать Publish"

clean:
	rm -rf build pkg *.egg-info
	find . -name __pycache__ -type d -prune -exec rm -rf {} +
