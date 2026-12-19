use std::path::Path;

use super::PlatformBaseDirs;
use crate::PathsError;

impl PlatformBaseDirs {
    pub(crate) fn resolve(home: &Path) -> Result<Self, PathsError> {
        Ok(Self {
            config_root: home.join("Library/Application Support/welink/config"),
            cache_root: home.join("Library/Caches/welink"),
            state_root: home.join("Library/Application Support/welink/state"),
            logs_root: home.join("Library/Logs/welink"),
        })
    }
}
