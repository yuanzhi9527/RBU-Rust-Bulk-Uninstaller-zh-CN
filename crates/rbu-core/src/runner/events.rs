//! Events and controls for a running uninstall queue.

use std::sync::mpsc::{Receiver, Sender};

use serde::{Deserialize, Serialize};

use crate::model::InstallerType;
use crate::runner::process::LockingProcess;

/// Terminal or in-flight state of one queued application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueItemStatus {
    Pending,
    Running,
    Succeeded,
    RebootRequired,
    Failed,
    TimedOut,
    Skipped,
    DryRun,
    Cancelled,
}

impl QueueItemStatus {
    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }
}

/// Result of running one queued application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueResult {
    pub app_id: String,
    pub display_name: String,
    pub installer_type: InstallerType,
    pub status: QueueItemStatus,
    pub exit_code: Option<i32>,
    pub attempts: u32,
    pub message: Option<String>,
}

impl QueueResult {
    pub fn new(
        app_id: impl Into<String>,
        display_name: impl Into<String>,
        installer_type: InstallerType,
        status: QueueItemStatus,
    ) -> Self {
        Self {
            app_id: app_id.into(),
            display_name: display_name.into(),
            installer_type,
            status,
            exit_code: None,
            attempts: 0,
            message: None,
        }
    }
}

/// Aggregate outcome of a queue run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueSummary {
    pub results: Vec<QueueResult>,
    pub aborted: bool,
}

impl QueueSummary {
    pub fn count(&self, status: QueueItemStatus) -> usize {
        self.results
            .iter()
            .filter(|result| result.status == status)
            .count()
    }

    pub fn succeeded(&self) -> usize {
        self.count(QueueItemStatus::Succeeded)
    }

    pub fn reboot_required(&self) -> usize {
        self.count(QueueItemStatus::RebootRequired)
    }

    pub fn failed(&self) -> usize {
        self.count(QueueItemStatus::Failed) + self.count(QueueItemStatus::TimedOut)
    }

    pub fn skipped(&self) -> usize {
        self.count(QueueItemStatus::Skipped)
            + self.count(QueueItemStatus::Cancelled)
            + self.count(QueueItemStatus::DryRun)
    }
}

/// Progress emitted by the queue. The receiver must be drained by the UI.
#[derive(Debug, Clone)]
pub enum QueueEvent {
    Started {
        total: usize,
        dry_run: bool,
    },
    RestorePointCreating,
    RestorePointCreated,
    RestorePointFailed {
        message: String,
    },
    AppStarted {
        app_id: String,
        display_name: String,
        attempt: u32,
        command: String,
    },
    AppRetrying {
        app_id: String,
        attempt: u32,
        exit_code: Option<i32>,
        delay_ms: u64,
        reason: String,
    },
    AppAwaitingKillConsent {
        app_id: String,
        display_name: String,
        processes: Vec<LockingProcess>,
        timeout_ms: u64,
    },
    AppKillingProcesses {
        app_id: String,
        processes: Vec<LockingProcess>,
    },
    AppFinished {
        result: QueueResult,
    },
    Finished {
        summary: QueueSummary,
    },
}

/// Controls accepted while a queue is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueControl {
    /// Consent to terminate the listed processes for one app.
    AllowKill { app_id: String },
    /// Skip an app that has not started yet.
    SkipApp { app_id: String },
    /// Skip the app currently blocking for consent.
    SkipCurrent,
    /// Stop the queue and terminate any running uninstaller.
    Abort,
    /// Re-run a failed application, or skip the current automatic retry wait.
    Retry { app_id: String },
    /// Terminate the hung uninstaller for one application.
    TerminateHung { app_id: String },
}

/// Channels owned by the caller while the queue runs.
pub struct QueueEvents {
    pub events: Receiver<QueueEvent>,
    pub control: Sender<QueueControl>,
}
