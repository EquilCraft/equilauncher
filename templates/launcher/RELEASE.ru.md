# Выпуск лаунчера

Каждый пуш в `main` (и каждый ручной запуск, `workflow_dispatch`) собирает лаунчер и престартер для всех целей, упаковывает их, подписывает, если заданы секреты подписи, и публикует релиз в ваше хранилище командой `equil-publisher publish-launcher`. Без переменной `EQUIL_STORAGE` он ничего не публикует, и запуск может опубликовать ваш собственный сервер: см. [Публикация со своего сервера](#публикация-со-своего-сервера). Workflow: `.github/workflows/release.yml` для GitHub и `.gitea/workflows/release.yml` для Gitea. Задания и шаги у них одинаковые, различаются версии действий `actions/*`, один дополнительный шаг только для Gitea, «Install rustup», который устанавливает rustup, если его нет в образе раннера, и способ сборки под FreeBSD (см. ниже).

## Workflow

Задание `build` запускается для каждой цели на своём раннере, а задание `build-freebsd` собирает под FreeBSD:

| Метка раннера | Цель | Платформа (`os`/`arch`) |
| --- | --- | --- |
| `windows-latest` | `x86_64-pc-windows-msvc` | `windows`/`x86_64` |
| `macos-latest` | `aarch64-apple-darwin` | `macos`/`arm64` |
| `macos-latest` | `x86_64-apple-darwin` | `macos`/`x86_64` |
| `ubuntu-22.04` | `x86_64-unknown-linux-gnu` | `linux`/`x86_64` |
| `ubuntu-22.04-arm` | `aarch64-unknown-linux-gnu` | `linux`/`arm64` |
| `ubuntu-latest` (GitHub), `freebsd` (Gitea) | хостовая цель FreeBSD, `x86_64-unknown-freebsd` | `bsd`/`x86_64` |

На GitHub `build-freebsd` (отображается как `build (bsd-x86_64)`) работает на `ubuntu-latest` и собирает внутри виртуальной машины FreeBSD 14.5 через `vmactions/freebsd-vm`. Он ставит системные библиотеки через `pkg`, а rustup его установщиком, собирает обе программы командой `cargo build --release` для хостовой цели и загружает `release-bsd-x86_64`. Ничего не упаковывается: FreeBSD получает голые бинарники. В Gitea такого действия нет, поэтому то же задание выполняется на вашем раннере с меткой `freebsd`.

Каждый запуск `build` делает следующее:

1. Клонирует репозиторий, затем его подмодули (`equilauncher/`), с ключом развёртывания `EQUILAUNCHER_SSH_KEY`, если этот секрет задан (см. [Закрытый equilauncher](#закрытый-equilauncher)), и ставит тулчейн из `rust-toolchain.toml`.
2. Собирает лаунчер (`cargo build --release --target <цель>`) и престартер (то же, с `--manifest-path prestarter/Cargo.toml`). На Windows обе программы компонуют среду выполнения C статически: см. [Среда выполнения C на Windows](#среда-выполнения-c-на-windows).
3. На Linux упаковывает обе программы в AppImage (`launcher.AppImage`, `prestarter.AppImage`) через `linuxdeploy`, который кладёт в них несистемные библиотеки. Иконка: `branding/tray.png`.
4. На macOS кладёт престартер в `prestarter.app` (`Contents/MacOS` и `Info.plist`) и упаковывает его в `prestarter.app.zip`.
5. Подписывает, как описано ниже, только те шаги, для которых заданы секреты.
6. На macOS проверяет подписи: `codesign --verify --strict --verbose=2` для лаунчера и престартера в `dist/`. Сборка `arm64` проверяется всегда, потому что бинарник arm64 не запустится без подписи; сборка `x86_64` только если она подписана.
7. Загружает файлы как артефакт workflow `release-<os>-<arch>`.

Задание `publish` ждёт все задания `build` и `build-freebsd` и работает на `ubuntu-22.04`. Оно скачивает артефакты `release-*`, каждый в папку с его именем, и пишет `artifacts.txt`: по строке `KIND:OS:ARCH=PATH` на каждый файл, путь внутри папки его артефакта, например `launcher:windows:x86_64=release-windows-x86_64/launcher.exe`. Если задана `EQUIL_STORAGE`, оно ставит `equil-publisher` из `equilauncher/crates/equil-publisher` и один раз вызывает `publish-launcher`: `--build` равен номеру запуска, на каждую строку `artifacts.txt` по одному `--artifact`. В каждом запуске оно загружает артефакты `prestarter-downloads` и `release-artifacts`, в котором лежит `artifacts.txt`.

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

Публикация из workflow. Без `EQUIL_STORAGE` workflow ничего не публикует, и ничего из этого ему не нужно (см. [Публикация со своего сервера](#публикация-со-своего-сервера)):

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

Клонирование, необязательно:

| Имя | Вид | Значение |
| --- | --- | --- |
| `EQUILAUNCHER_SSH_KEY` | секрет | Закрытый ключ ключа развёртывания только для чтения от закрытого репозитория `equilauncher`. См. [Закрытый equilauncher](#закрытый-equilauncher). |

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
- Linux и FreeBSD: ничего не подписывается. Доверие к лаунчеру держится на подписанном манифесте релиза.

Что подпись даёт игроку:

- Лаунчер, который престартер устанавливает и обновляет, скачивает не браузер, поэтому у него нет Mark-of-the-Web (Windows) и атрибута карантина (macOS). SmartScreen и Gatekeeper проверяют только престартер, который игрок скачал. Подпишите хотя бы престартер; подписывать и лаунчер всё равно желательно.
- Windows 11 с Smart App Control проверяет каждую запускаемую программу, лаунчер тоже, и блокирует неподписанную или неизвестную. Подпишите обе.
- Бинарники macOS arm64 не запускаются без подписи. Компоновщик добавляет ad-hoc подпись; её достаточно, чтобы запустить лаунчер, который устанавливает престартер, но не чтобы престартер прошёл Gatekeeper. Workflow при каждом запуске проверяет подписи бинарников arm64, так что отсутствующая подпись роняет сборку, а не запуск у игрока.

Не коммитьте секреты. Workflow берёт каждый из них только из хранилища секретов.

## Закрытый equilauncher

Токен workflow читает только ваш репозиторий, поэтому закрытый подмодуль `equilauncher` он скачать не может. Дайте заданиям ключ развёртывания этого репозитория только для чтения:

1. Создайте пару ключей без пароля: `ssh-keygen -t ed25519 -N '' -C release -f equilauncher-deploy`.
2. Добавьте `equilauncher-deploy.pub` в репозиторий `equilauncher` как ключ развёртывания без права записи (GitHub: Settings, Deploy keys; Gitea: Settings, Deploy Keys).
3. Положите содержимое файла `equilauncher-deploy` в секрет `EQUILAUNCHER_SSH_KEY` вашего репозитория, затем удалите файл.
4. Укажите подмодулю SSH-адрес репозитория и закоммитьте `.gitmodules`, например `git submodule set-url equilauncher git@github.com:<owner>/equilauncher.git`.

Каждое задание, которому нужен `equilauncher/`, само клонирует подмодули командой `git submodule update --init --recursive`. Если секрет задан, git подключается по SSH с этим ключом, а ключ лежит во временном файле только на время шага. Ключ хоста сервера принимается при первой встрече: коммит, который закрепил ваш репозиторий, git проверяет по его хешу. Без секрета git скачивает подмодули по их адресам как есть; это подходит для открытого `equilauncher` по HTTPS.

## Метки раннеров

GitHub предоставляет все метки из таблицы. Для Gitea зарегистрируйте раннеры (`act_runner`) с метками `ubuntu-22.04`, `ubuntu-22.04-arm`, `windows-latest`, `macos-latest` и `freebsd`. Раннеры Windows, macOS и FreeBSD должны работать на хосте (не в контейнере). Раннеру Windows всегда нужны Git Bash и MSVC Build Tools с Windows SDK: они нужны, чтобы собрать `x86_64-pc-windows-msvc`, а не только для signtool при подписи. Раннеру macOS нужен Xcode, а не только его инструменты командной строки: GPUI компилирует свои шейдеры Metal при сборке инструментом `metal` из Xcode. Xcode 26 и новее ставит этот инструмент отдельным компонентом (`xcodebuild -downloadComponent MetalToolchain`). Задания Gitea устанавливают rustup, если его нет в образе раннера. Gitea должна поддерживать версию 4 действий для артефактов, которую использует её workflow.

Раннер `freebsd`: машина x86_64 с FreeBSD (проверенный релиз 14.5), на которой `act_runner` работает в режиме host. Всё нужное для сборки ставится через `pkg`:

```sh
pkg install -y alsa-lib bash cmake curl fontconfig freetype2 git glib libX11 libxcb libxkbcommon pkgconf vulkan-loader wayland zstd
```

Держите раннер на поддерживаемом релизе: `pkg` ставит пакеты, собранные для самого старого поддерживаемого релиза ветки, и в более старой базовой системе может не быть файлов, которых они ждут. На 14.3 `freetype2` запрашивает у pkg-config `bzip2.pc`, который базовая система ставит только начиная с 14.4, поэтому сборка останавливается на `yeslogic-fontconfig-sys`.

Для JavaScript-действий (`actions/checkout`, `actions/upload-artifact`) на раннере нужен `node`, поставьте и его (`pkg install -y node`). Rustup устанавливается workflow, если его нет.

## Среда выполнения C на Windows

`.cargo/config.toml` в корне репозитория встраивает среду выполнения C для Windows (среду MSVC и Universal CRT) в `launcher.exe` и `prestarter.exe`: он передаёт `-C target-feature=+crt-static` каждой сборке для `x86_64-pc-windows-msvc`, и тогда крейт `cc` собирает C-код зависимостей тоже под статическую среду (`/MT`). Поэтому программам нужны только DLL, которые есть в самой Windows, и они запускаются на Windows без Visual C++ Redistributable. Важнее всего это для престартера, первой программы, которую запускает новый игрок.

Cargo читает этот файл, когда работает в корне или в папке ниже, поэтому он действует на обе сборки workflow (в том числе на сборку престартера с `--manifest-path prestarter/Cargo.toml`) и на вашу собственную сборку в `prestarter/`. Не удаляйте файл. `RUSTFLAGS` и `CARGO_ENCODED_RUSTFLAGS` заменяют его флаги: если вы задаёте одну из них для сборки под Windows, добавьте в неё `-C target-feature=+crt-static`.

## Что публикуется и куда

`publish-launcher` загружает эти файлы в `EQUIL_STORAGE` и подписывает манифест релиза в `launcher/current.json` (см. манифест релиза в спецификации). Виды артефактов:

| Вид | Платформы | Файл |
| --- | --- | --- |
| `launcher` | все шесть | `launcher` (`launcher.exe` на Windows) |
| `launcher_appimage` | linux `x86_64`, `arm64` | `launcher.AppImage` |
| `prestarter` | все шесть | `prestarter` (`prestarter.exe` на Windows) |
| `prestarter_appimage` | linux `x86_64`, `arm64` | `prestarter.AppImage` |

Всего 16 артефактов. Престартер игрока читает этот релиз, чтобы обновить себя и лаунчер.

## Загрузки для игроков

Новый игрок ставит проект через престартер. Файлы, которые нужно ему дать, лежат в артефакте workflow `prestarter-downloads` этого запуска. Разместите их на своём сайте; лаунчер их не ищет.

| Файл | Для чего |
| --- | --- |
| `prestarter-windows-x86_64.exe` | Windows |
| `prestarter-macos-arm64.app.zip`, `prestarter-macos-x86_64.app.zip` | macOS, как приложение (распаковать и открыть) |
| `prestarter-macos-arm64`, `prestarter-macos-x86_64` | macOS, голый бинарник |
| `prestarter-bsd-x86_64` | FreeBSD, голый бинарник |
| `prestarter-linux-x86_64.AppImage`, `prestarter-linux-arm64.AppImage` | Linux, как AppImage |
| `prestarter-linux-x86_64`, `prestarter-linux-arm64` | Linux, голый бинарник |

Имена следуют за `PRESTARTER_BIN`. Артефакты workflow не сохраняют бит исполнения, поэтому скажите игрокам на Linux, macOS и FreeBSD выполнить `chmod +x` для AppImage или голого бинарника. В `.app.zip` бит сохраняется.

## Публикация со своего сервера

Чтобы ключ подписи и ключи хранилища не попадали в CI, не задавайте `EQUIL_STORAGE`: тогда workflow только собирает. Каждый запуск всё равно загружает шесть артефактов `release-<os>-<arch>`, `prestarter-downloads` и `release-artifacts`. Ваш сервер публикует запуск, все задания которого прошли успешно:

1. Получает список артефактов запуска через API вашего хостинга (на GitHub `GET /repos/{owner}/{repo}/actions/runs/{run_id}/artifacts`) и скачивает их.
2. Распаковывает каждый артефакт в папку с его именем, все в одну директорию, так что в ней лежат `release-windows-x86_64/launcher.exe`, `release-artifacts/artifacts.txt` и так далее.
3. В этой директории запускает `equil-publisher publish-launcher` с `--build`, равным номеру запуска (`run_number` в API), и по одному `--artifact` на каждую строку `release-artifacts/artifacts.txt`. Программы встраивают номер запуска как `EQUIL_BUILD`, поэтому номер сборки должен быть именно им.

```sh
args=()
while IFS= read -r line; do
  args+=(--artifact "$line")
done < release-artifacts/artifacts.txt
equil-publisher publish-launcher --storage "$EQUIL_STORAGE" --build "$RUN_NUMBER" "${args[@]}"
```

Публикатору там нужен ключ подписи, в `EQUIL_SIGNING_KEY` или через `--key-file <файл>`, а для хранилища `s3://` ещё переменные `AWS_*`. Берите публикатор того `equilauncher`, с которым собран запуск. Каждая строка `artifacts.txt` имеет вид `KIND:OS:ARCH=FOLDER/FILE` и является значением одного `--artifact`; файлы названы по `LAUNCHER_BIN` и `PRESTARTER_BIN`. Артефакты workflow со временем удаляются (на GitHub через 90 дней, если в репозитории не задан другой срок), поэтому публикуйте вскоре после запуска.
