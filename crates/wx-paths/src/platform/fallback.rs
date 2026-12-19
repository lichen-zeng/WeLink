use std::path::Path;

use super::PlatformBaseDirs;
use crate::PathsError;

impl PlatformBaseDirs {
    pub(crate) fn resolve(_home: &Path) -> Result<Self, PathsError> {
        let config_root = dirs::config_dir()
            .ok_or(PathsError::NoConfig)?
            .join("welink");
        let cache_root = dirs::cache_dir().ok_or(PathsError::NoCache)?.join("welink");
        let state_root = dirs::state_dir()
            .or_else(dirs::data_local_dir)
            .or_else(dirs::data_dir)
            .ok_or(PathsError::NoState)?
            .join("welink");
        let logs_root = state_root.join("logs");
        Ok(Self {
            config_root,
            cache_root,
            state_root,
            logs_root,
        })
    }
}
