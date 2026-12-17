use std::{env, path::PathBuf};

/// A runner can inherit a developer's private collection and preview paths.
pub fn local_path(name: &str) -> Option<PathBuf> {
    if env::var_os("CI").is_some() {
        return None;
    }
    env::var_os(name).map(PathBuf::from)
}
