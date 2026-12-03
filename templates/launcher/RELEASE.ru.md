# Выпуск лаунчера

Каждый пуш в `main` (и каждый ручной запуск, `workflow_dispatch`) собирает лаунчер и престартер для всех целей, упаковывает их, подписывает, если заданы секреты подписи, и публикует релиз в ваше хранилище командой `equil-publisher publish-launcher`. Workflow: `.github/workflows/release.yml` для GitHub и `.gitea/workflows/release.yml` для Gitea. Задания и шаги у них одинаковые, различаются версии действий `actions/*`, один дополнительный шаг только для Gitea, «Install rustup», который устанавливает rustup, если его нет в образе раннера, и способ сборки под FreeBSD (см. ниже).

Вместо workflow все шесть платформ может собрать кросс-компиляцией один ваш Linux-сервер: см. [Сборка на сервере](#сборка-на-сервере).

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

На GitHub `build-freebsd` (отображается как `build (bsd-x86_64)`) работает на `ubuntu-latest` и собирает внутри виртуальной машины FreeBSD 14.3 через `vmactions/freebsd-vm`. Он ставит системные библиотеки через `pkg`, а rustup его установщиком, собирает обе программы командой `cargo build --release` для хостовой цели и загружает `release-bsd-x86_64`. Ничего не упаковывается: FreeBSD получает голые бинарники. В Gitea такого действия нет, поэтому то же задание выполняется на вашем раннере с меткой `freebsd`.

Каждый запуск `build` делает следующее:

1. Клонирует репозиторий вместе с подмодулями (`equilauncher/`) и ставит тулчейн из `rust-toolchain.toml`.
2. Собирает лаунчер (`cargo build --release --target <цель>`) и престартер (то же, с `--manifest-path prestarter/Cargo.toml`).
3. На Linux упаковывает обе программы в AppImage (`launcher.AppImage`, `prestarter.AppImage`) через `linuxdeploy`, который кладёт в них несистемные библиотеки. Иконка: `branding/tray.png`.
4. На macOS кладёт престартер в `prestarter.app` (`Contents/MacOS` и `Info.plist`) и упаковывает его в `prestarter.app.zip`.
5. Подписывает, как описано ниже, только те шаги, для которых заданы секреты.
6. На macOS проверяет подписи: `codesign --verify --strict --verbose=2` для лаунчера и престартера в `dist/`. Сборка `arm64` проверяется всегда, потому что бинарник arm64 не запустится без подписи; сборка `x86_64` только если она подписана.
7. Загружает файлы как артефакт workflow `release-<os>-<arch>`.

Задание `publish` ждёт все задания `build` и `build-freebsd`, работает на `ubuntu-22.04`, ставит `equil-publisher` из `equilauncher/crates/equil-publisher`, скачивает артефакты `release-*` и один раз вызывает `publish-launcher`: `--build` равен номеру запуска, на каждый файл по одному `--artifact KIND:OS:ARCH=PATH`. Затем загружает артефакт `prestarter-downloads`.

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
- Linux и FreeBSD: ничего не подписывается. Доверие к лаунчеру держится на подписанном манифесте релиза.

Что подпись даёт игроку:

- Лаунчер, который престартер устанавливает и обновляет, скачивает не браузер, поэтому у него нет Mark-of-the-Web (Windows) и атрибута карантина (macOS). SmartScreen и Gatekeeper проверяют только престартер, который игрок скачал. Подпишите хотя бы престартер; подписывать и лаунчер всё равно желательно.
- Windows 11 с Smart App Control проверяет каждую запускаемую программу, лаунчер тоже, и блокирует неподписанную или неизвестную. Подпишите обе.
- Бинарники macOS arm64 не запускаются без подписи. Компоновщик добавляет ad-hoc подпись; её достаточно, чтобы запустить лаунчер, который устанавливает престартер, но не чтобы престартер прошёл Gatekeeper. Workflow при каждом запуске проверяет подписи бинарников arm64, так что отсутствующая подпись роняет сборку, а не запуск у игрока.

Не коммитьте секреты. Workflow берёт каждый из них только из хранилища секретов.

## Метки раннеров

GitHub предоставляет все метки из таблицы. Для Gitea зарегистрируйте раннеры (`act_runner`) с метками `ubuntu-22.04`, `ubuntu-22.04-arm`, `windows-latest`, `macos-latest` и `freebsd`. Раннеры Windows, macOS и FreeBSD должны работать на хосте (не в контейнере). Раннеру Windows всегда нужны Git Bash и MSVC Build Tools с Windows SDK: они нужны, чтобы собрать `x86_64-pc-windows-msvc`, а не только для signtool при подписи. Раннеру macOS нужны Xcode или его инструменты командной строки (`xcode-select --install`). Задания Gitea устанавливают rustup, если его нет в образе раннера. Gitea должна поддерживать версию 4 действий для артефактов, которую использует её workflow.

Раннер `freebsd`: машина x86_64 с FreeBSD (проверенный релиз 14.3), на которой `act_runner` работает в режиме host. Всё нужное для сборки ставится через `pkg`:

```sh
pkg install -y alsa-lib bash cmake curl fontconfig freetype2 git glib libX11 libxcb libxkbcommon pkgconf vulkan-loader wayland zstd
```

Для JavaScript-действий (`actions/checkout`, `actions/upload-artifact`) на раннере нужен `node`, поставьте и его (`pkg install -y node`). Rustup устанавливается workflow, если его нет.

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

## Сборка на сервере

`server/setup.sh` один раз готовит сервер x86_64 с Arch Linux, а `server/build.sh` затем собирает на нём лаунчер и престартер для всех шести платформ: без машин с Windows, macOS или FreeBSD и без облачных раннеров. Файлы тех же видов, что у workflow, и сборка печатает для них команду `publish-launcher`. Сама она ничего не подписывает и не публикует.

| Платформа | Как собирается |
| --- | --- |
| `linux`/`x86_64`, `linux`/`arm64` | `cargo zigbuild`: zig компилирует код на C и линкует с символами glibc 2.17, так что программы работают с любой glibc начиная с 2.17 (см. [Библиотеки Linux](#библиотеки-linux)). AppImage собирает `appimagetool` с runtime типа 2. |
| `windows`/`x86_64` | `cargo xwin` (clang-cl, lld-link, а также MSVC CRT и Windows SDK, которые он скачивает у Microsoft). Шейдеры GPUI берутся уже скомпилированными из `equilauncher/cross/gpui-windows`. |
| `bsd`/`x86_64` | clang и lld с `base.txz` FreeBSD 14.4 и пакетами `pkg` нужных библиотек. |
| `macos`/`arm64`, `macos`/`x86_64` | osxcross (вариант LLVM, с `ld64.lld`) и SDK Apple, который даёте вы. Линкер ставит ad-hoc-подпись, без которой arm64 не запускается. Лаунчер компилирует свои шейдеры Metal при запуске (в любой своей сборке, не только в этой), потому что инструмент `metal` из Xcode не работает в Linux. |

Каждая загрузка при установке проверяется: пакеты Arch Linux силами `pacman`, пакеты Arch Linux ARM по подписям их ключа сборки, отпечаток которого закреплён в `setup.sh`, пакеты FreeBSD по их подписанному каталогу, rustup по опубликованному хешу, крейты силами Cargo, osxcross по закреплённому коммиту, остальное (в том числе zig) по SHA-256 из `setup.sh`.

### Подготовка

От root, с пользователем для сборки (`BUILD_USER`, по умолчанию `launcher`) и каталогом для тулчейнов, sysroot и сборок (`BUILD_ROOT`, по умолчанию `/srv/launcher-build`):

```sh
useradd --create-home --user-group launcher
install -d -o launcher -g launcher /srv/launcher-build /srv/launcher-build/src
su - launcher -c 'git clone --recurse-submodules <your repository> /srv/launcher-build/src/launcher'
BUILD_ROOT=/srv/launcher-build /srv/launcher-build/src/launcher/server/setup.sh
```

`setup.sh` выполняет от root код из клона пользователя сборки, поэтому сначала прочитайте его. Его можно запускать повторно; запустите его снова после обновления файла и после того, как положите SDK macOS. Он:

- ставит нужные системные пакеты через `pacman` (clang, lld, llvm, git, curl, python, libarchive, gnupg, qemu-user-static, wine, libxcb, libxkbcommon, libxkbcommon-x11, cmake и инструменты сборки osxcross) и не даёт Wine зарегистрироваться для всех исполняемых файлов Windows: `/etc/binfmt.d/wine.conf` маскирует регистрацию из пакета, а сборки вызывают `wine` по имени;
- ставит rustup в `BUILD_ROOT` для пользователя сборки, тулчейн из `rust-toolchain.toml`, `cargo-xwin`, `cargo-zigbuild`, zig и `rcodesign`;
- кладёт библиотеки и sysroot FreeBSD в `BUILD_ROOT/sysroots`, скачивает `appimagetool` и runtime AppImage и забирает osxcross;
- собирает osxcross, если в `BUILD_ROOT/sdk` есть SDK;
- ставит `/usr/local/sbin/launcher-build`, команду запуска сборки.

Чтобы изменить ограничения сборки, задайте для `setup.sh` `BUILD_CPUS` и `BUILD_MEMORY` (ГиБ): по умолчанию половина процессоров и четверть памяти.

### SDK macOS

SDK можно взять только у Apple, с Apple ID, и по лицензии Xcode: прочитайте [её условия](https://www.apple.com/legal/sla/docs/xcode.pdf), прежде чем использовать его не на Mac. Пока SDK нет, сборка пропускает macOS и пишет об этом.

1. Войдите на [developer.apple.com/download/all](https://developer.apple.com/download/all/) и скачайте «Command Line Tools for Xcode» (`.dmg`) или Xcode (`.xip`).
2. Скопируйте файл на сервер в `BUILD_ROOT/sdk/`.
3. Снова запустите `setup.sh`. Он упакует SDK средствами osxcross (`tools/gen_sdk_package_tools_dmg.sh` или `tools/gen_sdk_package_pbzx.sh`) в `MacOSX<version>.sdk.tar.xz` и соберёт с ним osxcross.

На Mac такой же `MacOSX<version>.sdk.tar.xz` делает `tools/gen_sdk_package.sh` из osxcross; тогда положите в `BUILD_ROOT/sdk/` этот файл.

### Сборка

Обновите клон от пользователя сборки, затем запустите сборку от root:

```sh
su - launcher -c 'git -C /srv/launcher-build/src/launcher pull --recurse-submodules'
launcher-build
```

`launcher-build` запускает `server/build.sh` от пользователя сборки в systemd-юните `launcher-build` с самым низким приоритетом процессора и ввода-вывода и в пределах ограничений процессора и памяти, так что сервисы сервера всегда идут первыми. Вывод показывается и сохраняется в `build.log`. Одновременно идёт одна сборка; остановить её можно командой `systemctl stop launcher-build`.

| Параметр | Значение |
| --- | --- |
| `--only linux-x86_64,windows-x86_64` | Собирает только эти платформы. Имена: `linux-x86_64`, `linux-arm64`, `windows-x86_64`, `bsd-x86_64`, `macos-arm64` и `macos-x86_64`. |
| `--build N` | Номер сборки, `EQUIL_BUILD`. По умолчанию это последний номер плюс один, он хранится в `BUILD_ROOT/build-number`; заданный номер должен быть больше последнего. Если раньше вы публиковали из workflow, дайте первой сборке номер больше их последнего номера запуска. |

`LAUNCHER_BIN`, `PRESTARTER_BIN` и `BUNDLE_ID` заданы в начале `server/build.sh`, как и в workflow. Меняйте их в обоих местах.

Каждая сборка попадает в `BUILD_ROOT/builds/<N>/`:

| Путь | Содержимое |
| --- | --- |
| `release-<os>-<arch>/` | Файлы платформы, названные как в артефактах workflow. |
| `downloads/` | Файлы для скачивания игроками, названные как в разделе [Загрузки для игроков](#загрузки-для-игроков). |
| `publish.sh` | Команда `publish-launcher` с `--artifact` для каждого файла. Сам он не запускается. |
| `equil-publisher` | Публикатор того же `equilauncher`, его вызывает `publish.sh`. |
| `BUILD-INFO`, `SHA256SUMS`, `build.log` | Коммиты и тулчейн, собранные, пропущенные и упавшие платформы, хеши файлов и вывод сборки. |

Прежде чем платформа считается собранной, сборка проверяет её программы. Программам для Linux не должно быть нужно ничего, кроме glibc и трёх библиотек из раздела [Библиотеки Linux](#библиотеки-linux), и ни одного символа glibc новее 2.17; они должны загружаться со всеми разрешёнными символами, а лаунчер должен запуститься и завершиться из-за того, что престартер не установлен (`x86_64` с библиотеками сервера, через свой AppImage; `arm64` через `qemu-aarch64-static` с библиотеками Arch Linux ARM). Лаунчер для Windows должен сделать то же под Wine. Подписи macOS должны проходить проверку `rcodesign`.

Чтобы опубликовать сборку, задайте `EQUIL_STORAGE` и `EQUIL_SIGNING_KEY`, как для workflow (см. [Секреты и переменные](#секреты-и-переменные)), и переменные `AWS_*` для хранилища `s3://`, и запустите `sh BUILD_ROOT/builds/<N>/publish.sh`; аргументы `publish.sh` передаются публикатору, так что вместо `EQUIL_SIGNING_KEY` можно указать `--key-file <file>`. Ключ подписи нужен только этой команде: не оставляйте его на сервере. Релиз без части платформ оставляет их игроков без этого обновления; сборка предупреждает об этом.

Серверная сборка не подписывает ничего, кроме ad-hoc-подписей macOS. Чтобы получить подписанные файлы Windows и macOS, подпишите файлы сборки перед публикацией или используйте workflow.

### Библиотеки Linux

Лаунчеру для Linux нужны glibc 2.17 или новее и три библиотеки системы: `libxcb.so.1`, `libxkbcommon.so.0` и `libxkbcommon-x11.so.0`. Остальные, например Wayland, X11, Vulkan и fontconfig, он открывает только при работе. Престартеру нужна только glibc. glibc 2.17 — самая старая версия, которую поддерживает Rust, поэтому и самая старая, на которую могут быть рассчитаны программы.

Сборка линкует эти три библиотеки по soname: для `x86_64` с копиями из пакетов Arch Linux на сервере, для `arm64` с пакетами Arch Linux ARM. Программа, слинкованная так, записывает только soname, например `libxkbcommon.so.0`, а библиотека сохраняет soname, пока сохраняет ABI, так что подходит любой более поздний выпуск. То, что лаунчеру от них нужно, старое:

- libxkbcommon и libxkbcommon-x11 версионируют свои символы, и лаунчеру нужна только `V_0.5.0`, то есть выпуск 0.5.0 (2014) или новее; сборка печатает самую новую версию символов, которая нужна программе от каждой библиотеки;
- у libxcb нет версий символов; самая новая функция, которую вызывает лаунчер, `xcb_send_request_with_fds64`, появилась в выпуске 1.12 (2016).

Поэтому лаунчер работает, например, на Debian 9, Ubuntu 18.04, RHEL 8 и всём, что новее, то есть на любом рабочем столе поддерживаемого дистрибутива. Библиотеки собраны под более новую glibc Arch; при линковке то, что нужно им самим, остаётся копиям из системы (`--allow-shlib-undefined`), а все символы программ проверяются. Никакие другие библиотеки сервера в программы не попадают, и в AppImage библиотек нет: копиям из Arch была бы нужна glibc Arch.

Workflow выпуска собирают на Ubuntu 22.04, поэтому их программам нужна её glibc 2.35, а их AppImage несут `libxkbcommon` и `libxkbcommon-x11`. Программы серверной сборки работают и на более старых системах.

### Шейдеры Windows

GPUI компилирует свои шейдеры для Windows программой `fxc.exe`, которая работает только в Windows, поэтому серверная сборка передаёт GPUI файл `equilauncher/cross/gpui-windows/shaders_bytes.rs`, сделанный из тех же исходников шейдеров программой `fxc.exe` от Microsoft под Wine. Сборка для Windows останавливается, если файл сделан не из тех исходников, что у используемого GPUI; выпуск `equilauncher` приносит подходящий файл.
