//! The builder of a project launcher.

use std::process::ExitCode;
use std::sync::Arc;

use equil_ui::plugin::Plugin;

use crate::project::{self, ProjectConfig};

/// A project launcher: its configuration and the plugins compiled into it.
///
/// ```no_run
/// use equilauncher::{Launcher, ProjectConfig};
///
/// fn start(config: ProjectConfig) -> std::process::ExitCode {
///     Launcher::new(config).run()
/// }
/// ```
pub struct Launcher {
    config: ProjectConfig,
    plugins: Vec<Arc<dyn Plugin>>,
}

impl Launcher {
    pub fn new(config: ProjectConfig) -> Self {
        Self {
            config,
            plugins: Vec::new(),
        }
    }

    /// Adds a plugin. Hooks run the plugins in the order they were added.
    #[must_use]
    pub fn plugin(mut self, plugin: impl Plugin) -> Self {
        self.plugins.push(Arc::new(plugin));
        self
    }

    /// Runs the launcher until it quits.
    pub fn run(self) -> ExitCode {
        project::run(self.config, self.plugins)
    }

    #[cfg(test)]
    fn plugins(&self) -> &[Arc<dyn Plugin>] {
        &self.plugins
    }
}

#[cfg(test)]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use equil_core::config::CoreConfig;
    use equil_ui::components::Branding;
    use equil_ui::i18n::Lang;
    use std::sync::Mutex;

    use equil_api::wire::ProfileInfo;
    use equil_core::accounts::AccountInfo;
    use url::Url;
    use uuid::Uuid;

    use super::*;

    fn config() -> ProjectConfig {
        ProjectConfig {
            core: CoreConfig::new(
                "test".to_owned(),
                Url::parse("http://127.0.0.1:8080/").unwrap(),
                Vec::new(),
            ),
            build: 0,
            language: Lang::En,
            branding: Branding::default(),
            ram_cap_mib: 1024,
            ram_share_percent: 60,
            hide_to_tray_default: true,
        }
    }

    /// Records its name when its profiles hook runs.
    struct Named(&'static str, Arc<Mutex<Vec<&'static str>>>);

    impl Plugin for Named {
        fn profiles(&self, _: &AccountInfo, _: &mut Vec<ProfileInfo>) {
            self.1.lock().unwrap().push(self.0);
        }
    }

    #[test]
    fn the_builder_keeps_the_plugin_order() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let launcher = Launcher::new(config())
            .plugin(Named("first", order.clone()))
            .plugin(Named("second", order.clone()))
            .plugin(Named("third", order.clone()));
        assert_eq!(launcher.plugins().len(), 3);
        let account = AccountInfo {
            uuid: Uuid::nil(),
            username: "Steve".to_owned(),
            skin_url: None,
        };
        for plugin in launcher.plugins() {
            plugin.profiles(&account, &mut Vec::new());
        }
        assert_eq!(*order.lock().unwrap(), ["first", "second", "third"]);
    }
}
