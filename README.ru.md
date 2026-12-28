<p align="right"><a href="./README.md">English</a> · <b>Русский</b></p>

<p align="center">
  <img src="assets/hero.webp" alt="Звуковая волна превращается в строки текста у курсора" width="100%">
</p>

<h1 align="center">sezish</h1>

<p align="center"><b>Зажми клавишу, скажи, и текст появится там, где стоит курсор.</b><br>
Голосовой ввод с открытым кодом для Mac и Windows. Понимает узбекский, русский, казахский, киргизский и английский.<br>
Работает без интернета с моделью на твоём компьютере. Без регистрации и подписки.</p>

<p align="center">
  <a href="https://github.com/smixs/sezish-desktop/stargazers"><img alt="Звёзды" src="https://img.shields.io/github/stars/smixs/sezish-desktop?style=flat&logo=github&color=ff3600"></a>
  <img alt="macOS 14.2 и новее, Apple Silicon" src="https://img.shields.io/badge/macOS-14.2%2B%20Apple%20Silicon-111?logo=apple">
  <img alt="Windows x64, бета" src="https://img.shields.io/badge/Windows-x64%20beta-0078d4">
  <img alt="Swift 6" src="https://img.shields.io/badge/Swift-6-f05138?logo=swift&logoColor=white">
  <img alt="Rust и Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-24c8db?logo=rust&logoColor=white">
  <a href="LICENSE"><img alt="Лицензия Apache-2.0" src="https://img.shields.io/badge/code-Apache--2.0-ff0044"></a>
</p>

<p align="center">
  <a href="https://dl.sezi.sh/sezish.dmg"><b>Скачать для Mac</b></a> ·
  <a href="https://dl.sezi.sh/win/sezish-setup.exe"><b>Скачать для Windows</b></a> ·
  <a href="https://sezi.sh/ru/">sezi.sh</a> ·
  <a href="https://t.me/sezishbot">Бот в Telegram</a> ·
  <a href="https://apps.apple.com/app/sezish/id6797380577">iPhone</a>
</p>

---

*Sezish* по-узбекски значит «восприятие», от *sezmoq*, чувствовать.

## Слова видны, пока говоришь

<p align="center"><img src="assets/live-text-ru.svg" alt="Пилюля растёт, пока вы говорите, и показывает слова" width="760"></p>

Круг на экране растягивается в пилюлю и показывает последние слова. Бледные слова ещё могут измениться. Отпускаешь клавишу, и текст вставляется. На Apple M4 шесть диктовок по 9-19 секунд были готовы через 0,05-0,25 с после отпускания.

> [!NOTE]
> Живой текст, модель TinyASR и личный словарь уже есть в коде и выйдут в следующей версии для Mac. Живой текст и словарь уже работают в [сборке из исходников](#сборка). Файл модели TinyASR появится вместе с выпуском.

## Что умеет

| | Mac | Windows (бета) |
|---|:---:|:---:|
| **Диктовка в любое приложение**: зажал клавишу, сказал, отпустил | ✅ | ✅ |
| **Распознавание без интернета** моделью на компьютере | ✅ | ✅ |
| **Живой текст** в пилюле во время речи | следующая версия | – |
| **Личный словарь** имён и терминов | следующая версия | – |
| **История диктовок**, включая неудачные | ✅ | ✅ |
| **Запись встреч**: звук системы и микрофон, с делением на «Я» и «Они» | ✅ | – |
| **Резюме встречи** через твой Claude Code или Codex | ✅ | – |

### Встреча превращается в текст

<p align="center"><img src="assets/meetings.webp" alt="Несколько голосов сходятся в одну ленту" width="760"></p>

Приложение для Mac записывает Zoom, Google Meet, Telegram и любой другой звук и расшифровывает его на твоём компьютере.

## Модели на выбор

| Модель | Языки | Размер | Знаки препинания |
|---|---|---|:---:|
| Многоязычная (по умолчанию) | узбекский, русский, казахский, киргизский | 225 МБ | – |
| Русский + английский | русский, английский | 225 МБ | ✅ |
| [TinyASR](https://github.com/dkaraush/tinyasr) (следующая версия) | русский, английский | 45 МБ | ✅ |

## Приватность

Готовое приложение сразу после установки отправляет диктовки в облако sezish по защищённому соединению. Выбери локальную модель в настройках распознавания, и звук диктовок останется на компьютере, а интернет не понадобится. В сборке из исходников ключа от облака нет, она сразу работает с локальной моделью. Встречи всегда расшифровываются на компьютере. Для резюме текст встречи уходит тому помощнику, которого ты выбрал.

## Сборка

**Mac** (Apple Silicon, Xcode):

```bash
git clone https://github.com/smixs/sezish-desktop.git
cd sezish-desktop/app
make build
make test
```

**Windows** (Rust, MSVC, LLVM): шаги в [TESTING.md](./TESTING.md).

**Расшифровать файл** из терминала Mac, нужны [uv](https://docs.astral.sh/uv/) и ffmpeg:

```bash
./sezish meeting.mp4
```

## Что внутри

| Путь | Что |
|---|---|
| [`app/`](./app) | Приложение для Mac: Swift 6, SwiftUI, ONNX Runtime, Metal |
| [`win/`](./win) | Приложение для Windows: Rust, Tauri 2 |
| [`sezish`](./sezish) | Расшифровка из терминала, один файл на Python |
| [`docs/adr/`](./docs/adr) | Почему сделано именно так |
| [`specs/tla/`](./specs/tla) | Модели TLA+ для мест, где прячутся ошибки порядка событий |

## Как помочь

Нашёл ошибку или слово, которое приложение упорно путает? [Напиши issue](https://github.com/smixs/sezish-desktop/issues): версия приложения, версия системы и шаги. Разработчикам и агентам сначала сюда: [AGENTS.md](./AGENTS.md).

## Лицензия

Код под [Apache-2.0](./LICENSE). Собранное приложение для Mac включает TinyASR и распространяется под [GPL-3.0-or-later](./app/LICENSE-GPL-3.0). Заимствования из [Hex](https://github.com/anomalyco/hex) и других проектов перечислены в [списке сторонних компонентов](./app/THIRD_PARTY_NOTICES.md).

<p align="center"><sub>Сделано в Ташкенте: <a href="https://majento.ai">Majento</a> и <a href="https://github.com/smixs">Serge Shima</a></sub></p>
