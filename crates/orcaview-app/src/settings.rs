use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Where the external programs are, stored per user. Empty paths mean "search for it".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolSettings {
    pub python: String,
    pub orca_path: String,
    pub xtb_path: String,
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            python: if cfg!(windows) { "python" } else { "python3" }.into(),
            orca_path: String::new(),
            xtb_path: String::new(),
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("APPDATA")
    } else {
        var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|home| home.join(".config")))
    };
    base.map(|dir| dir.join("orcaview").join("settings.json"))
}

impl ToolSettings {
    /// Saved settings, or the defaults if there are none yet.
    pub fn load() -> Self {
        let Some(text) = settings_path().and_then(|path| std::fs::read_to_string(path).ok()) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|err| {
            log::warn!("settings.json ignored: {err}");
            Self::default()
        })
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = settings_path().ok_or_else(|| std::io::Error::other("找不到用户配置目录"))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)
    }
}

/// `None` for a blank field.
pub fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}
