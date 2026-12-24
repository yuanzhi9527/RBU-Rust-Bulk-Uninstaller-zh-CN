use std::collections::BTreeSet;
use std::path::PathBuf;

use rbu_core::{ConfidenceLevel, ProgramFilesCandidate, ProgramFilesReport};

use crate::worker::FolderDeletion;

pub use rbu_core::restore::{
    restore_point_error, sanitize_restore_description, DEFAULT_RESTORE_DESCRIPTION,
    MAX_RESTORE_DESCRIPTION,
};

#[derive(Default)]
pub struct ToolsState {
    pub program_files: ProgramFilesState,
    pub restore: RestorePointState,
}

impl ToolsState {
    /// True while either Tools dialog is on screen. Both are modal: the table
    /// shortcut gate must never let F5, Ctrl+F, arrows, Space, Ctrl+A, or
    /// Delete fall through to the main table behind them.
    pub fn modal_open(&self) -> bool {
        self.program_files.open || self.restore.open
    }
}

#[derive(Default)]
pub struct ProgramFilesState {
    pub open: bool,
    pub scanning: bool,
    pub deleting: bool,
    pub report: Option<ProgramFilesReport>,
    pub selected: BTreeSet<PathBuf>,
    pub deletions: Vec<FolderDeletion>,
    pub error: Option<String>,
    /// First activation of `Delete selected` arms the inline confirmation, the
    /// same two-step friction the history modal uses for `Clear history`.
    pub delete_armed: bool,
}

impl ProgramFilesState {
    pub fn begin(&mut self) {
        self.open = true;
        self.begin_scan();
    }

    pub fn begin_scan(&mut self) {
        self.scanning = true;
        self.deleting = false;
        self.report = None;
        self.selected.clear();
        self.deletions.clear();
        self.error = None;
        self.delete_armed = false;
    }

    pub fn on_ready(&mut self, report: ProgramFilesReport) {
        self.scanning = false;
        self.selected = report
            .candidates
            .iter()
            .filter(|candidate| candidate.selected_by_default)
            .map(|candidate| candidate.path.clone())
            .collect();
        self.report = Some(report);
        self.delete_armed = false;
    }

    pub fn begin_delete(&mut self) {
        self.deleting = true;
        self.error = None;
        self.delete_armed = false;
    }

    pub fn on_deleted(&mut self, deletions: Vec<FolderDeletion>, report: ProgramFilesReport) {
        self.deleting = false;
        self.deletions = deletions;
        self.on_ready(report);
    }

    pub fn on_failed(&mut self, message: String) {
        self.scanning = false;
        self.deleting = false;
        self.error = Some(message);
    }

    pub fn toggle(&mut self, path: &PathBuf) {
        if !self.selected.remove(path) {
            self.selected.insert(path.clone());
        }
        // A changed target set invalidates an armed confirmation.
        self.delete_armed = false;
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected.iter().cloned().collect()
    }

    pub fn selected_size(&self) -> u64 {
        let Some(report) = &self.report else {
            return 0;
        };
        report
            .candidates
            .iter()
            .filter(|candidate| self.selected.contains(&candidate.path))
            .fold(0, |total, candidate| {
                total.saturating_add(candidate.size_bytes)
            })
    }
}

pub fn is_selectable(candidate: &ProgramFilesCandidate) -> bool {
    candidate.confidence != ConfidenceLevel::Bad
}

#[derive(Default)]
pub struct RestorePointState {
    pub open: bool,
    pub description: String,
    pub busy: bool,
    pub focus_pending: bool,
    pub result: Option<Result<String, String>>,
}

impl RestorePointState {
    pub fn begin(&mut self) {
        self.open = true;
        self.description = DEFAULT_RESTORE_DESCRIPTION.to_string();
        self.busy = false;
        self.focus_pending = true;
        self.result = None;
    }

    pub fn begin_create(&mut self) -> Option<String> {
        let description = sanitize_restore_description(&self.description)?;
        self.description = description.clone();
        self.busy = true;
        self.result = None;
        Some(description)
    }

    pub fn on_finished(&mut self, result: Result<(), String>) {
        self.busy = false;
        self.result = Some(result.map(|()| {
            format!(
                "还原点 \\\"{}\\\" 创建成功。",
                self.description
            )
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use rbu_core::{ProgramFilesCandidate, ProgramFilesReport};

    fn candidate(name: &str, confidence: ConfidenceLevel, selected: bool) -> ProgramFilesCandidate {
        ProgramFilesCandidate {
            path: PathBuf::from(format!("C:\\Program Files\\{name}")),
            size_bytes: 1024,
            file_count: 1,
            confidence,
            reasons: vec!["test".into()],
            selected_by_default: selected,
            empty: false,
        }
    }

    fn report(candidates: Vec<ProgramFilesCandidate>) -> ProgramFilesReport {
        ProgramFilesReport {
            candidates,
            failures: Vec::new(),
            roots: Vec::new(),
        }
    }

    #[test]
    fn sanitizes_restore_description_through_the_shared_core_rules() {
        assert_eq!(sanitize_restore_description("   "), None);
        assert_eq!(
            sanitize_restore_description("  before\tupdate \r\n test  ").as_deref(),
            Some("before update test")
        );
        assert!(restore_point_error(5).contains("Access denied"));
    }

    #[test]
    fn preselects_only_safe_candidates() {
        let mut state = ProgramFilesState::default();
        state.on_ready(report(vec![
            candidate("Empty", ConfidenceLevel::VeryGood, true),
            candidate("Leftover", ConfidenceLevel::Questionable, false),
        ]));

        assert!(!state.scanning);
        assert_eq!(
            state.selected_paths(),
            vec![PathBuf::from("C:\\Program Files\\Empty")]
        );
    }

    #[test]
    fn delete_refreshes_and_drops_stale_selection() {
        let mut state = ProgramFilesState::default();
        state.on_ready(report(vec![
            candidate("Empty", ConfidenceLevel::VeryGood, true),
            candidate("Leftover", ConfidenceLevel::Questionable, false),
        ]));
        state.toggle(&PathBuf::from("C:\\Program Files\\Leftover"));
        state.begin_delete();
        assert!(state.deleting);

        state.on_deleted(Vec::new(), report(Vec::new()));

        assert!(!state.deleting);
        assert!(state.selected.is_empty());
        assert!(state.report.unwrap().candidates.is_empty());
    }

    #[test]
    fn restore_state_transitions() {
        let mut state = RestorePointState::default();
        state.begin();
        assert_eq!(state.description, DEFAULT_RESTORE_DESCRIPTION);
        assert!(state.focus_pending);

        state.description = "  manual  point  ".into();
        assert_eq!(state.begin_create().as_deref(), Some("manual point"));
        assert!(state.busy);
        assert!(state.result.is_none());

        state.on_finished(Ok(()));
        assert!(!state.busy);
        assert!(state.result.unwrap().unwrap().contains("manual point"));
    }

    #[test]
    fn either_tools_dialog_blocks_the_table_shortcuts() {
        let ctx = egui::Context::default();
        let mut tools = ToolsState::default();
        assert!(!tools.modal_open());
        assert!(crate::state::table_nav::table_keys_available(
            &ctx,
            tools.modal_open()
        ));

        tools.program_files.open = true;
        assert!(tools.modal_open());
        assert!(!crate::state::table_nav::table_keys_available(
            &ctx,
            tools.modal_open()
        ));

        tools.program_files.open = false;
        tools.restore.open = true;
        assert!(tools.modal_open());
        assert!(!crate::state::table_nav::table_keys_available(
            &ctx,
            tools.modal_open()
        ));
    }
}
