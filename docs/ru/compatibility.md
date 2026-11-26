# Матрица совместимости Minecraft

На этой странице перечислены записи Minecraft, которые должен запускать лаунчер, что каждой из них нужно от платформы, как собрать запись по установщику её загрузчика и как запустить её через dev harness. В лаунчере нет кода ни для одной версии Minecraft: запись это только `profile.toml` и файлы рядом с ним, поэтому матрица это набор профилей, которые автор собирает и проходит вручную. Каждый результат в последнем разделе остаётся `pending`, пока его никто не запустил.

English version: [Minecraft compatibility matrix](../en/compatibility.md).

## Записи

| Запись | Minecraft | Загрузчик | Java | LWJGL | Стиль запуска |
| --- | --- | --- | --- | --- | --- |
| `forge-1.7.10` | 1.7.10 | Forge 10.13.4.1614 | 8 | 2 | Class path. `net.minecraft.launchwrapper.Launch` с аргументом игры `--tweakClass cpw.mods.fml.common.launcher.FMLTweaker`. |
| `forge-1.7.10-lwjgl3` | 1.7.10 | Forge 10.13.4.1614 и замена LWJGL3, например lwjgl3ify | 21 | 3 | Главный класс и JVM-аргументы замены, которая сама запускает и Forge. |
| `forge-1.12.2` | 1.12.2 | Forge 14.23.5.2860 | 8 | 2 | Class path. `net.minecraft.launchwrapper.Launch` с аргументом игры `--tweakClass net.minecraftforge.fml.common.launcher.FMLTweaker`. |
| `vanilla-1.16.5` | 1.16.5 | нет | 8 | 3.2.2 | Class path. Главный класс клиента. |
| `forge-1.20.1` | 1.20.1 | Forge | 17 | 3 | Module path. `cpw.mods.bootstraplauncher.BootstrapLauncher`, с `module_path` и флагами модулей из установщика. |
| `fabric-1.20.1` | 1.20.1 | Fabric | 17 | 3 | Class path. `net.fabricmc.loader.impl.launch.knot.KnotClient`. |
| `neoforge-latest` | 26.3 | NeoForge | 25 | 3 | Module path. `BootstrapLauncher`, как в `forge-1.20.1`. |
| `fabric-latest` | 26.3 | Fabric | 25 | 3 | Class path. `KnotClient`, как в `fabric-1.20.1`. |

Java-среда записи это редакция `runtimes/java<N>` из её `profile.toml`, по одной папке на платформу, как описано в [спецификации репозитория](spec/repository.md). Шаблоны в `templates/client/` это отправная точка для `forge-1.7.10` (`classic`) и для ванильной записи новейшей версии (`latest`).

## Что считается пройденным

Запись проходит на платформе, когда выполнено всё это, в таком порядке:

1. Синхронизация завершилась: harness печатает `synced:` со счётчиками, профиль проверен.
2. Появилась строка готовности. Это строка вывода игры, которую печатает только запущенная игра. Хороший выбор для записей, которые её печатают: `Sound engine started`; harness принимает её через `--ready`.
3. Игра показала главное меню.
4. Открылся одиночный мир, и игрок ходит по нему.
5. Игра закрыта из своего меню, а harness печатает `game exited with Some(0)` и `session ok: true`.

Шаги 1 и 2 можно пройти без человека, шаги 3-5 нельзя. В таблицу результатов записывайте то, до чего дошёл запуск.

## Платформы

| Платформа | Что нужно записям |
| --- | --- |
| Windows, Linux, macOS на x86_64 | Ничего особого: нативные библиотеки каждой платформы лежат в `natives/<os>` и перечислены в секции `[[platforms]]`. |
| arm64 с LWJGL2 | У LWJGL2 нет нативных библиотек для arm64. `forge-1.7.10` и `forge-1.12.2` не могут использовать arm64 Java. На macOS arm64 положите x86_64 Java в `<java.dir>-macos-arm64` (для редакции `runtimes/java8` это `runtimes/java8-macos-arm64`); она работает под Rosetta 2, а секция macOS отдаёт x86_64-нативки обеим архитектурам. Или используйте замену на LWJGL3, то есть запись `forge-1.7.10-lwjgl3`. |
| macOS arm64 с LWJGL 3.2.2 | У LWJGL 3.2.2 нет нативных библиотек для macOS arm64, поэтому `vanilla-1.16.5` нужна x86_64 Java под Rosetta 2 в `<java.dir>-macos-arm64`, так же. |
| FreeBSD | Minecraft не поставляет нативные библиотеки для FreeBSD. Админ сам предоставляет нативки LWJGL и Java для `bsd-x86_64` и перечисляет их в секции `[[platforms]]` с `os = "bsd"`. |
| `-XstartOnFirstThread` | Только с LWJGL3, в секции `[[platforms]]` для macOS. С LWJGL2 игра зависает, поэтому у `forge-1.7.10` и `forge-1.12.2` его никогда нет. |

## Сборка записи

Собирайте запись по version JSON из установщика её загрузчика (Forge и NeoForge пишут его в `versions/<id>/<id>.json`, у Fabric он есть на мета-сервере) и по файлам, которые скачивает установщик.

1. Создайте папку профиля `<id>/` и папку клиента `<id>/client/`, скопируйте профиль ближайшего шаблона.
2. Скопируйте jar клиента в `<id>/client/`.
3. Скопируйте каждую библиотеку из `libraries` в `<id>/client/libraries/` по пути из её `downloads.artifact.path`. Библиотеки с записью `rules` для одной операционной системы идут в секцию `[[platforms]]` этой системы: в её `classpath` и `files`.
4. Запишите class path в порядке списка `libraries` из JSON, а jar клиента в конце. Порядок важен: запись не на своём месте может скрыть класс. Для записи с module path аргумент `-p` из JSON становится списком `module_path`, в том же порядке.
5. Распакуйте нативные библиотеки каждой платформы в `natives/<os>/`: классификаторы `natives` старого JSON, jar `natives-<os>` нового. Пропускайте `META-INF`. Задайте `natives_dir` и `files` в секции `[[platforms]]` этой платформы, как в шаблоне `classic`.
6. Скопируйте аргументы. `jvm_args` и `game_args` из JSON становятся списками профиля, а каждое имя Mojang заменяется нашим:

| Mojang | Наше |
| --- | --- |
| `${auth_player_name}` | `${username}` |
| `${auth_uuid}` | `${uuid}` |
| `${auth_access_token}` | `${access_token}` |
| `${game_directory}` | `${game_dir}` |
| `${assets_root}` | `${assets_dir}`, а для индекса с флагом `virtual` или `map_to_resources` `${game_assets}` |
| `${assets_index_name}` | `${asset_index}` |
| `${natives_directory}` | `${natives_dir}` |
| `${classpath}` | `${classpath}` |
| `${library_directory}` | `${game_dir}/libraries` |
| `${version_name}` | Версия обычным текстом, например `1.20.1` |
| `${classpath_separator}` | Не нужно: лаунчер сам соединяет записи |
| `${launcher_name}`, `${launcher_version}`, `${version_type}`, `${user_type}` | Обычный текст |

7. Добавьте `-Xmx${max_memory}M`, `-Djava.library.path=${natives_dir}` и `-cp ${classpath}` там, где такие же аргументы есть в JSON, и задайте `minecraft_version`, `strict` и `[java]` с редакцией записи.
8. Положите Java-среды в `runtimes/java<N>-<os>-<arch>/`.

## Запуск записи

Опубликуйте репозиторий, поднимите его и запустите harness на профиле записи. `--ready` это подстрока строки вывода игры, а `--ready-timeout-secs` считается от начала Play и включает синхронизацию. Harness останавливает игру на строке готовности и завершается с кодом 0, если получил её, 1 при ошибке, 2 если игра завершилась раньше и 3 по таймауту.

Запускайте команды из checkout equilauncher, а в `--repo` указывайте свой клиентский репозиторий. Подписывайте через `--key-file`, файл секретного ключа, созданный `keygen` (`cargo run -p equil-publisher -- keygen ./secret.key`), и задайте `PUBLIC_KEY` равным публичному ключу, который напечатал `keygen`.

```sh
cargo run -p equil-publisher -- publish --repo <client repo> --storage ./storage \
    --key-file ./secret.key
cargo run -p equil-publisher -- serve --memory --storage ./storage &
for profile in forge-1.7.10 forge-1.12.2 vanilla-1.16.5 forge-1.20.1; do
    cargo run -p equil-core --example dev_harness -- \
        --backend http://127.0.0.1:8080/ --data "./data/$profile" \
        --public-key "$PUBLIC_KEY" --profile "$profile" \
        --username Steve --password secret \
        --ready "Sound engine started" --ready-timeout-secs 900
    echo "$profile: exit $?"
done
```

В Windows тот же цикл выглядит так:

```powershell
foreach ($profile in 'forge-1.7.10', 'forge-1.12.2', 'vanilla-1.16.5', 'forge-1.20.1') {
    cargo run -p equil-core --example dev_harness -- `
        --backend http://127.0.0.1:8080/ --data ".\data\$profile" `
        --public-key $env:PUBLIC_KEY --profile $profile `
        --username Steve --password secret `
        --ready "Sound engine started" --ready-timeout-secs 900
    "${profile}: exit $LASTEXITCODE"
}
```

Не каждая версия печатает одну и ту же строку. Посмотрите вывод первого запуска без `--ready` и возьмите строку, которая идёт ближе к концу старта, например `Sound engine started` или строку экрана главного меню. Слишком ранняя строка заставит harness остановить игру, которая ещё не дошла до меню.

## Результаты

Каждая ячейка это самый дальний шаг из раздела [Что считается пройденным](#что-считается-пройденным), которого запись достигла на платформе, или `pending`, если её никто не запускал. Сюда попадают только запуски автора.

| Запись | windows-x86_64 | windows-arm64 | linux-x86_64 | linux-arm64 | macos-x86_64 | macos-arm64 | bsd-x86_64 | bsd-arm64 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `forge-1.7.10` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `forge-1.7.10-lwjgl3` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `forge-1.12.2` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `vanilla-1.16.5` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `forge-1.20.1` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `fabric-1.20.1` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `neoforge-latest` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |
| `fabric-latest` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` | `pending` |

