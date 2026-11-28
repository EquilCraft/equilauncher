# Написание плагина

Это руководство для разработчика лаунчера проекта. Оно показывает, как написать плагин, добавить его в лаунчер и проверить. Как собирать и выпускать сам лаунчер, описано в [launcher.md](launcher.md#сборки-и-релизы); API плагинов описан и в документации кода: выполните `cargo doc -p equilauncher --open` в репозитории вашего лаунчера.

English version: [Writing a plugin](../../en/guides/plugins.md).

## Что такое плагин

Плагин — это крейт на Rust, который компилируется внутрь лаунчера вашего проекта. Во время работы он не подгружается, поэтому отдельного файла плагина нет: плагин входит в сборку лаунчера, которую подписывает публикатор и устанавливает престартер.

Плагин реализует трейт `Plugin` крейта `equilauncher`. У каждого хука трейта есть реализация по умолчанию, которая ничего не делает, поэтому плагин реализует только нужные ему хуки. Трейт требует `Send + Sync + 'static`, так что плагин не хранит данных, которые нельзя разделять между потоками; для состояния берите `Mutex` или атомарные типы.

Плагин зависит только от `equilauncher`. Крейт заново экспортирует остальные крейты, которые нужны плагину:

| Путь | Что в нём |
| --- | --- |
| `equilauncher::equil_api` | Типы обмена API лаунчера, например `wire::ProfileInfo`. |
| `equilauncher::equil_core` | Безголовое ядро: аккаунты, игры, команда запуска. |
| `equilauncher::equil_format` | Форматы: профиль, манифест, хеши. |
| `equilauncher::equil_ui` | Экраны, модель окна и API плагинов. |
| `equilauncher::gpui` | Тулкит GPUI, который рисует окно. |

Если брать эти пути, а не собственную зависимость, версии всех крейтов совпадают с версиями лаунчера.

## Добавление плагина

Плагин — это крейт в каталоге `plugins/` репозитория вашего лаунчера, вашей копии `templates/launcher`. Рабочее пространство берёт каждый каталог `plugins/` как свой член. Новый плагин добавляется в три шага.

1. Создайте `plugins/shop/Cargo.toml`. Скопируйте файл из `plugins/example` и смените имя:

```toml
[package]
name = "shop-plugin"
version.workspace = true
edition.workspace = true
license.workspace = true
rust-version.workspace = true
publish.workspace = true

[dependencies]
equilauncher.workspace = true
```

2. Добавьте крейт в `[dependencies]` лаунчера в корневом `Cargo.toml`:

```toml
shop-plugin = { path = "plugins/shop" }
```

3. Напишите код в `plugins/shop/src/lib.rs` и добавьте один вызов `.plugin(..)` в `src/main.rs`:

```rust
// A release build on Windows is a GUI program: no console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

use equilauncher::Launcher;
use example_plugin::Example;
use shop_plugin::Shop;

fn main() -> ExitCode {
    Launcher::new(equilauncher::project!())
        .plugin(Example)
        .plugin(Shop)
        .run()
}
```

`Launcher::plugin` принимает любое значение, которое реализует `Plugin`. Хуки вызывают плагины в том порядке, в котором их добавили: здесь `Example` идёт раньше `Shop`. Для хука, который меняет данные, например `profiles`, второй плагин видит то, что оставил первый. Чтобы убрать плагин-пример, удалите его строку `.plugin(Example)`, его строку `use` и его запись в `[dependencies]`.

## Хуки

В трейте шесть хуков. Все они работают в потоке интерфейса, кроме `pre_launch`: он работает в рабочем потоке tokio.

| Хук | Поток | Когда вызывается | Что может менять |
| --- | --- | --- | --- |
| `start` | интерфейса | Один раз, когда приложение запустилось: шрифты, тема и строки заданы, окно открыто, прямо перед тем, как модель начнёт соединяться с бэкендом. | Модель, например первое уведомление или экран. |
| `login` | интерфейса | После того как вход завершён и аккаунт сохранён, до того как лаунчер начнёт пользоваться аккаунтом и спросит его серверы. | Модель. |
| `profiles` | интерфейса | Каждый раз, когда бэкенд присылает серверы аккаунта: при смене аккаунта и при перезагрузке. Вызывается до того, как список сохранён и из него выбран сервер. | Список: убрать, добавить или переставить записи. |
| `pre_launch` | рабочий поток tokio | После того как команда игры собрана и до запуска игры. | Аргументы и окружение команды. |
| `game_ended` | интерфейса | Один раз на каждую завершившуюся игру, до того как лаунчер покажет собственный итог. Игра завершилась любым способом, либо её запуск (Play) сорвался или был отменён. | Модель. |
| `screen` | интерфейса | При каждой отрисовке окна. | Ничего: возвращает элемент для отрисовки. |

Вот весь трейт целиком. Плагин копирует сигнатуры как есть:

```rust
use equilauncher::Plugin;
use equilauncher::equil_api::wire::ProfileInfo;
use equilauncher::equil_core::accounts::{AccountInfo, ActiveAccount};
use equilauncher::equil_core::games::{GameEnd, GameKey};
use equilauncher::equil_core::hooks::LaunchInfo;
use equilauncher::equil_core::launch::CommandSpec;
use equilauncher::equil_ui::app::{LauncherModel, Route};
use equilauncher::gpui::{AnyElement, App, Context, Entity, Window};

pub struct Skeleton;

impl Plugin for Skeleton {
    fn start(&self, _model: &mut LauncherModel, _cx: &mut Context<LauncherModel>) {}

    fn login(
        &self,
        _account: &ActiveAccount,
        _model: &mut LauncherModel,
        _cx: &mut Context<LauncherModel>,
    ) {
    }

    fn profiles(&self, _account: &AccountInfo, _profiles: &mut Vec<ProfileInfo>) {}

    fn pre_launch(&self, _info: &LaunchInfo<'_>, _command: &mut CommandSpec) {}

    fn game_ended(
        &self,
        _key: &GameKey,
        _end: &GameEnd,
        _model: &mut LauncherModel,
        _cx: &mut Context<LauncherModel>,
    ) {
    }

    fn screen(
        &self,
        _route: &Route,
        _model: &Entity<LauncherModel>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        None
    }
}
```

Хуки `start`, `login` и `game_ended` получают модель окна `LauncherModel` и контекст модели. У модели есть публичные методы, например `push_notice` (баннер на главном экране) и `set_route` (другой экран).

### Долгая работа

Хук, который работает в потоке интерфейса, должен возвращаться быстро: пока он идёт, окно не перерисовывается. Работа, которая занимает время, — чтение файла, вызов сети, ожидание — запускается отдельной задачей, а не выполняется в хуке. `cx.spawn` запускает задачу в потоке интерфейса, которая может ждать, а `cx.background_spawn` выполняет блокирующую часть в фоновом потоке. К модели задача возвращается через слабую ссылку, которую получает:

```rust
use equilauncher::Plugin;
use equilauncher::equil_core::accounts::ActiveAccount;
use equilauncher::equil_ui::app::LauncherModel;
use equilauncher::equil_ui::components::NoteKind;
use equilauncher::gpui::{AppContext, Context};

pub struct Warmup;

impl Plugin for Warmup {
    fn login(
        &self,
        account: &ActiveAccount,
        _model: &mut LauncherModel,
        cx: &mut Context<LauncherModel>,
    ) {
        let name = account.info().username.clone();
        cx.spawn(async move |this, cx| {
            let count = cx
                .background_spawn(async move { count_history(&name) })
                .await;
            this.update(cx, |model, cx| {
                let text = format!("{count} entries in your history");
                model.push_notice(NoteKind::Info, text, None, cx);
            })
            .ok();
        })
        .detach();
    }
}

fn count_history(name: &str) -> usize {
    name.len()
}
```

Вызов `update` завершается ошибкой, когда модели уже нет: так бывает при выходе из лаунчера; пример намеренно её игнорирует.

С `pre_launch` иначе: он работает в рабочем потоке tokio запуска, а не в потоке интерфейса. Он может ненадолго блокироваться, но не должен трогать интерфейс, а игра не стартует, пока не вернутся все плагины.

## Серверы

Хук `profiles` получает серверы аккаунта в том виде, в каком их перечислил бэкенд. Плагин может убрать, добавить или переставить записи. Список — это `Vec<ProfileInfo>`; его поля описаны в схеме `ProfileInfo` в [openapi.yaml](../../openapi.yaml). У сервера, который добавляет плагин, должен быть `manifest_url`, который лаунчер сможет открыть: манифест выбранного сервера лаунчер читает как любой другой (см. [устройство хранилища](../spec/storage.md)).

Плагин, который закрепляет сервер `main` в начале списка:

```rust
use equilauncher::Plugin;
use equilauncher::equil_api::wire::ProfileInfo;
use equilauncher::equil_core::accounts::AccountInfo;

pub struct Pinned;

impl Plugin for Pinned {
    fn profiles(&self, _account: &AccountInfo, profiles: &mut Vec<ProfileInfo>) {
        pin_first(profiles, "main");
    }
}

fn pin_first(profiles: &mut [ProfileInfo], id: &str) {
    profiles.sort_by_key(|profile| profile.id != id);
}
```

Сортировка устойчивая, поэтому остальные серверы сохраняют свой порядок. Хук вызывается для каждого списка, в том числе для другого аккаунта, поэтому он не должен зависеть от предыдущего вызова.

## Экраны

Окно показывает один экран за раз. Экран выбирает значение `Route`, которое хранит модель:

| Route | Экран |
| --- | --- |
| `Route::Starting` | Заставка, пока опрашивается бэкенд. |
| `Route::DemoSetup` | Демо-сборка спрашивает адрес бэкенда. |
| `Route::Login(..)` | Вход. |
| `Route::StartFailed(..)` | Лаунчер не смог запуститься. |
| `Route::Main` | Главный экран. |
| `Route::Logs` | Просмотр журналов. |
| `Route::Plugin(name)` | Экран плагина, названный самим плагином. |

При каждой отрисовке окна лаунчер по порядку просит плагины нарисовать экран текущего маршрута через хук `screen`. Побеждает первый плагин, который вернул `Some`; остальных не спрашивают. Если все плагины вернули `None`, лаунчер рисует собственный экран. Так плагин может заменить встроенный экран, например вход, вернув элемент для `Route::Login(..)`, и может добавить собственный экран под выбранным именем.

`Route::Plugin(name)`, который не рисует ни один плагин, показывает главный экран. Элемент плагина занимает всё окно, поэтому плагин сам раскладывает всё внутри него; позади него цвет фона и текста темы лаунчера. Диалоги лаунчера рисуются поверх любого экрана.

Чтобы открыть экран плагина, вызовите `LauncherModel::set_route` из хука или из обработчика экрана. Вызов заодно закрывает наложения. Чтобы вернуться, задайте `Route::Main`.

Плагин ниже открывает экран `crash`, когда игра закрылась с ошибкой, и рисует его. Щелчок по экрану возвращает на главный экран:

```rust
use equilauncher::Plugin;
use equilauncher::equil_core::games::{GameEnd, GameKey};
use equilauncher::equil_ui::app::{LauncherModel, Route};
use equilauncher::equil_ui::plugin::is_crash;
use equilauncher::gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Styled, Window, div,
};

pub struct CrashScreen;

impl Plugin for CrashScreen {
    fn game_ended(
        &self,
        _key: &GameKey,
        end: &GameEnd,
        model: &mut LauncherModel,
        cx: &mut Context<LauncherModel>,
    ) {
        if is_crash(end) {
            model.set_route(Route::Plugin("crash".into()), cx);
        }
    }

    fn screen(
        &self,
        route: &Route,
        model: &Entity<LauncherModel>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        match route {
            Route::Plugin(name) if name == "crash" => {
                let model = model.clone();
                Some(
                    div()
                        .id("crash-screen")
                        .size_full()
                        .p_4()
                        .child("The game crashed. Click to go back.")
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            model.update(cx, |model, cx| model.set_route(Route::Main, cx));
                        })
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }
}
```

Элемент строится на `gpui`, который лаунчер заново экспортирует. Хук получает `Window` и `App` для построения элемента и `Entity<LauncherModel>`, чтобы читать модель или обновлять её из обработчика. Экран плагина рисуется при каждой отрисовке, поэтому он строит элемент быстро и ничего не запускает.

## Запуск

Хук `pre_launch` получает два значения.

`LaunchInfo` говорит, что вот-вот запустится. Он только для чтения:

| Поле | Значение |
| --- | --- |
| `profile_id` | Идентификатор сервера, который запускается. |
| `account` | `AccountInfo` аккаунта, который играет: его UUID, имя и URL скина. |
| `manifest` | Манифест профиля, с которым стартует игра, см. [манифест](../spec/manifest.md). |
| `game_dir` | Каталог клиента, из которого работает игра. Если запуск использует альт-копию, это каталог копии. |

`CommandSpec` — это процесс, который нужно запустить. Плагин может менять такие поля:

| Поле | Значение |
| --- | --- |
| `args` | Аргументы программы в таком порядке: JVM-аргументы профиля, JVM-аргумент аутентификации, главный класс, аргументы игры. Подстановки уже выполнены. |
| `env` | Переменные, которые нужно задать в окружении игры. Сначала пусто; плагин добавляет пары из имени и значения. |

Лаунчер сначала убирает из окружения игры переменные игрока `JAVA_TOOL_OPTIONS`, `JDK_JAVA_OPTIONS` и `_JAVA_OPTIONS`, а потом применяет `env`, поэтому переменная из `env` с таким именем остаётся. Поля `program` и `cwd` тоже публичные, но их задаёт профиль: меняйте их, только если знаете зачем.

Команда содержит игровой токен — это секрет. `Debug` у `CommandSpec` скрывает его: он заменяет токен в аргументах на `***` и печатает только имена переменных. Плагин никогда не пишет токен, аргументы или значения `env` в журнал, файл или сеть никаким другим способом и не копирует их из команды.

Плагин ниже добавляет JVM-аргумент в начало аргументов и одну переменную. Код, который меняет команду, — функция над `args` и `env`, поэтому тест вызывает её без `CommandSpec`:

```rust
use equilauncher::Plugin;
use equilauncher::equil_core::hooks::LaunchInfo;
use equilauncher::equil_core::launch::CommandSpec;

pub struct Marker;

impl Plugin for Marker {
    fn pre_launch(&self, info: &LaunchInfo<'_>, command: &mut CommandSpec) {
        mark(info.profile_id, &mut command.args, &mut command.env);
    }
}

fn mark(profile_id: &str, args: &mut Vec<String>, env: &mut Vec<(String, String)>) {
    args.insert(0, format!("-Dproject.profile={profile_id}"));
    env.push(("PROJECT_PROFILE".to_owned(), profile_id.to_owned()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_adds_one_argument_first_and_one_variable() {
        let mut args = vec![
            "-Xmx2048M".to_owned(),
            "net.minecraft.client.main.Main".to_owned(),
        ];
        let mut env = Vec::new();
        mark("main", &mut args, &mut env);
        assert_eq!(args.len(), 3);
        assert_eq!(args[0], "-Dproject.profile=main");
        assert_eq!(env, [("PROJECT_PROFILE".to_owned(), "main".to_owned())]);
    }
}
```

JVM-аргумент идёт до главного класса, а JVM-аргументы профиля стоят первыми, поэтому вставка по индексу 0 оставляет аргумент среди них. Плагин не ищет аргументы, специфичные для Minecraft: единственный источник команды — профиль, а плагин лишь дополняет её.

### Конец игры

Хук `game_ended` получает `GameKey` и `GameEnd` завершившейся игры. Ключ называет игру: `profile_id` — сервер, `account` — UUID аккаунта, который играл. У `GameEnd` три варианта:

| Вариант | Значение |
| --- | --- |
| `GameEnd::Exited(exit)` | Игра запустилась и завершилась. `exit.code` — код выхода, или `None`, если игру убил сигнал. `exit.stopped` равно `true`, когда игрок остановил игру. `exit.tampered` хранит путь, если лаунчер убил игру, потому что изменился защищённый файл. `exit.session_ok` равно `false`, если игровую сессию не удалось продлить или отозвать. |
| `GameEnd::Cancelled` | Игрок отменил запуск до старта игры. |
| `GameEnd::Failed(error)` | Play сорвался до игры или вокруг неё. |

`equilauncher::equil_ui::plugin::is_crash(end)` говорит, закрылась ли игра с ошибкой. Для чистого выхода, остановки игроком, убийства лаунчером из-за изменённого файла, отмены и сорвавшегося Play он равен `false`, то есть отделяет падение игры от всего остального. Пользуйтесь им и не сравнивайте коды выхода сами.

## Плагин-пример

В шаблоне лаунчера есть плагин-пример `templates/launcher/plugins/example`. Это готовая основа для собственного плагина. Вот его код без комментариев файла:

```rust
use equilauncher::Plugin;
use equilauncher::equil_api::wire::ProfileInfo;
use equilauncher::equil_core::accounts::{AccountInfo, ActiveAccount};
use equilauncher::equil_core::games::{GameEnd, GameKey};
use equilauncher::equil_ui::app::LauncherModel;
use equilauncher::equil_ui::components::NoteKind;
use equilauncher::equil_ui::plugin::is_crash;
use equilauncher::gpui::Context;

pub struct Example;

impl Plugin for Example {
    fn login(
        &self,
        account: &ActiveAccount,
        model: &mut LauncherModel,
        cx: &mut Context<LauncherModel>,
    ) {
        let text = format!("Welcome, {}!", account.info().username);
        model.push_notice(NoteKind::Info, text, None, cx);
    }

    fn profiles(&self, _account: &AccountInfo, profiles: &mut Vec<ProfileInfo>) {
        sort_by_name(profiles);
    }

    fn game_ended(
        &self,
        key: &GameKey,
        end: &GameEnd,
        model: &mut LauncherModel,
        cx: &mut Context<LauncherModel>,
    ) {
        if is_crash(end) {
            let text = format!("The game \"{}\" crashed.", key.profile_id);
            model.push_notice(NoteKind::Warning, text, None, cx);
        }
    }
}

fn sort_by_name(profiles: &mut [ProfileInfo]) {
    profiles.sort_by_cached_key(|profile| profile.name.to_lowercase());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, name: &str) -> ProfileInfo {
        ProfileInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            description: None,
            version: None,
            test: false,
            maintenance: false,
            maintenance_message: None,
            manifest_url: "https://example.org/".parse().unwrap(),
        }
    }

    #[test]
    fn profiles_are_sorted_by_name_ignoring_case() {
        let mut profiles = vec![
            profile("c", "classic"),
            profile("a", "Arena"),
            profile("b", "Boss rush"),
            profile("a2", "arena"),
        ];
        sort_by_name(&mut profiles);
        let ids: Vec<_> = profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["a", "a2", "b", "c"]);
    }
}
```

Части по порядку:

- **Импорты.** Всё берётся из `equilauncher`: трейт `Plugin` из корня, остальные крейты через их реэкспорт. У плагина нет собственных зависимостей.
- **`login`.** После входа показывает на главном экране информационный баннер с именем игрока. `account.info()` даёт `AccountInfo` активного аккаунта; `push_notice` принимает вид баннера, его текст, необязательное действие и контекст.
- **`profiles`.** Сортирует серверы по имени. Работа сделана в функции `sort_by_name`, которая принимает срез серверов и больше ничего, поэтому для теста окно не нужно. `sort_by_cached_key` устойчива: серверы с равными именами сохраняют порядок бэкенда. Сравнение не учитывает регистр.
- **`game_ended`.** Когда `is_crash` говорит, что игра закрылась с ошибкой, показывает баннер-предупреждение с идентификатором сервера. Чистый выход, остановка игроком и отмена ничего не показывают.
- **Тест.** Строит четыре сервера через `profile`, сортирует их и проверяет порядок идентификаторов. Лаунчер он не запускает.

Пример реализует три хука из шести; остальные остаются со значениями по умолчанию.

## Что ядро делает независимо от плагина

Плагин меняет вид лаунчера и способ запуска игры. Он не меняет того, что проверяет ядро, и хука для этого у него нет:

- Перед запуском игры ядро проверяет файлы выбранного сервера. Строгий файл проверяется по полному хешу, а файлы под строгим путём, которых нет в манифесте, удаляются. Файл другого вида проверяется только на наличие. Файлы Java всегда строгие. Хук плагина не может пропустить, сократить или заменить эту проверку: хуки `login`, `profiles` и `start` выполняются до неё и не дают к ней доступа, а `pre_launch` выполняется после неё.
- Пока игра идёт, ядро следит за строгими путями и каталогом Java. Когда что-то из этого меняется, лаунчер убивает игру. Тогда игра завершается как `GameEnd::Exited` с `tampered`, равным пути, а `is_crash` равен `false`. Плагин, который пишет файл под строгим путём, пока идёт игра, заставляет лаунчер остановить эту игру; держите файлы плагина вне строгих путей профилей.
- Лаунчер читает манифест только после проверки его подписи ключами, вкомпилированными в лаунчер, и проверяет по нему BLAKE3-хеш каждого файла. `manifest`, который получает `pre_launch`, эту проверку прошёл. См. [манифест](../spec/manifest.md) и [соглашения](../spec/conventions.md).
- Строгие пути и папки, общие для альт-копии, берутся из профиля, см. [файл профиля](../spec/profile.md#строгие-пути-и-связанные-папки). Плагин их не меняет.

Плагин — это код сборки лаунчера, а сборку подписывают ваши ключи: доверие игрока относится ко всей сборке, плагины включены. Пишите плагин так же, как любой код, который работает на машинах ваших игроков.

## Проверка

Проверяйте плагин без окна: вынесите логику хука в обычную функцию и тестируйте её.

- Для `profiles` пишите функцию над `&mut [ProfileInfo]` или `&mut Vec<ProfileInfo>`, как это делают `sort_by_name` и `pin_first` выше, а значения `ProfileInfo` собирайте в тесте вручную. Тесту не нужны ни сеть, ни модель.
- Для `pre_launch` пишите функцию над `args` и `env`, как это делает `mark` выше. Тест не может собрать `CommandSpec` напрямую, потому что игровой токен лежит в нём в закрытом поле, поэтому функция принимает те части, которые плагин вправе менять.
- Хукам, которые принимают модель или контекст, — `login`, `game_ended` и `screen` — нужно работающее приложение GPUI. Держите решения в функциях, как это делает пример с `is_crash` и `sort_by_name`, а хук пусть только вызывает их.

Тесты плагина запускаются вместе с тестами рабочего пространства:

```sh
cargo test -p shop-plugin
```

У шаблона есть собственная проверка. Из корня репозитория equilauncher `sh templates/check.sh` копирует шаблон лаунчера во временный каталог, подключает репозиторий как его сабмодуль `equilauncher/` и запускает `cargo fmt --check`, `cargo clippy -- -D warnings` и `cargo test` для шаблона и для его престартера. Она проверяет и плагин-пример, поэтому запускайте её после изменения API плагинов. Полный API каждого типа из этого руководства есть в документации кода: `cargo doc -p equilauncher --open`.
