//! Operating systems, architectures and per-file platform filters.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Linux,
    Macos,
    Freebsd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Arch {
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(rename = "aarch64")]
    Aarch64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    /// The platform this binary was built for, if it is a supported one.
    pub fn current() -> Option<Platform> {
        let os = if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "freebsd") {
            Os::Freebsd
        } else {
            return None;
        };
        let arch = if cfg!(target_arch = "x86_64") {
            Arch::X86_64
        } else if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else {
            return None;
        };
        Some(Platform { os, arch })
    }
}

/// Selects platforms by OS and, optionally, architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlatformFilter {
    pub os: Os,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<Arch>,
}

impl PlatformFilter {
    pub fn matches(&self, platform: Platform) -> bool {
        self.os == platform.os && self.arch.is_none_or(|a| a == platform.arch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINUX_X64: Platform = Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    };
    const LINUX_ARM: Platform = Platform {
        os: Os::Linux,
        arch: Arch::Aarch64,
    };
    const MAC_ARM: Platform = Platform {
        os: Os::Macos,
        arch: Arch::Aarch64,
    };

    #[test]
    fn filter_matching() {
        let any_linux = PlatformFilter {
            os: Os::Linux,
            arch: None,
        };
        let linux_x64 = PlatformFilter {
            os: Os::Linux,
            arch: Some(Arch::X86_64),
        };
        assert!(any_linux.matches(LINUX_X64));
        assert!(any_linux.matches(LINUX_ARM));
        assert!(!any_linux.matches(MAC_ARM));
        assert!(linux_x64.matches(LINUX_X64));
        assert!(!linux_x64.matches(LINUX_ARM));
        assert!(!linux_x64.matches(MAC_ARM));
    }

    #[test]
    fn serde_names() {
        let names = [
            (Os::Windows, "windows"),
            (Os::Linux, "linux"),
            (Os::Macos, "macos"),
            (Os::Freebsd, "freebsd"),
        ];
        for (os, name) in names {
            assert_eq!(serde_json::to_string(&os).unwrap(), format!("\"{name}\""));
            assert_eq!(
                serde_json::from_str::<Os>(&format!("\"{name}\"")).unwrap(),
                os
            );
        }
        assert_eq!(serde_json::to_string(&Arch::X86_64).unwrap(), "\"x86_64\"");
        assert_eq!(
            serde_json::to_string(&Arch::Aarch64).unwrap(),
            "\"aarch64\""
        );
        assert!(serde_json::from_str::<Os>("\"openbsd\"").is_err());
        assert!(serde_json::from_str::<Arch>("\"riscv64\"").is_err());
    }

    #[test]
    fn filter_serde_arch_optional() {
        let f: PlatformFilter = serde_json::from_str(r#"{"os":"linux"}"#).unwrap();
        assert_eq!(f.arch, None);
        assert_eq!(serde_json::to_string(&f).unwrap(), r#"{"os":"linux"}"#);
        let f: PlatformFilter = serde_json::from_str(r#"{"os":"macos","arch":"aarch64"}"#).unwrap();
        assert_eq!(f.arch, Some(Arch::Aarch64));
        assert_eq!(
            serde_json::to_string(&f).unwrap(),
            r#"{"os":"macos","arch":"aarch64"}"#
        );
    }

    #[test]
    fn current_matches_cfg() {
        let p = Platform::current();
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert_eq!(p, Some(LINUX_X64));
        }
    }
}
