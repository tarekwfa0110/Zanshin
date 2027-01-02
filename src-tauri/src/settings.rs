//! User-facing settings persisted to `settings.json`.

use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub const MAX_GRACE_PERIOD_SECS: u64 = 60;
pub const MAX_EXTRA_PROTECTED_APPS: usize = 100;

fn default_true() -> bool {
    true
}

fn default_grace_period() -> u64 {
    5
}

fn default_theme() -> String {
    "system".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "default_grace_period")]
    pub grace_period_secs: u64,
    #[serde(default = "default_true")]
    pub browser_exemption_enabled: bool,
    #[serde(default)]
    pub auto_reopen_closed_apps: bool,
    #[serde(default = "default_true")]
    pub notify_session_start: bool,
    #[serde(default = "default_true")]
    pub notify_five_minute_warning: bool,
    #[serde(default = "default_true")]
    pub notify_expiry: bool,
    #[serde(default = "default_true")]
    pub notify_blocked_apps: bool,
    #[serde(default = "default_true")]
    pub notify_updates: bool,
    #[serde(default)]
    pub extra_protected_apps: Vec<String>,
    #[serde(default)]
    pub onboarding_completed: bool,
    #[serde(default = "default_theme")]
    pub theme: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            grace_period_secs: default_grace_period(),
            browser_exemption_enabled: true,
            auto_reopen_closed_apps: false,
            notify_session_start: true,
            notify_five_minute_warning: true,
            notify_expiry: true,
            notify_blocked_apps: true,
            notify_updates: true,
            extra_protected_apps: Vec::new(),
            onboarding_completed: false,
            theme: default_theme(),
        }
    }
}

impl Settings {
    /// Clamp and normalize user-provided values before persisting or using them.
    pub fn sanitized(mut self) -> Self {
        self.theme = match self.theme.trim().to_ascii_lowercase().as_str() {
            "light" => "light".to_string(),
            "dark" => "dark".to_string(),
            _ => default_theme(),
        };
        self.grace_period_secs = self.grace_period_secs.min(MAX_GRACE_PERIOD_SECS);
        let mut protected = Vec::new();
        for entry in self.extra_protected_apps {
            let trimmed = entry.trim().to_lowercase();
            if trimmed.is_empty()
                || trimmed.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
                || trimmed.chars().any(char::is_whitespace)
            {
                continue;
            }
            let normalized = if trimmed.ends_with(".exe") {
                trimmed
            } else {
                format!("{trimmed}.exe")
            };
            if normalized.len() > 2 && !protected.contains(&normalized) {
                protected.push(normalized);
            }
            if protected.len() >= MAX_EXTRA_PROTECTED_APPS {
                break;
            }
        }
        self.extra_protected_apps = protected;
        self
    }
}

pub fn load_from_path(path: &Path) -> Result<Settings, String> {
    match fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str::<Settings>(&contents)
            .map(Settings::sanitized)
            .map_err(|error| format!("settings.json contains invalid data: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(format!("Failed to read settings.json: {error}")),
    }
}

pub fn save_to_path(path: &Path, settings: &Settings) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(settings)
        .map_err(|error| format!("Failed to serialize settings: {error}"))?;
    crate::write_atomically(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::{load_from_path, save_to_path, Settings, MAX_GRACE_PERIOD_SECS};
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temp_settings_path() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("zanshin-settings-{unique}.json"))
    }

    #[test]
    fn missing_file_returns_defaults() {
        let path = temp_settings_path();
        assert_eq!(load_from_path(&path).unwrap(), Settings::default());
    }

    #[test]
    fn sanitizes_grace_period_and_protected_apps() {
        let settings = Settings {
            grace_period_secs: 999,
            extra_protected_apps: vec![
                " OBS64 ".into(),
                "obs64.exe".into(),
                "bad/path.exe".into(),
                "two words".into(),
                "".into(),
                "spotify".into(),
            ],
            ..Default::default()
        };
        let sanitized = settings.sanitized();
        assert_eq!(sanitized.grace_period_secs, MAX_GRACE_PERIOD_SECS);
        assert_eq!(
            sanitized.extra_protected_apps,
            vec!["obs64.exe", "spotify.exe"]
        );
    }

    #[test]
    fn sanitizes_theme_values() {
        for (input, expected) in [
            ("light", "light"),
            (" DARK ", "dark"),
            ("system", "system"),
            ("neon", "system"),
            ("", "system"),
        ] {
            let settings = Settings {
                theme: input.into(),
                ..Default::default()
            };
            assert_eq!(settings.sanitized().theme, expected);
        }
    }

    #[test]
    fn round_trips_through_disk() {
        let path = temp_settings_path();
        let settings = Settings {
            grace_period_secs: 12,
            browser_exemption_enabled: false,
            auto_reopen_closed_apps: true,
            notify_session_start: false,
            notify_five_minute_warning: false,
            notify_expiry: false,
            notify_blocked_apps: false,
            notify_updates: false,
            extra_protected_apps: vec!["obs64.exe".into()],
            onboarding_completed: true,
            theme: "dark".into(),
        };
        save_to_path(&path, &settings).unwrap();
        let loaded = load_from_path(&path).unwrap();
        assert_eq!(loaded, settings);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn partial_json_uses_neutral_defaults() {
        let path = temp_settings_path();
        fs::write(&path, r#"{"grace_period_secs": 10}"#).unwrap();
        let loaded = load_from_path(&path).unwrap();
        assert_eq!(loaded.grace_period_secs, 10);
        assert!(loaded.browser_exemption_enabled);
        assert_eq!(loaded.theme, "system");
        assert!(loaded.notify_session_start);
        assert!(loaded.notify_updates);
        assert!(!loaded.auto_reopen_closed_apps);
        let _ = fs::remove_file(path);
    }
}
