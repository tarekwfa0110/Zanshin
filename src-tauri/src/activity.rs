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
        normalize_allowed_websites(&mut self.allowed_websites)?;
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

pub(crate) fn normalize_allowed_websites(entries: &mut Vec<String>) -> Result<(), String> {
    let mut normalized = Vec::with_capacity(entries.len());
    for entry in entries.drain(..) {
        let domain = normalize_website_domain(&entry)?;
        if !normalized
            .iter()
            .any(|existing: &String| existing == &domain)
        {
            normalized.push(domain);
        }
    }
    if normalized.len() > 4_000 {
        return Err("An activity can contain at most 4,000 allowed websites.".to_string());
    }
    *entries = normalized;
    Ok(())
}

pub(crate) fn canonicalize_allowed_websites(entries: &[String]) -> Vec<String> {
    let mut normalized = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in entries {
        if normalized.len() >= 4_000 {
            break;
        }
        if let Ok(domain) = normalize_website_domain(entry) {
            if seen.insert(domain.clone()) {
                normalized.push(domain);
            }
        }
    }
    normalized
}

pub(crate) fn normalize_website_domain(input: &str) -> Result<String, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Allowed websites cannot contain empty entries.".to_string());
    }

    let without_scheme = if let Some((scheme, rest)) = input.split_once("://") {
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return Err(format!("Website \"{input}\" must use HTTP or HTTPS."));
        }
        rest
    } else {
        input
    };

    let authority = without_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err(format!("Website \"{input}\" must be a valid domain name."));
    }

    let host = if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') || port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("Website \"{input}\" must use a valid domain name."));
        }
        let port_number = port.parse::<u32>().unwrap_or(u32::MAX);
        if port_number == 0 || port_number > 65_535 {
            return Err(format!("Website \"{input}\" has an invalid port."));
        }
        host
    } else {
        authority
    };

    let domain = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if domain.is_empty() || domain.len() > 253 || !domain.is_ascii() {
        return Err(format!(
            "Website \"{input}\" must be a valid ASCII domain name (use punycode for IDNs)."
        ));
    }

    let valid = domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    });
    if !valid {
        return Err(format!("Website \"{input}\" must be a valid domain name."));
    }

    Ok(domain)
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
    use super::{
        canonicalize_allowed_websites, normalize_allowed_websites, normalize_website_domain,
        Activity, ActivityInput,
    };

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

    #[test]
    fn normalizes_websites_to_lowercase_hosts() {
        assert_eq!(
            normalize_website_domain(" HTTPS://Docs.Rust-Lang.org/book/ ").unwrap(),
            "docs.rust-lang.org"
        );
        assert_eq!(
            normalize_website_domain("example.com:8443/path").unwrap(),
            "example.com"
        );
        let mut activity = valid_activity();
        activity.allowed_websites = vec!["GitHub.com".into(), "https://github.com/docs".into()];
        activity.validate().unwrap();
        assert_eq!(activity.allowed_websites, vec!["github.com"]);
    }

    #[test]
    fn rejects_invalid_website_entries() {
        for invalid in [
            "ftp://example.com",
            "https://user@example.com",
            "example.com@evil.com",
            "example.com:0",
            "example.com:70000",
            "example.com:bad",
            "bad..domain",
            "example.com..",
            "-bad.com",
            "bad domain.com",
            "https://",
        ] {
            assert!(
                normalize_website_domain(invalid).is_err(),
                "expected {invalid:?} to fail"
            );
            let mut stored = vec![invalid.to_string()];
            assert!(
                normalize_allowed_websites(&mut stored).is_err(),
                "expected stored {invalid:?} to fail"
            );
        }
    }

    #[test]
    fn normalizes_stored_websites_and_enforces_browser_rule_budget() {
        let mut stored = vec![
            "github.com".to_string(),
            "https://docs.rs/tokio".to_string(),
            "Example.com:8443".to_string(),
            "github.com".to_string(),
        ];
        normalize_allowed_websites(&mut stored).unwrap();
        assert_eq!(stored, vec!["github.com", "docs.rs", "example.com"]);

        let mut too_many: Vec<String> = (0..=4_000)
            .map(|index| format!("site{index}.example.com"))
            .collect();
        assert!(normalize_allowed_websites(&mut too_many).is_err());
    }

    #[test]
    fn canonicalizes_legacy_session_websites_for_the_browser_host() {
        let entries = [
            "https://user:secret@example.com/private?token=1".to_string(),
            "https://Docs.Rust-Lang.org/book?private=1".to_string(),
            "bad domain".to_string(),
            "docs.rust-lang.org".to_string(),
            "Example.com:8443".to_string(),
        ];
        assert_eq!(
            canonicalize_allowed_websites(&entries),
            vec!["docs.rust-lang.org", "example.com"]
        );

        let many: Vec<String> = (0..4_010)
            .map(|index| format!("site{index}.example.com"))
            .collect();
        assert_eq!(canonicalize_allowed_websites(&many).len(), 4_000);
    }
}
