use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    pub id: i32,
    pub name: String,
    pub typical_time: String,
    pub duration_minutes: u32,
    pub allowed_apps: Vec<String>,
    pub allowed_websites: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ActivityInput {
    pub name: String,
    pub typical_time: String,
    pub duration_minutes: u32,
    pub allowed_apps: Vec<String>,
    pub allowed_websites: Vec<String>,
}

impl ActivityInput {
    pub fn into_activity(self, id: i32) -> Result<Activity, String> {
        let mut activity = Activity {
            id,
            name: self.name,
            typical_time: self.typical_time,
            duration_minutes: self.duration_minutes,
            allowed_apps: self.allowed_apps,
            allowed_websites: self.allowed_websites,
        };
        activity.validate()?;
        Ok(activity)
    }
}

impl Activity {
    pub fn validate(&mut self) -> Result<(), String> {
        if self.id <= 0 {
            return Err("Activity ID must be positive.".to_string());
        }

        self.name = self.name.trim().to_string();
        if self.name.is_empty() {
            return Err("Activity name cannot be empty.".to_string());
        }

        let time = self.typical_time.as_bytes();
        if time.len() != 5
            || time[2] != b':'
            || !time[..2].iter().all(u8::is_ascii_digit)
            || !time[3..].iter().all(u8::is_ascii_digit)
        {
            return Err("Typical time must use HH:MM format.".to_string());
        }
        let hours = self.typical_time[..2].parse::<u32>().unwrap_or(24);
        let minutes = self.typical_time[3..].parse::<u32>().unwrap_or(60);
        if hours > 23 || minutes > 59 {
            return Err("Typical time must be a valid 24-hour time.".to_string());
        }

        if self.duration_minutes == 0 {
            return Err("Duration must be greater than zero.".to_string());
        }

        normalize_entries(&mut self.allowed_apps);
        normalize_entries(&mut self.allowed_websites);
        validate_allowed_app_entries(&self.allowed_apps)?;
        Ok(())
    }
}

pub(crate) fn validate_allowed_app_entries(entries: &[String]) -> Result<(), String> {
    for entry in entries {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return Err("Allowed apps cannot contain empty entries.".to_string());
        }
        if trimmed != entry {
            return Err(format!(
                "Allowed app \"{entry}\" has leading or trailing whitespace."
            ));
        }
        if trimmed
            .chars()
            .any(|character| character.is_control() || "<>:\"/\\|?*".contains(character))
        {
            return Err(format!(
                "Allowed app \"{trimmed}\" must be an executable name like zed.exe, not a path."
            ));
        }
        let lower = trimmed.to_ascii_lowercase();
        let stem = lower.strip_suffix(".exe").unwrap_or(lower.as_str());
        if stem.trim().is_empty() || matches!(stem, "." | "..") {
            return Err(format!(
                "Allowed app \"{trimmed}\" must be an executable name like zed.exe."
            ));
        }
    }
    Ok(())
}

fn normalize_entries(entries: &mut Vec<String>) {
    let mut normalized = Vec::with_capacity(entries.len());
    for entry in entries.drain(..) {
        let entry = entry.trim().to_string();
        if entry.is_empty() {
            continue;
        }
        if !normalized
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&entry))
        {
            normalized.push(entry);
        }
    }
    *entries = normalized;
}

#[cfg(test)]
mod tests {
    use super::{Activity, ActivityInput};

    fn valid_activity() -> Activity {
        Activity {
            id: 1,
            name: "  Deep work  ".to_string(),
            typical_time: "09:30".to_string(),
            duration_minutes: 90,
            allowed_apps: vec![" Zed.exe ".to_string(), "zed.exe".to_string()],
            allowed_websites: vec![" github.com ".to_string()],
        }
    }

    #[test]
    fn trims_and_deduplicates_activity_values() {
        let mut activity = valid_activity();
        activity.validate().unwrap();

        assert_eq!(activity.name, "Deep work");
        assert_eq!(activity.allowed_apps, vec!["Zed.exe"]);
        assert_eq!(activity.allowed_websites, vec!["github.com"]);
    }

    #[test]
    fn rejects_invalid_time() {
        let mut activity = valid_activity();
        activity.typical_time = "25:90".to_string();

        assert!(activity.validate().is_err());
    }

    #[test]
    fn rejects_zero_duration() {
        let mut activity = valid_activity();
        activity.duration_minutes = 0;

        assert!(activity.validate().is_err());
    }

    #[test]
    fn rejects_blank_name() {
        let mut activity = valid_activity();
        activity.name = "   ".to_string();

        assert!(activity.validate().is_err());
    }

    #[test]
    fn accepts_new_activity_without_client_supplied_id() {
        let input = ActivityInput {
            name: "Reading".to_string(),
            typical_time: "20:00".to_string(),
            duration_minutes: 45,
            allowed_apps: vec![],
            allowed_websites: vec![],
        };

        let activity = input.into_activity(7).unwrap();
        assert_eq!(activity.id, 7);
        assert_eq!(activity.name, "Reading");
    }

    #[test]
    fn rejects_allowed_app_paths_and_invalid_names() {
        for invalid in [
            r"C:\Windows\notepad.exe",
            "tools/zed.exe",
            "zed.exe:stream",
            "zed?.exe",
            ".exe",
            "   ",
        ] {
            let mut activity = valid_activity();
            activity.allowed_apps = vec![invalid.to_string()];
            if invalid.trim().is_empty() {
                // Blank entries are dropped by normalization rather than saved.
                activity.validate().unwrap();
                assert!(activity.allowed_apps.is_empty());
            } else {
                assert!(activity.validate().is_err(), "expected {invalid:?} to fail");
            }
        }
    }

    #[test]
    fn accepts_plain_executable_names_with_or_without_extension() {
        let mut activity = valid_activity();
        activity.allowed_apps = vec!["zed".to_string(), "Code.exe".to_string()];
        activity.validate().unwrap();
        assert_eq!(activity.allowed_apps, vec!["zed", "Code.exe"]);
    }
}
