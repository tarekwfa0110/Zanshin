//! Persistent focus-session history and violation records.
//!
//! History is append-only from the app's point of view: entries are keyed by
//! session id so a session that is finalized early can receive violations
//! confirmed during teardown without being duplicated.

use crate::session::ProcessIdentity;
use serde::{Deserialize, Serialize};

/// Upper bound on retained sessions; older entries are dropped first.
pub const MAX_HISTORY_ENTRIES: usize = 2_000;

/// An app that enforcement closed (or force-terminated) during a session,
/// i.e. an app the user opened that the active activity did not allow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionViolation {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_identity: Option<ProcessIdentity>,
    pub closed_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionHistoryEntry {
    pub session_id: String,
    pub activity_id: i32,
    pub activity_name: String,
    pub started_at: u64,
    pub ended_at: u64,
    pub planned_end_at: u64,
    pub completed: bool,
    #[serde(default)]
    pub violations: Vec<SessionViolation>,
}

fn violation_key(violation: &SessionViolation) -> String {
    match violation.process_identity {
        Some(identity) => format!("id:{}:{}", identity.pid, identity.created_at),
        None => format!(
            "path:{}",
            violation
                .path
                .as_deref()
                .unwrap_or(&violation.name)
                .to_lowercase()
        ),
    }
}

/// Merge violations, skipping entries already recorded for this session.
/// A process instance confirmed twice (or carried over from an earlier pass)
/// never counts as a second violation.
pub fn merge_violations(
    target: &mut Vec<SessionViolation>,
    incoming: impl IntoIterator<Item = SessionViolation>,
) {
    for violation in incoming {
        let key = violation_key(&violation);
        if !target.iter().any(|existing| violation_key(existing) == key) {
            target.push(violation);
        }
    }
}

fn trim_entries(entries: &mut Vec<SessionHistoryEntry>) {
    entries.sort_by(|first, second| {
        first
            .started_at
            .cmp(&second.started_at)
            .then_with(|| first.session_id.cmp(&second.session_id))
    });
    if entries.len() > MAX_HISTORY_ENTRIES {
        let excess = entries.len() - MAX_HISTORY_ENTRIES;
        entries.drain(..excess);
    }
}

/// Insert a new entry, or merge violations into an existing entry with the
/// same session id (the session was already finalized before teardown
/// confirmed the last closes).
pub fn upsert_entry(entries: &mut Vec<SessionHistoryEntry>, entry: SessionHistoryEntry) {
    if let Some(existing) = entries
        .iter_mut()
        .find(|existing| existing.session_id == entry.session_id)
    {
        merge_violations(&mut existing.violations, entry.violations);
        return;
    }
    entries.push(entry);
    trim_entries(entries);
}

#[cfg(test)]
mod tests {
    use super::{
        merge_violations, upsert_entry, SessionHistoryEntry, SessionViolation, MAX_HISTORY_ENTRIES,
    };
    use crate::session::ProcessIdentity;

    fn entry(id: &str, started_at: u64) -> SessionHistoryEntry {
        SessionHistoryEntry {
            session_id: id.to_string(),
            activity_id: 1,
            activity_name: "Study".into(),
            started_at,
            ended_at: started_at + 60,
            planned_end_at: started_at + 120,
            completed: false,
            violations: Vec::new(),
        }
    }

    fn violation(name: &str, pid: u32, created_at: i64) -> SessionViolation {
        SessionViolation {
            name: name.to_string(),
            path: Some(format!(r"C:\Apps\{name}")),
            title: None,
            process_identity: Some(ProcessIdentity { pid, created_at }),
            closed_at: 100,
        }
    }

    #[test]
    fn merges_violations_by_process_identity() {
        let mut target = vec![violation("slack.exe", 10, 500)];
        merge_violations(
            &mut target,
            vec![
                violation("slack.exe", 10, 500),
                violation("slack.exe", 11, 500),
            ],
        );
        assert_eq!(target.len(), 2);
        assert_eq!(target[1].process_identity.unwrap().pid, 11);
    }

    #[test]
    fn upsert_merges_same_session_and_keeps_order() {
        let mut entries = vec![entry("b", 200)];
        let mut late = entry("a", 100);
        late.violations.push(violation("slack.exe", 7, 900));
        upsert_entry(&mut entries, late);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].session_id, "a");

        let mut update = entry("a", 100);
        update.ended_at = 999;
        update.violations.push(violation("slack.exe", 8, 901));
        upsert_entry(&mut entries, update);
        assert_eq!(entries.len(), 2);
        let stored = entries
            .iter()
            .find(|entry| entry.session_id == "a")
            .unwrap();
        assert_eq!(stored.violations.len(), 2);
        // Existing timing fields are not overwritten by a late merge.
        assert_eq!(stored.ended_at, 160);
    }

    #[test]
    fn trims_to_max_history_entries_dropping_oldest() {
        let mut entries = Vec::new();
        for index in 0..(MAX_HISTORY_ENTRIES + 5) {
            upsert_entry(&mut entries, entry(&format!("s{index}"), index as u64));
        }
        assert_eq!(entries.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(entries[0].session_id, "s5");
    }
}
