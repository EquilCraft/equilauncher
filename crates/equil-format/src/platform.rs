//! Operating systems, architectures and per-file platform filters.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
#[error("unknown OS {0:?}")]
pub struct ParseOsError(String);

#[derive(Debug, thiserror::Error)]
#[error("unknown architecture {0:?}")]
pub struct ParseArchError(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Linux,
    Macos,
    Bsd,
}

impl Os {
    /// The name used in the wire formats and in runtime directory names.
    pub fn as_str(self) -> &'static str {
        match self {
            Os::Windows => "windows",
            Os::Linux => "linux",
            Os::Macos => "macos",
            Os::Bsd => "bsd",
        }
    }
}

impl fmt::Display for Os {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Os {
    type Err = ParseOsError;

    /// The wire names only: `windows`, `linux`, `macos`, `bsd`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        [Os::Windows, Os::Linux, Os::Macos, Os::Bsd]
            .into_iter()
            .find(|os| os.as_str() == s)
            .ok_or_else(|| ParseOsError(s.to_owned()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Arch {
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(rename = "arm64")]
    Arm64,
}

impl Arch {
    /// The name used in the wire formats and in runtime directory names.
    pub fn as_str(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Arm64 => "arm64",
        }
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Arch {
    type Err = ParseArchError;

    /// The wire names only: `x86_64`, `arm64`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        [Arch::X86_64, Arch::Arm64]
            .into_iter()
            .find(|arch| arch.as_str() == s)
            .ok_or_else(|| ParseArchError(s.to_owned()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl fmt::Display for Platform {
    /// `linux-arm64`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.os, self.arch)
    }
}

impl Platform {
    /// Every supported platform: the OSes in enum order, each x86_64 first.
    pub const ALL: [Platform; 8] = [
        Platform::new(Os::Windows, Arch::X86_64),
        Platform::new(Os::Windows, Arch::Arm64),
        Platform::new(Os::Linux, Arch::X86_64),
        Platform::new(Os::Linux, Arch::Arm64),
        Platform::new(Os::Macos, Arch::X86_64),
        Platform::new(Os::Macos, Arch::Arm64),
        Platform::new(Os::Bsd, Arch::X86_64),
        Platform::new(Os::Bsd, Arch::Arm64),
    ];

    pub const fn new(os: Os, arch: Arch) -> Platform {
        Platform { os, arch }
    }

    /// The platform this binary was built for, if it is a supported one.
    pub fn current() -> Option<Platform> {
        let os = if cfg!(target_os = "windows") {
            Os::Windows
        } else if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(target_os = "macos") {
            Os::Macos
        } else if cfg!(target_os = "freebsd") {
            Os::Bsd
        } else {
            return None;
        };
        let arch = if cfg!(target_arch = "x86_64") {
            Arch::X86_64
        } else if cfg!(target_arch = "aarch64") {
            Arch::Arm64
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
        arch: Arch::Arm64,
    };
    const MAC_ARM: Platform = Platform {
        os: Os::Macos,
        arch: Arch::Arm64,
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
            (Os::Bsd, "bsd"),
        ];
        for (os, name) in names {
            assert_eq!(serde_json::to_string(&os).unwrap(), format!("\"{name}\""));
            assert_eq!(
                serde_json::from_str::<Os>(&format!("\"{name}\"")).unwrap(),
                os
            );
        }
        assert_eq!(serde_json::to_string(&Arch::X86_64).unwrap(), "\"x86_64\"");
        assert_eq!(serde_json::to_string(&Arch::Arm64).unwrap(), "\"arm64\"");
        assert!(serde_json::from_str::<Os>("\"openbsd\"").is_err());
        assert!(serde_json::from_str::<Os>("\"freebsd\"").is_err());
        assert!(serde_json::from_str::<Arch>("\"aarch64\"").is_err());
        assert!(serde_json::from_str::<Arch>("\"riscv64\"").is_err());
    }

    #[test]
    fn filter_serde_arch_optional() {
        let f: PlatformFilter = serde_json::from_str(r#"{"os":"linux"}"#).unwrap();
        assert_eq!(f.arch, None);
        assert_eq!(serde_json::to_string(&f).unwrap(), r#"{"os":"linux"}"#);
        let f: PlatformFilter = serde_json::from_str(r#"{"os":"macos","arch":"arm64"}"#).unwrap();
        assert_eq!(f.arch, Some(Arch::Arm64));
        assert_eq!(
            serde_json::to_string(&f).unwrap(),
            r#"{"os":"macos","arch":"arm64"}"#
        );
    }

    #[test]
    fn display_names() {
        assert_eq!(LINUX_X64.to_string(), "linux-x86_64");
        assert_eq!(LINUX_ARM.to_string(), "linux-arm64");
        assert_eq!(Os::Bsd.to_string(), "bsd");
        assert_eq!(Arch::Arm64.to_string(), "arm64");
        for os in [Os::Windows, Os::Linux, Os::Macos, Os::Bsd] {
            assert_eq!(serde_json::to_string(&os).unwrap(), format!("\"{os}\""));
        }
    }

    #[test]
    fn from_str_takes_the_wire_names_only() {
        for p in Platform::ALL {
            assert_eq!(p.os.as_str().parse::<Os>().unwrap(), p.os);
            assert_eq!(p.arch.as_str().parse::<Arch>().unwrap(), p.arch);
        }
        for bad in ["", "Linux", "freebsd", "openbsd"] {
            assert!(bad.parse::<Os>().is_err(), "{bad}");
        }
        for bad in ["", "aarch64", "X86_64", "riscv64"] {
            assert!(bad.parse::<Arch>().is_err(), "{bad}");
        }
        assert_eq!(
            "freebsd".parse::<Os>().unwrap_err().to_string(),
            "unknown OS \"freebsd\""
        );
    }

    #[test]
    fn all_is_distinct_and_ordered() {
        let mut seen = std::collections::HashSet::new();
        assert!(Platform::ALL.iter().all(|p| seen.insert(*p)));
        assert_eq!(Platform::ALL[0].os, Os::Windows);
        assert_eq!(Platform::ALL[0].arch, Arch::X86_64);
        assert_eq!(Platform::ALL[1].arch, Arch::Arm64);
        assert_eq!(Platform::ALL[7].to_string(), "bsd-arm64");
    }

    #[test]
    fn current_matches_cfg() {
        let p = Platform::current();
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert_eq!(p, Some(LINUX_X64));
        }
    }
}
