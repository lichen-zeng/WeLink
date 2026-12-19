use std::path::Path;

use super::PlatformBaseDirs;
use crate::PathsError;

impl PlatformBaseDirs {
    pub(crate) fn resolve(_home: &Path) -> Result<Self, PathsError> {
        let config_root = dirs::config_dir()
            .ok_or(PathsError::NoConfig)?
            .join("welink");
        let cache_root = dirs::cache_dir().ok_or(PathsError::NoCache)?.join("welink");
        let local_data = dirs::data_local_dir()
            .or_else(dirs::data_dir)
            .ok_or(PathsError::NoState)?
            .join("welink");
        let state_root = local_data.join("state");
        let logs_root = local_data.join("logs");
        Ok(Self {
            config_root,
            cache_root,
            state_root,
            logs_root,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::AppPaths;

    #[test]
    fn windows_uses_roaming_config_and_local_runtime_data() {
        let paths = AppPaths::new().unwrap();
        let local = dirs::data_local_dir().unwrap().join("welink");
        assert_eq!(AppPaths::platform(), "windows");
        assert_eq!(
            paths.config_dir(),
            dirs::config_dir().unwrap().join("welink")
        );
        assert_eq!(paths.state_root(), local.join("state"));
        assert_eq!(paths.logs_dir(), local.join("logs"));
        assert_eq!(
            paths.cache_root(),
            dirs::cache_dir().unwrap().join("welink")
        );
    }
}
