//! Where Fathom keeps its own files.

use std::path::PathBuf;

/// `FATHOM_HOME` if set, else `%LOCALAPPDATA%\Fathom`, else `~/.fathom`.
pub fn home_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("FATHOM_HOME") {
        return p.into();
    }
    if let Some(p) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(p).join("Fathom");
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    PathBuf::from(home.unwrap_or_default()).join(".fathom")
}
