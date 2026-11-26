# Выпуск лаунчера

Каждый пуш в `main` (и каждый ручной запуск, `workflow_dispatch`) собирает лаунчер и престартер для всех целей, упаковывает их, подписывает, если заданы секреты подписи, и публикует релиз в ваше хранилище командой `equil-publisher publish-launcher`. Workflow: `.github/workflows/release.yml` для GitHub и `.gitea/workflows/release.yml` для Gitea. Задания и шаги у них одинаковые, различаются версии действий `actions/*` и один дополнительный шаг только для Gitea, «Install rustup», который устанавливает rustup, если его нет в образе раннера.

## Workflow

Задание `build` запускается для каждой цели на своём раннере:

| Метка раннера | Цель | Платформа (`os`/`arch`) |
| --- | --- | --- |
| `windows-latest` | `x86_64-pc-windows-msvc` | `windows`/`x86_64` |
| `macos-latest` | `aarch64-apple-darwin` | `macos`/`arm64` |
| `macos-latest` | `x86_64-apple-darwin` | `macos`/`x86_64` |
| `ubuntu-22.04` | `x86_64-unknown-linux-gnu` | `linux`/`x86_64` |
| `ubuntu-22.04-arm` | `aarch64-unknown-linux-gnu` | `linux`/`arm64` |

FreeBSD появится в одном из следующих этапов (M9).

Каждый запуск `build` делает следующее:

1. Клонирует репозиторий вместе с подмодулями (`equilauncher/`) и ставит тулчейн из `rust-toolchain.toml`.
2. Собирает лаунчер (`cargo build --release --target <цель>`) и престартер (то же, с `--manifest-path prestarter/Cargo.toml`).
3. На Linux упаковывает обе программы в AppImage (`launcher.AppImage`, `prestarter.AppImage`) через `linuxdeploy`, который кладёт в них несистемные библиотеки. Иконка: `branding/tray.png`.
4. На macOS кладёт престартер в `prestarter.app` (`Contents/MacOS` и `Info.plist`) и упаковывает его в `prestarter.app.zip`.
5. Подписывает, как описано ниже, только те шаги, для которых заданы секреты.
6. Загружает файлы как артефакт workflow `release-<os>-<arch>`.

Задание `publish` ждёт все задания `build`, работает на `ubuntu-22.04`, ставит `equil-publisher` из `equilauncher/crates/equil-publisher`, скачивает артефакты `release-*` и один раз вызывает `publish-launcher`: `--build` равен номеру запуска, на каждый файл по одному `--artifact KIND:OS:ARCH=PATH`. Затем загружает артефакт `prestarter-downloads`.

Имена программ и идентификатор bundle заданы в блоке `env` в начале workflow:

| Переменная | По умолчанию | Значение |
| --- | --- | --- |
| `EQUIL_BUILD` | номер запуска | Номер сборки релиза. Лаунчер и престартер встраивают его при сборке, а `publish-launcher` подписывает его в манифесте релиза. Он должен расти с каждым запуском. |
| `LAUNCHER_BIN` | `launcher` | Имя бинарника лаунчера, `[[bin]]` корневого пакета. |
| `PRESTARTER_BIN` | `prestarter` | Имя бинарника престартера, `[[bin]]` из `prestarter/`. |
| `BUNDLE_ID` | `com.example.launcher` | `CFBundleIdentifier` приложения macOS. Замените на свой идентификатор. |

Если вы переименовали бинарник, измените и переменную.

## Секреты и переменные

Задайте их в настройках репозитория (GitHub: Settings, Secrets and variables, Actions; Gitea: Settings, Actions).

Публикация, обязательно:

| Имя | Вид | Значение |
| --- | --- | --- |
| `EQUIL_STORAGE` | переменная | Куда публиковать: локальная папка или `s3://bucket[/prefix]`. |
| `EQUIL_SIGNING_KEY` | секрет | Секретный ключ Ed25519 проекта (создаётся `equil-publisher keygen`). Его публичный ключ идёт в `public_keys` файла `launcher.toml`. |

Только если `EQUIL_STORAGE` указывает на `s3://`. Публикатор читает значения `AWS_*` только тогда; для локальной папки их не задавайте.

| Имя | Вид | Значение |
| --- | --- | --- |
| `AWS_ACCESS_KEY_ID` | секрет | Ключ доступа S3-хранилища. |
| `AWS_SECRET_ACCESS_KEY` | секрет | Секретный ключ S3-хранилища. |
| `AWS_REGION` | секрет | Регион бакета. Многим S3-совместимым сервисам нужно `auto` или любое фиксированное значение. |
| `AWS_ENDPOINT` | секрет | URL конечной точки хранилища, для S3-совместимых сервисов. |

Подпись, всё необязательно. Шаг выполняется, только если заданы его секреты; без них сборка остаётся неподписанной, а релиз всё равно проходит.

| Имя | Вид | Где используется |
| --- | --- | --- |
| `WINDOWS_CERTIFICATE` | секрет | signtool: сертификат подписи кода в виде файла PFX, в base64. |
| `WINDOWS_CERTIFICATE_PASSWORD` | секрет | signtool: пароль PFX. |
| `MACOS_CERTIFICATE` | секрет | codesign: сертификат Developer ID в виде файла P12, в base64. |
| `MACOS_CERTIFICATE_PASSWORD` | секрет | codesign: пароль P12. |
| `MACOS_SIGNING_IDENTITY` | секрет | codesign: идентификатор подписи, например `Developer ID Application: Name (TEAMID)`. |
| `APPLE_ID` | секрет | notarytool: Apple ID. |
| `APPLE_TEAM_ID` | секрет | notarytool: идентификатор команды. |
| `APPLE_APP_PASSWORD` | секрет | notarytool: пароль приложения для этого Apple ID. |

- Windows: при заданном `WINDOWS_CERTIFICATE` signtool подписывает `launcher.exe` и `prestarter.exe` до публикации.
- macOS: при заданных `MACOS_CERTIFICATE` и `MACOS_SIGNING_IDENTITY` codesign подписывает лаунчер, престартер и `prestarter.app` с hardened runtime. Если заданы и все секреты `APPLE_*`, приложение нотаризуется через notarytool и получает staple до упаковки в zip. Нотаризация охватывает только приложение; голые бинарники подписаны, но staple к ним применить нельзя.
- Linux: ничего не подписывается. Доверие к лаунчеру держится на подписанном манифесте релиза.

Не коммитьте секреты. Workflow берёт каждый из них только из хранилища секретов.

## Метки раннеров

GitHub предоставляет все метки из таблицы. Для Gitea зарегистрируйте раннеры (`act_runner`) с метками `ubuntu-22.04`, `ubuntu-22.04-arm`, `windows-latest` и `macos-latest`. Раннеры Windows и macOS должны работать на хосте (не в контейнере); для Windows нужны Git Bash и, если вы подписываете, Windows SDK (signtool). Задания Gitea устанавливают rustup, если его нет в образе раннера. Gitea должна поддерживать версию 4 действий для артефактов, которую использует её workflow.

## Что публикуется и куда

`publish-launcher` загружает эти файлы в `EQUIL_STORAGE` и подписывает манифест релиза в `launcher/current.json` (см. манифест релиза в спецификации). Виды артефактов:

| Вид | Платформы | Файл |
| --- | --- | --- |
| `launcher` | все пять | `launcher` (`launcher.exe` на Windows) |
| `launcher_appimage` | linux `x86_64`, `arm64` | `launcher.AppImage` |
| `prestarter` | все пять | `prestarter` (`prestarter.exe` на Windows) |
| `prestarter_appimage` | linux `x86_64`, `arm64` | `prestarter.AppImage` |

Всего 14 артефактов. Престартер игрока читает этот релиз, чтобы обновить себя и лаунчер.

## Загрузки для игроков

Новый игрок ставит проект через престартер. Файлы, которые нужно ему дать, лежат в артефакте workflow `prestarter-downloads` этого запуска. Разместите их на своём сайте; лаунчер их не ищет.

| Файл | Для чего |
| --- | --- |
| `prestarter-windows-x86_64.exe` | Windows |
| `prestarter-macos-arm64.app.zip`, `prestarter-macos-x86_64.app.zip` | macOS, как приложение (распаковать и открыть) |
| `prestarter-macos-arm64`, `prestarter-macos-x86_64` | macOS, голый бинарник |
| `prestarter-linux-x86_64.AppImage`, `prestarter-linux-arm64.AppImage` | Linux, как AppImage |
| `prestarter-linux-x86_64`, `prestarter-linux-arm64` | Linux, голый бинарник |

Имена следуют за `PRESTARTER_BIN`. Артефакты workflow не сохраняют бит исполнения, поэтому скажите игрокам на Linux и macOS выполнить `chmod +x` для AppImage или голого бинарника. В `.app.zip` бит сохраняется.
