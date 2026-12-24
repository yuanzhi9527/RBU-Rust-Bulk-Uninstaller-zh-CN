//! `rbu dead-registry`: find orphaned uninstall keys and remove them safely.

use std::path::PathBuf;

use rbu_core::{
    dead_registry_backup_directory, is_dead_registry_entry, remove_dead_registry_entries,
    requires_elevation, AppEntry, DeadRegistryRemovalResult,
};
use serde::Serialize;

use crate::cli::DeadRegistryArgs;
use crate::commands::unix_seconds;
use crate::context::Context;
use crate::exit::{CommandError, ExitStatus};
use crate::output;

#[derive(Serialize)]
struct EntryView {
    app_id: String,
    display_name: String,
    key_path: String,
    requires_elevation: bool,
}

#[derive(Serialize)]
struct RemovalView {
    app_id: String,
    display_name: String,
    key_path: String,
    backup_path: Option<PathBuf>,
    error: Option<String>,
}

#[derive(Serialize)]
struct DeadRegistryOutput {
    dry_run: bool,
    /// Where the mandatory `.reg` exports go; one folder per run.
    backup_directory: Option<PathBuf>,
    entries: Vec<EntryView>,
    removals: Vec<RemovalView>,
}

pub fn run(args: DeadRegistryArgs, context: &Context) -> Result<ExitStatus, CommandError> {
    let report = context.discovery().discover();
    for failure in &report.failures {
        eprintln!("warning: {}: {}", failure.provider, failure.message);
    }

    let entries: Vec<AppEntry> = report
        .apps
        .into_iter()
        .filter(|app| is_dead_registry_entry(app, context.fs.as_ref()))
        .collect();
    let build = |removals: Vec<RemovalView>| DeadRegistryOutput {
        dry_run: args.dry_run,
        backup_directory: backup_directory(context),
        entries: entries.iter().map(entry_view).collect(),
        removals,
    };

    if entries.is_empty() {
        render(&build(Vec::new()), args.json)?;
        return Ok(ExitStatus::Success);
    }

    if args.dry_run {
        render(&build(Vec::new()), args.json)?;
        return Ok(ExitStatus::Success);
    }

    let Some(backup) = backup_directory(context) else {
        return Err(CommandError::fatal(
            "无法解析 %LOCALAPPDATA% 以保存必需的 .reg 备份；未移除任何内容",
            args.json,
        ));
    };

    // `remove_dead_registry_entries` re-validates every entry and writes the
    // `.reg` export before touching the key, so a failed backup keeps the key.
    let removals = remove_dead_registry_entries(
        &entries,
        context.fs.as_ref(),
        context.registry.as_ref(),
        context.registry_writer.as_ref(),
        context.writer.as_ref(),
        &backup,
    );
    let failed = removals.iter().any(|result| result.error.is_some());
    render(
        &build(removals.iter().map(removal_view).collect()),
        args.json,
    )?;
    Ok(status_for(failed))
}

/// A run where some key could not be removed is a partial success, so scripts
/// can tell it apart from a clean run and from a hard failure.
fn status_for(failed: bool) -> ExitStatus {
    if failed {
        ExitStatus::Partial
    } else {
        ExitStatus::Success
    }
}

/// Both frontends derive the per-run backup folder from the same core rule.
fn backup_directory(context: &Context) -> Option<PathBuf> {
    context
        .paths
        .local_appdata
        .as_ref()
        .map(|root| dead_registry_backup_directory(root, unix_seconds()))
}

fn entry_view(app: &AppEntry) -> EntryView {
    EntryView {
        app_id: app.id.clone(),
        display_name: app.display_name.clone(),
        key_path: key_path(app),
        requires_elevation: requires_elevation(app),
    }
}

fn removal_view(result: &DeadRegistryRemovalResult) -> RemovalView {
    RemovalView {
        app_id: result.app_id.clone(),
        display_name: result.display_name.clone(),
        key_path: result.key_path.clone(),
        backup_path: result.backup_path.clone(),
        error: result.error.clone(),
    }
}

fn key_path(app: &AppEntry) -> String {
    app.registry_key
        .as_ref()
        .map_or_else(String::new, |key| key.path.clone())
}

fn render(output: &DeadRegistryOutput, json: bool) -> Result<(), CommandError> {
    if json {
        return output::print_json(output, true);
    }

    let mut text = String::from("STATUS\tNAME\tKEY\tBACKUP\tERROR\n");
    if output.dry_run || output.removals.is_empty() {
        for entry in &output.entries {
            text.push_str(&format!(
                "已计划\\t{}\\t{}\\t-\\t{}\\n",
                output::cell(&entry.display_name),
                output::cell(&entry.key_path),
                if entry.requires_elevation {
                    "需要提权"
                } else {
                    ""
                },
            ));
        }
    } else {
        for removal in &output.removals {
            text.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\n",
                if removal.error.is_some() {
                    "failed"
                } else {
                    "removed"
                },
                output::cell(&removal.display_name),
                output::cell(&removal.key_path),
                removal
                    .backup_path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "-".into()),
                output::cell(removal.error.as_deref().unwrap_or("")),
            ));
        }
    }

    if output.entries.is_empty() {
        text.push_str("\\n未发现失效的注册表项\\n");
    } else if output.dry_run {
        text.push_str(&format!(
            "\\n{} 个失效注册表项；未删除任何内容（试运行）\\n",
            output.entries.len()
        ));
    } else {
        let failed = output
            .removals
            .iter()
            .filter(|removal| removal.error.is_some())
            .count();
        text.push_str(&format!(
            "\\n已删除 {} 个，失败 {} 个\\n",
            output.removals.len() - failed,
            failed
        ));
    }
    if let Some(directory) = &output.backup_directory {
        text.push_str(&format!("注册表备份：{}\\n", directory.display()));
    }
    output::print_text(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbu_core::{AppSource, RegistryHive, RegistryKey, RegistryView};

    fn entry_output(removals: Vec<RemovalView>) -> DeadRegistryOutput {
        DeadRegistryOutput {
            dry_run: true,
            backup_directory: None,
            entries: vec![EntryView {
                app_id: "app".into(),
                display_name: "App".into(),
                key_path: "Software\\Uninstall\\App".into(),
                requires_elevation: true,
            }],
            removals,
        }
    }

    #[test]
    fn reports_elevation_for_machine_wide_keys_only() {
        let mut machine = AppEntry::new("m", "Machine", AppSource::Registry);
        machine.registry_key = Some(RegistryKey::new(
            RegistryHive::Hklm,
            RegistryView::Native64,
            "Software\\Uninstall\\Machine",
        ));
        assert!(entry_view(&machine).requires_elevation);

        let mut user = AppEntry::new("u", "User", AppSource::Registry);
        user.registry_key = Some(RegistryKey::new(
            RegistryHive::Hkcu,
            RegistryView::Native64,
            "Software\\Uninstall\\User",
        ));
        assert!(!entry_view(&user).requires_elevation);
        assert_eq!(entry_view(&user).key_path, "Software\\Uninstall\\User");
    }

    #[test]
    fn a_missing_key_renders_an_empty_path() {
        let app = AppEntry::new("app", "App", AppSource::Registry);
        assert_eq!(entry_view(&app).key_path, "");
    }

    #[test]
    fn a_partial_removal_reports_partial_success() {
        assert_eq!(status_for(true), ExitStatus::Partial);
        assert_eq!(status_for(false), ExitStatus::Success);
    }

    #[test]
    fn json_keeps_the_documented_shape() {
        let value = serde_json::to_value(entry_output(Vec::new())).unwrap();
        assert_eq!(value["dry_run"], true);
        assert_eq!(value["entries"][0]["app_id"], "app");
        assert_eq!(value["entries"][0]["requires_elevation"], true);
        assert!(value["removals"].as_array().is_some_and(Vec::is_empty));
    }
}
