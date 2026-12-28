[English](./README.md) · **Русский**

<div align="center">

<img src="assets/header.png" alt="sezish" width="100%">

# sezish

**Речевые инструменты для узбекского рынка. Сначала узбекский и русский.**

**[sezi.sh](https://sezi.sh)**

</div>

*Sezish* по-узбекски значит «восприятие»: от *sezmoq*, ощущать, чувствовать.

В этом репозитории живут десктопные версии, сборки раздаются с `dl.sezi.sh`. Код открыт под Apache-2.0. Собранное приложение для Mac включает [tinyasr](https://github.com/dkaraush/tinyasr) и распространяется под [GPL-3.0-or-later](./app/LICENSE-GPL-3.0); подробности в [списке сторонних компонентов](./app/THIRD_PARTY_NOTICES.md).

## Что умеет

- **Диктовка**: зажал клавишу, сказал, отпустил; текст падает туда, где курсор.
- **Запись встреч** (macOS): системный звук и микрофон, диаризация в две дорожки, транскрипция и AI-резюме.

## Части

| Путь | Что |
|---|---|
| [`app/`](./app) | macOS-приложение в меню-баре: диктовка, встречи, резюме. Референсная реализация |
| [`win/`](./win) | Windows-порт диктовки (Tauri v2 + Rust), ранняя бета |
| [`sezish`](./sezish) | CLI-транскрибатор встреч, один Python-файл |
| [`docs/`](./docs) | ADR и ресёрч |
| [`assets/`](./assets) | Общая графика |

## Сборка

```bash
cd app && make build    # macOS
cd win && cargo build   # Windows
./sezish meeting.mp4    # CLI, сборка не нужна
```

Тестерам сюда: [TESTING.md](./TESTING.md). Агентам сюда: [AGENTS.md](./AGENTS.md).
