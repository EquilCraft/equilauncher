# Writing a plugin

This guide is for a developer of a project launcher. It shows how to write a plugin, add it to the launcher, and test it. The launcher itself is built and released as described in [launcher.md](launcher.md#builds-and-releases); the plugin API is also described in the docs of the code: run `cargo doc -p equilauncher --open` in your launcher repository.

Russian version: [Написание плагина](../../ru/guides/plugins.md).

## What a plugin is

A plugin is a Rust crate that is compiled into the launcher of your project. It is not loaded at run time, so there is no plugin file to ship: the plugin is part of the launcher build that the publisher signs and the prestarter installs.

A plugin implements the trait `Plugin` of the crate `equilauncher`. Every hook of the trait has a default that does nothing, so a plugin implements only the hooks it needs. The trait is `Send + Sync + 'static`, so a plugin keeps no data that cannot be shared between threads; use a `Mutex` or an atomic for state.

A plugin depends on `equilauncher` only. The crate re-exports the other crates that a plugin needs:

| Path | What it holds |
| --- | --- |
| `equilauncher::equil_api` | The wire types of the launcher API, such as `wire::ProfileInfo`. |
| `equilauncher::equil_core` | The headless core: accounts, games, the launch command. |
| `equilauncher::equil_format` | The formats: profile, manifest, hashes. |
| `equilauncher::equil_ui` | The views, the model of the window and the plugin API. |
| `equilauncher::gpui` | The GPUI toolkit that draws the window. |

Using these paths and not a dependency of your own keeps the versions of all crates the same as in the launcher.

## Adding a plugin

A plugin is a crate under `plugins/` of your launcher repository, your copy of `templates/launcher`. The workspace takes every directory of `plugins/` as a member. A new plugin needs three steps.

1. Create `plugins/shop/Cargo.toml`. Copy the one of `plugins/example` and change the name:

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

2. Add the crate to the `[dependencies]` of the launcher in the root `Cargo.toml`:

```toml
shop-plugin = { path = "plugins/shop" }
```

3. Write the code in `plugins/shop/src/lib.rs` and add one `.plugin(..)` call to `src/main.rs`:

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

`Launcher::plugin` takes any value that implements `Plugin`. The hooks run the plugins in the order they were added: here `Example` runs before `Shop`. For a hook that changes data, such as `profiles`, the second plugin sees what the first one left. To remove the example plugin, delete its `.plugin(Example)` line, its `use` line and its entry in `[dependencies]`.

## The hooks

The trait has six hooks. All of them run on the UI thread, except `pre_launch`, which runs on a tokio worker thread.

| Hook | Thread | When it runs | What it may change |
| --- | --- | --- | --- |
| `start` | UI | Once, when the app has started: fonts, theme and strings are set and the window is open, right before the model starts connecting to the backend. | The model, for example a first notice or a route. |
| `login` | UI | After a login flow finished and the account is saved, before the launcher uses the account and before its servers are asked. | The model. |
| `profiles` | UI | Every time the backend lists the servers of an account: on an account switch and on a reload. It runs before the list is stored and the selection is chosen from it. | The list: remove, add or reorder entries. |
| `pre_launch` | tokio worker | After the command of the game is built and before the game is spawned. | The arguments and the environment of the command. |
| `game_ended` | UI | Once per ended game, before the launcher shows its own result. A game ended however it did, or its Play failed or was cancelled. | The model. |
| `screen` | UI | At every render of the window. | Nothing: it returns the element to draw. |

This is the whole trait. A plugin copies the signatures as they are:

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

The hooks `start`, `login` and `game_ended` get the model of the window, `LauncherModel`, and the context of the model. The model has public methods such as `push_notice` (a banner on the main screen) and `set_route` (another screen).

### Long work

A hook that runs on the UI thread must return quickly: the window does not redraw while it runs. Work that takes time, such as a file read, a network call or a wait, is spawned and not done in the hook. `cx.spawn` starts a task on the UI thread that can wait, and `cx.background_spawn` runs the blocking part on a background thread. The task comes back to the model through the weak handle that it receives:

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

The `update` call fails when the model is gone, which happens when the launcher quits; the example ignores that on purpose.

`pre_launch` is different: it runs on a tokio worker of the launch, not on the UI thread. It may block for a short time, but it must not touch the UI, and the game does not start until every plugin has returned.

## Servers

The hook `profiles` gets the servers of the account as the backend listed them. A plugin may remove, add or reorder the entries. The list is a `Vec<ProfileInfo>`; its fields are described in the `ProfileInfo` schema of [openapi.yaml](../../openapi.yaml). A server that a plugin adds must have a `manifest_url` that the launcher can open, because the launcher reads the manifest of a selected server like any other (see [the storage layout](../spec/storage.md)).

A plugin that pins the server `main` to the top of the list:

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

The sort is stable, so the other servers keep their order. The hook runs on every list, also for another account, so it must not depend on the previous call.

## Screens

The window shows one screen at a time. The screen is chosen by the value of `Route`, which the model keeps:

| Route | Screen |
| --- | --- |
| `Route::Starting` | The splash while the backend is asked. |
| `Route::DemoSetup` | The demo build asks for the backend address. |
| `Route::Login(..)` | The login. |
| `Route::StartFailed(..)` | The launcher could not start. |
| `Route::Main` | The main screen. |
| `Route::Logs` | The logs view. |
| `Route::Plugin(name)` | A screen of a plugin, named by the plugin. |

At every render of the window the launcher asks the plugins, in order, to draw the screen of the current route through the hook `screen`. The first plugin that returns `Some` wins, and the others are not asked. When every plugin returns `None`, the launcher draws its own screen. So a plugin can replace a built-in screen, for example the login, by returning an element for `Route::Login(..)`, and it can add a screen of its own under a name it chooses.

A `Route::Plugin(name)` that no plugin draws shows the main screen. The element of a plugin fills the whole window, so the plugin lays out everything inside it, with the theme background and text colour of the launcher behind it. The dialogs of the launcher are drawn over any screen.

To open a screen of a plugin, call `LauncherModel::set_route` from a hook or from a handler of the screen. The call also closes the overlays. To come back, set `Route::Main`.

The plugin below opens the screen `crash` when a game closes with an error and draws it. A click on the screen goes back to the main screen:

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

The element is built with `gpui`, which the launcher re-exports. The hook gets the `Window` and the `App` to build the element and the `Entity<LauncherModel>` to read the model or to update it from a handler. A plugin screen is drawn at every render, so it builds the element quickly and starts no work there.

## The launch

The hook `pre_launch` gets two values.

`LaunchInfo` tells what is about to start. It is read-only:

| Field | Meaning |
| --- | --- |
| `profile_id` | The id of the server that starts. |
| `account` | The `AccountInfo` of the account that plays: its UUID, its name and its skin URL. |
| `manifest` | The profile manifest the game starts from, see [the manifest](../spec/manifest.md). |
| `game_dir` | The client directory the game runs from. It is the directory of an alt copy when the run uses one. |

`CommandSpec` is the process to spawn. A plugin may change these fields:

| Field | Meaning |
| --- | --- |
| `args` | The arguments of the program, in this order: the JVM arguments of the profile, the authentication JVM argument, the main class, the game arguments. The placeholders are already substituted. |
| `env` | The variables to set in the environment of the game. Empty at first; a plugin adds pairs of name and value. |

The launcher first removes the variables `JAVA_TOOL_OPTIONS`, `JDK_JAVA_OPTIONS` and `_JAVA_OPTIONS` of the player from the environment of the game and then applies `env`, so a variable of `env` with such a name stays. The fields `program` and `cwd` are public too, but the profile sets them: change them only when you know why.

The command holds the game token, which is a secret. `Debug` of `CommandSpec` hides it: it replaces the token in the arguments with `***` and prints only the names of the variables. A plugin never writes the token, the arguments or the values of `env` to a log, a file or the network by other means, and never copies them out of the command.

The plugin below adds a JVM argument at the start of the arguments and one variable. The code that changes the command is a function over `args` and `env`, so a test can call it without a `CommandSpec`:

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

A JVM argument goes before the main class, and the JVM arguments of the profile come first, so inserting at index 0 keeps the argument among them. A plugin does not look for Minecraft-specific arguments: the profile is the only source of the command, and a plugin only adds to it.

### The end of a game

The hook `game_ended` gets the `GameKey` and the `GameEnd` of the game that ended. The key names the game: `profile_id` is the server and `account` is the UUID of the account that played. `GameEnd` has three variants:

| Variant | Meaning |
| --- | --- |
| `GameEnd::Exited(exit)` | The game ran and exited. `exit.code` is the exit code, or `None` when a signal killed the game. `exit.stopped` is `true` when the player stopped it. `exit.tampered` holds the path when the launcher killed the game because a protected file changed. `exit.session_ok` is `false` when the game session could not be extended or revoked. |
| `GameEnd::Cancelled` | The player cancelled before the game started. |
| `GameEnd::Failed(error)` | The Play failed before or around the game. |

`equilauncher::equil_ui::plugin::is_crash(end)` tells whether the game closed with an error. It is `false` for a clean exit, for a stop by the player, for a kill by the launcher because of a changed file, for a cancel and for a failed Play, so it separates a crash of the game from everything else. Use it and do not compare exit codes yourself.

## The example plugin

The launcher template has an example plugin in `templates/launcher/plugins/example`. It is a copy-ready start for a plugin of your own. Here is its code without the comments of the file:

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

The pieces, in order:

- **The imports.** Everything comes from `equilauncher`: the trait `Plugin` from its root, the other crates through their re-exports. The plugin has no dependency of its own.
- **`login`.** After a login it puts an info banner with the name of the player on the main screen. `account.info()` gives the `AccountInfo` of the active account; `push_notice` takes the kind of the banner, its text, an optional action and the context.
- **`profiles`.** It sorts the servers by name. The work is in the function `sort_by_name`, which takes a slice of servers and nothing else, so it needs no window to test. `sort_by_cached_key` is stable: servers with equal names keep the order of the backend. Its comparison ignores case.
- **`game_ended`.** When `is_crash` says the game closed with an error, it puts a warning banner with the id of the server. A clean exit, a stop by the player and a cancel show nothing.
- **The test.** It builds four servers with `profile`, sorts them and checks the order of the ids. It does not start the launcher.

The example implements three of the six hooks; the others keep their defaults.

## What the core does whatever a plugin does

A plugin changes how the launcher looks and how it starts a game. It does not change what the core checks, and it has no hook for that:

- Before a game starts, the core verifies the files of the selected server. A strict file is checked by its full hash, and the files under a strict path that are not in the manifest are deleted. A file of another kind is only checked for presence. Java files are always strict. A plugin hook cannot skip, shorten or replace this: the hooks `login`, `profiles` and `start` run before it and give no way to touch it, and `pre_launch` runs after it.
- While the game runs, the core watches the strict paths and the Java directory. When one of them changes, the launcher kills the game. The game then ends as `GameEnd::Exited` with `tampered` set to the path, and `is_crash` is `false`. A plugin that writes a file under a strict path while a game runs makes the launcher stop that game; keep the files of a plugin outside the strict paths of the profiles.
- The launcher reads a manifest only after it has checked its signature with the keys compiled into the launcher, and checks the BLAKE3 hash of every file against it. The `manifest` that `pre_launch` gets has passed that check. See [the manifest](../spec/manifest.md) and [the conventions](../spec/conventions.md).
- The strict paths and the folders that an alt copy shares are those of the profile, see [the profile file](../spec/profile.md#strict-paths-and-linked-folders). A plugin does not change them.

A plugin is code of the launcher build, and the build is the one that your keys sign: the trust of a player goes to the whole build, plugins included. Write a plugin as you write any code that runs on the machines of your players.

## Testing

Test a plugin without a window: put the logic of a hook into a plain function and test the function.

- For `profiles`, write the function over `&mut [ProfileInfo]` or `&mut Vec<ProfileInfo>`, as `sort_by_name` and `pin_first` above do, and build `ProfileInfo` values by hand in the test. A test never needs the network or the model.
- For `pre_launch`, write the function over `args` and `env` as `mark` above does. A test cannot build a `CommandSpec` directly, because it keeps the game token in a private field, so the function takes the parts that a plugin may change.
- The hooks that take the model or the context, such as `login`, `game_ended` and `screen`, need a running GPUI app. Keep the decisions in functions, as the example does with `is_crash` and `sort_by_name`, and let the hook only call them.

The tests of the plugin run with the tests of the workspace:

```sh
cargo test -p shop-plugin
```

The template has its own check. From the root of the equilauncher repository, `sh templates/check.sh` copies the launcher template to a temporary directory, links the repository in as its `equilauncher/` submodule, and runs `cargo fmt --check`, `cargo clippy -- -D warnings` and `cargo test` for the template and for its prestarter. It also tests the example plugin, so run it after a change of the plugin API. The full API of every type in this guide is in the docs of the code: `cargo doc -p equilauncher --open`.
