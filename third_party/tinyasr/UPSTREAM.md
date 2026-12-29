# tinyasr

Вендоренная копия [tinyasr](https://github.com/dkaraush/tinyasr) для офлайн-сборки
нативного движка whisper-station.

- Коммит: `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (2026-12-29)
- Взяты только `src/`, `include/`, `Cargo.toml` и `LICENSE`; модели не входят.
- Лицензия: Apache-2.0, см. `LICENSE`.
- Обновление: заменить файлы из указанного коммита, проверить `tinyasr::version()`
  и формат моделей (сейчас API 10, TZF7), затем пересобрать сервер.
