//! Shared standard host paths for player data and regenerable native caches.
use std::{ffi::OsString, fmt, path::PathBuf};
/// Operating-system path conventions, also selectable in pure unit tests.
#[derive(Clone, Copy, Debug)]
pub enum Platform {
    /// APPDATA and LOCALAPPDATA.
    Windows,
    /// XDG variables with HOME fallbacks.
    Linux,
}
/// Which application root to resolve.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// Persistent saves and memory-card images.
    Data,
    /// Regenerable checkpoints.
    Cache,
}
/// A standard directory cannot be resolved safely.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Required environment variables were not supplied.
    Missing(&'static str),
    /// A standard directory was relative.
    Relative(&'static str),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(n) => write!(f, "{n} is required"),
            Self::Relative(n) => write!(f, "{n} must be absolute"),
        }
    }
}
impl std::error::Error for Error {}
/// Resolve a root from supplied variables without mutating the process environment.
pub fn resolve(
    platform: Platform,
    kind: Kind,
    mut env: impl FnMut(&str) -> Option<OsString>,
) -> Result<PathBuf, Error> {
    let mut get = |name| env(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let (base, var) = match platform {
        Platform::Windows => {
            let name = match kind {
                Kind::Data => "APPDATA",
                Kind::Cache => "LOCALAPPDATA",
            };
            (get(name).ok_or(Error::Missing(name))?, name)
        }
        Platform::Linux => {
            let (name, fallback) = match kind {
                Kind::Data => ("XDG_DATA_HOME", ".local/share"),
                Kind::Cache => ("XDG_CACHE_HOME", ".cache"),
            };
            match get(name) {
                Some(p) => (p, name),
                None => (
                    get("HOME")
                        .ok_or(Error::Missing("HOME/XDG_*_HOME"))?
                        .join(fallback),
                    "HOME",
                ),
            }
        }
    };
    let absolute = match platform {
        // The selected convention must not depend on the host running the pure tests.
        Platform::Linux => base.to_string_lossy().starts_with('/'),
        Platform::Windows => {
            let s = base.to_string_lossy();
            let b = s.as_bytes();
            s.starts_with("\\\\")
                || s.starts_with("//")
                || matches!(b,[drive,b':',slash,..] if drive.is_ascii_alphabetic() && matches!(slash,b'/'|b'\\'))
        }
    };
    if !absolute {
        return Err(Error::Relative(var));
    }
    let path = base.join("hp2-native");
    Ok(
        if matches!((platform, kind), (Platform::Windows, Kind::Cache)) {
            path.join("cache")
        } else {
            path
        },
    )
}
/// Resolve the current platform's persistent data or cache root.
pub fn root(kind: Kind) -> Result<PathBuf, Error> {
    let platform = if cfg!(windows) {
        Platform::Windows
    } else {
        Platform::Linux
    };
    resolve(platform, kind, |name| std::env::var_os(name))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standard_directories_and_fallbacks() {
        let vars = |name: &str| match name {
            "APPDATA" => Some(r"C:\Users\Harry\AppData\Roaming".into()),
            "LOCALAPPDATA" => Some(r"C:\Users\Harry\AppData\Local".into()),
            "HOME" => Some("/users/harry".into()),
            "XDG_CACHE_HOME" => Some("/scratch/cache".into()),
            _ => None,
        };
        assert_eq!(
            resolve(Platform::Windows, Kind::Data, vars),
            Ok(PathBuf::from(r"C:\Users\Harry\AppData\Roaming").join("hp2-native"))
        );
        assert_eq!(
            resolve(Platform::Windows, Kind::Cache, vars),
            Ok(PathBuf::from(r"C:\Users\Harry\AppData\Local").join("hp2-native/cache"))
        );
        assert_eq!(
            resolve(Platform::Linux, Kind::Data, vars),
            Ok(PathBuf::from("/users/harry/.local/share/hp2-native"))
        );
        assert_eq!(
            resolve(Platform::Linux, Kind::Cache, vars),
            Ok(PathBuf::from("/scratch/cache/hp2-native"))
        );
        assert!(matches!(
            resolve(Platform::Windows, Kind::Data, |_| None),
            Err(Error::Missing("APPDATA"))
        ));
        assert!(matches!(
            resolve(Platform::Linux, Kind::Cache, |_| Some("relative".into())),
            Err(Error::Relative(_))
        ));
        assert!(matches!(
            resolve(Platform::Windows, Kind::Cache, |_| Some(
                "C:relative".into()
            )),
            Err(Error::Relative(_))
        ));
    }
}
