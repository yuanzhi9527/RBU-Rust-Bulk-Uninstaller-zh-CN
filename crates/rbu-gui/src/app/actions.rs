//! Row and tab actions: applying menu/toolbar commands to the model.
//!
//! Every entry point here is a state transition, not a paint call.

use super::*;

impl RbuApp {
    pub(super) fn apply_selected_popover_action(
        &mut self,
        action: Option<ui::selected_popover::SelectedPopoverAction>,
    ) {
        let Some(action) = action else {
            return;
        };
        match action {
            ui::selected_popover::SelectedPopoverAction::Focus(id) => {
                self.model.focus(&id);
                self.selected_popover.close();
            }
            ui::selected_popover::SelectedPopoverAction::Deselect(id) => {
                self.model.deselect(&id);
                if self.model.selected.is_empty() {
                    self.selected_popover.close();
                }
            }
            ui::selected_popover::SelectedPopoverAction::ClearAll => {
                self.model.clear_selection();
                self.selected_popover.close();
            }
            ui::selected_popover::SelectedPopoverAction::SetSelectedOnly(enabled) => {
                self.model.set_selected_only(enabled);
            }
        }
    }

    pub(super) fn apply_actions(&mut self, ctx: &egui::Context, actions: Vec<RowAction>) {
        for action in actions {
            match action {
                RowAction::ToggleSelection { id, extend } => {
                    if extend {
                        // A Shift+Click on the row is still a row click: it takes the
                        // keyboard back from the search field. Grouped tables extend
                        // across the flattened visible leaf rows only.
                        ctx.memory_mut(|memory| memory.stop_text_input());
                        let leaves = self.visible_leaf_indices();
                        self.model.extend_selection_in(&leaves, &id);
                    } else {
                        self.model.toggle_selection(&id);
                    }
                }
                RowAction::SelectAllFiltered => {
                    self.model.select_all_filtered();
                }
                RowAction::DeselectVisible => {
                    self.model.deselect_visible();
                }
                RowAction::Focus(id) => {
                    // Clicking a row hands the keyboard back to the table, so the
                    // arrows work right after typing in the search field.
                    ctx.memory_mut(|memory| memory.stop_text_input());
                    self.model.focus(&id);
                }
                RowAction::ClearFocus => {
                    self.model.focused = None;
                }
                RowAction::OpenStartupEntry(entry_id) => {
                    self.open_startup_entry(&entry_id);
                }
                RowAction::SetTags { id, tags } => {
                    self.model.set_tags(&id, tags);
                    self.settings_dirty = true;
                }
                RowAction::Sort(key) => {
                    self.model.sort_by(key);
                    self.settings_dirty = true;
                }
                RowAction::VerifySignature(id) => {
                    if self.model.has_uninstaller(&id) && !self.model.is_verifying(&id) {
                        self.model.mark_verifying(&id);
                        let name = self
                            .model
                            .app(&id)
                            .map(|app| app.display_name.clone())
                            .unwrap_or_else(|| id.clone());
                        self.set_status(format!("正在验证 {name} 的签名…"));
                        let _ = self
                            .command_tx
                            .send(GuiCommand::VerifySignature { app_id: id });
                    }
                }
                RowAction::CopyUninstallerDigest(id) => {
                    if self.model.has_uninstaller(&id) {
                        self.set_status("正在计算卸载程序的 SHA-256…");
                        let _ = self
                            .command_tx
                            .send(GuiCommand::CopyUninstallerDigest { app_id: id });
                    }
                }
                RowAction::SearchWeb(id) => {
                    if let Some(app) = self.model.app(&id) {
                        let query = crate::state::view_model::web_search_query(app);
                        let _ = self.command_tx.send(GuiCommand::SearchWeb {
                            query,
                            engine: self.search_engine,
                        });
                    }
                }
                RowAction::EditNote(id) => {
                    if let Some(app) = self.model.app(&id) {
                        let note = self.model.note_for(app).unwrap_or("").to_owned();
                        self.note_editor = Some(NoteEditor {
                            app_id: id,
                            app_name: app.display_name.clone(),
                            text: note,
                            tags: self.model.tags_for(app.id.as_str()),
                            focus_pending: true,
                        });
                    }
                }
                RowAction::Uninstall(id) => {
                    self.open_uninstall(Some(&id));
                }
                RowAction::UninstallQuietly(id) => {
                    self.open_uninstall_quietly(Some(&id));
                }
                RowAction::ForceUninstall(id) => {
                    self.open_force_uninstall(Some(&id));
                }
                RowAction::OpenInstallDir(id) => {
                    let _ = self
                        .command_tx
                        .send(GuiCommand::OpenInstallDir { app_id: id });
                }
                RowAction::OpenRegedit(id) => {
                    let _ = self.command_tx.send(GuiCommand::OpenRegedit { app_id: id });
                }
                RowAction::Copy { label, text } => {
                    ctx.copy_text(text);
                    self.set_status(format!("已将 {label} 复制到剪贴板"));
                }
                RowAction::HideApps(ids) => self.apply_hide(ids),
                RowAction::UnhideApps(ids) => self.apply_unhide(ids),
                RowAction::ToggleProtect(id) => self.apply_protect(&id),
                RowAction::ApplyQuietOverride { app_id, text } => {
                    self.apply_quiet_override(&app_id, &text)
                }
                RowAction::ClearQuietOverride(id) => {
                    self.clear_quiet_override(&id);
                }
                RowAction::RemoveDeadRegistry(id) => {
                    let ids: Vec<String> = if self.model.selected.contains(&id) {
                        self.model
                            .selected
                            .iter()
                            .filter(|selected| self.model.is_dead_registry(selected))
                            .cloned()
                            .collect()
                    } else {
                        vec![id]
                    };
                    self.open_dead_registry_for(ids);
                }
                RowAction::ExportSelected => self.open_export(),
                RowAction::SetColumnVisibility(visibility) => {
                    if self.column_visibility != visibility {
                        self.column_visibility = visibility;
                        self.settings_dirty = true;
                    }
                }
                RowAction::SetColumnWidths(widths) => {
                    if self.column_widths != widths {
                        self.column_widths = widths;
                        self.settings_dirty = true;
                    }
                }
                RowAction::SetGroupBy(group_by) => {
                    if self.group_by != group_by {
                        self.group_by = group_by;
                        self.settings_dirty = true;
                    }
                }
                RowAction::ToggleGroupCollapsed(key) => {
                    if !self.collapsed_groups.remove(&key) {
                        self.collapsed_groups.insert(key);
                    }
                    self.settings_dirty = true;
                }
            }
        }
    }

    /// Visible app indices in flattened display order, skipping group headers
    /// and every app inside a collapsed group. Used by keyboard focus stepping
    /// and Shift+Click range selection.
    pub(super) fn visible_leaf_indices(&mut self) -> Vec<usize> {
        self.refresh_flat_rows();
        self.flat_rows
            .rows()
            .iter()
            .filter_map(|row| match row {
                crate::state::grouping::FlatRow::App(index) => Some(*index),
                crate::state::grouping::FlatRow::Group(_) => None,
            })
            .collect()
    }

    /// Opens the export dialog for the current selection.
    ///
    /// A no-op with an empty selection: every entry point that can call this
    /// disables itself, so reaching here means the selection just went away.
    pub(super) fn open_export(&mut self) {
        let ids: Vec<String> = self.model.selected.iter().cloned().collect();
        if ids.is_empty() {
            self.set_status("选择要导出的一个或多个应用");
            return;
        }
        self.export.begin(ids);
    }

    fn preset_app(app: &rbu_core::AppEntry) -> rbu_core::PresetApp {
        rbu_core::PresetApp {
            id: app.id.clone(),
            name: app.display_name.clone(),
            publisher: app.publisher.clone(),
            source: Some(crate::state::sort::source_label(app.source).to_owned()),
        }
    }

    /// Build the `.rbul` snapshot: selected apps win; otherwise save the app
    /// ids currently visible under the table filters.
    fn current_preset(&self) -> rbu_core::RbulPreset {
        let mut preset = rbu_core::RbulPreset {
            version: rbu_core::RBUL_VERSION,
            name: None,
            filters: rbu_core::PresetFilters::default(),
            apps: Vec::new(),
        };
        if !self.model.selected.is_empty() {
            preset.apps = self
                .model
                .selected
                .iter()
                .filter_map(|id| self.model.app(id))
                .map(Self::preset_app)
                .collect();
        } else {
            preset.filters.ids = self
                .model
                .filtered_indices
                .iter()
                .filter_map(|index| self.model.apps.get(*index))
                .map(|app| app.id.clone())
                .collect();
        }
        preset
    }

    pub(super) fn open_save_preset(&mut self) {
        let preset = self.current_preset();
        if self
            .command_tx
            .send(GuiCommand::SavePreset { preset })
            .is_err()
        {
            self.set_error("引擎工作进程未运行。");
            return;
        }
        self.preset_dialog_open = true;
        self.set_status("选择保存 .rbul 预设的位置…");
    }

    pub(super) fn open_load_preset(&mut self) {
        if self.command_tx.send(GuiCommand::LoadPreset).is_err() {
            self.set_error("引擎工作进程未运行。");
            return;
        }
        self.preset_dialog_open = true;
        self.set_status("选择 .rbul 预设或 .bcul 列表以查看…");
    }

    pub(super) fn apply_loaded_preset(&mut self, loaded: ui::presets_modal::LoadedPreset) {
        let ids: Vec<String> = loaded
            .resolution
            .selected
            .iter()
            .filter_map(|index| self.model.apps.get(*index))
            .map(|app| app.id.clone())
            .collect();
        if ids.is_empty() {
            self.set_status("预设中没有可选择的已安装应用");
            return;
        }
        if self.tab != Tab::Applications {
            self.change_tab(Tab::Applications);
        }
        self.model.show_hidden = false;
        self.model.selected = ids.iter().cloned().collect();
        self.model.focused = ids.first().cloned();
        self.model.recompute();
        self.settings_dirty = true;
        if let Some(first) = ids.first() {
            self.scroll_to_focused = Some(ScrollRequest::centered(first.clone()));
        }
        self.set_status(format!(
            "已应用预设：已选择 {} 个匹配的应用",
            ids.len()
        ));
    }

    pub(super) fn apply_hide(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        self.model.hide_apps(&ids);
        self.settings_dirty = true;
        let count = ids.len();
        self.set_status(if count == 1 {
            "应用已隐藏".to_owned()
        } else {
            format!("已隐藏 {count} 个应用")
        });
    }

    pub(super) fn apply_unhide(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        self.model.unhide_apps(&ids);
        self.settings_dirty = true;
        let count = ids.len();
        self.set_status(if count == 1 {
            "应用已取消隐藏".to_owned()
        } else {
            format!("已取消隐藏 {count} 个应用")
        });
    }

    fn apply_protect(&mut self, id: &str) {
        let protected = self.model.toggle_protected(id);
        self.settings_dirty = true;
        let _ = self.command_tx.send(GuiCommand::SetProtectedIds {
            ids: self.model.protected_ids().iter().cloned().collect(),
        });
        self.set_status(if protected {
            "应用受保护，免于批量卸载"
        } else {
            "已移除保护"
        });
    }

    /// Validates with the same core routine the queue uses, so the preview and
    /// the executed command cannot disagree.
    fn apply_quiet_override(&mut self, app_id: &str, text: &str) {
        match rbu_core::quiet_override_tokens(text) {
            Ok(tokens) if tokens.is_empty() => self.clear_quiet_override(app_id),
            Ok(_) => {
                self.model.set_quiet_override(app_id, text.to_owned());
                self.settings_dirty = true;
                self.set_status("自定义静默参数已保存");
            }
            Err(error) => self.set_error(error),
        }
    }

    fn clear_quiet_override(&mut self, app_id: &str) {
        self.model.clear_quiet_override(app_id);
        if self.quiet_edit.app_id == app_id {
            self.quiet_edit.text.clear();
        }
        self.settings_dirty = true;
        self.set_status("自定义静默参数已清除");
    }

    /// The Hidden tab and the Applications tab share one model; the view flag flips
    /// which side of `hidden` the table, selection, and treemap see.
    pub(super) fn sync_hidden_view(&mut self) {
        let show_hidden = self.tab == Tab::Hidden;
        if self.model.show_hidden != show_hidden {
            self.selected_popover.close();
            self.model.show_hidden = show_hidden;
            self.model.clear_selection();
            self.model.recompute();
        }
    }

    pub(super) fn open_dead_registry_for(&mut self, ids: Vec<String>) {
        let targets: Vec<DeadRegistryTarget> = ids
            .iter()
            .filter(|id| self.model.is_dead_registry(id))
            .filter_map(|id| self.model.app(id))
            .filter_map(|app| {
                DeadRegistryTarget::from_app(app, self.model.dead_registry_install_exists(&app.id))
            })
            .collect();
        self.dead_registry.begin(targets);
    }

    pub(super) fn open_uninstall(&mut self, app_id: Option<&str>) {
        self.open_uninstall_with_quiet_override(app_id, None);
    }

    /// Opens the wizard in Force mode for the selection (or one app). Eligible
    /// apps run; ineligible/protected apps are listed on Review as skipped.
    pub(super) fn open_force_uninstall(&mut self, app_id: Option<&str>) {
        if self.scanning || self.wizard.open {
            return;
        }
        if let Some(app_id) = app_id {
            if !self.model.selected.contains(app_id) {
                self.model.select_only(app_id);
            }
        }
        let (apps, protected_skipped) = self.model.uninstall_candidates();
        if apps.is_empty() {
            if !protected_skipped.is_empty() {
                let names = protected_skipped
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                self.set_error(format!(
                    "受保护的应用无法强制卸载：{names}"
                ));
            } else {
                self.set_error("为强制卸载选择一个或多个应用");
            }
            return;
        }
        let mut eligible = Vec::new();
        let mut force_skipped = Vec::new();
        for app in apps {
            match rbu_core::force_eligibility(&app, false) {
                Ok(()) => eligible.push(app),
                Err(reason) => force_skipped.push(format!(
                    "{} ({})",
                    app.display_name,
                    crate::state::view_model::force_ineligibility_label(reason)
                )),
            }
        }
        if eligible.is_empty() {
            let mut reasons: Vec<String> = protected_skipped
                .iter()
                .map(|name| format!("{name}（受保护）"))
                .collect();
            reasons.extend(force_skipped);
            self.set_error(format!(
                "强制卸载不适用于所选应用：{}",
                reasons.join(", ")
            ));
            return;
        }
        let mut options = self.wizard_options();
        options.mode = UninstallMode::Force;
        self.wizard.open_with_options(eligible, options);
        self.wizard.protected_skipped = protected_skipped;
        self.wizard.force_skipped = force_skipped;
        self.wizard.force_confirmed = false;
    }

    /// Ask the worker to open the folder picker for directory uninstall.
    pub(super) fn request_directory_uninstall(&mut self) {
        if self.scanning || self.wizard.open || self.directory_dialog_open {
            return;
        }
        if self
            .command_tx
            .send(GuiCommand::PickDirectoryToUninstall)
            .is_err()
        {
            self.set_error("引擎工作进程未运行。");
        } else {
            self.directory_dialog_open = true;
        }
    }

    /// Open the Force wizard for a portable program folder (or an exe inside
    /// it) that has no installed-app entry: the folder itself is deleted and
    /// leftovers are scanned afterwards, like BCU's directory target.
    pub(super) fn open_directory_uninstall(&mut self, path: &std::path::Path) {
        if self.scanning || self.wizard.open {
            return;
        }
        let app = match rbu_core::app_entry_from_directory(
            path,
            &rbu_core::RealFileSystem,
            &rbu_core::SystemPaths::detect(),
        ) {
            Ok(app) => app,
            Err(error) => {
                self.set_error(error.to_string());
                return;
            }
        };
        if let Err(reason) = rbu_core::force_eligibility(&app, false) {
            self.set_error(format!(
                "无法从目录卸载 {}：{}",
                app.display_name,
                crate::state::view_model::force_ineligibility_label(reason)
            ));
            return;
        }
        let mut options = self.wizard_options();
        options.mode = UninstallMode::Force;
        self.wizard.open_with_options(vec![app], options);
        self.wizard.protected_skipped = Vec::new();
        self.wizard.force_skipped = Vec::new();
        self.wizard.force_confirmed = false;
    }

    /// Opens the uninstall wizard with Quiet mode enabled for this run only;
    /// the saved preference is never mutated by this entry point.
    pub(super) fn open_uninstall_quietly(&mut self, app_id: Option<&str>) {
        self.open_uninstall_with_quiet_override(app_id, Some(true));
    }

    fn open_uninstall_with_quiet_override(
        &mut self,
        app_id: Option<&str>,
        quiet_override: Option<bool>,
    ) {
        if self.scanning || self.wizard.open {
            return;
        }
        if let Some(app_id) = app_id {
            if !self.model.selected.contains(app_id) {
                self.model.select_only(app_id);
            }
        }
        // Protection is enforced at the one place a queue is created, so no
        // caller (menu, Delete key, inspector, header) can bypass it.
        let (apps, skipped) = self.model.uninstall_candidates();
        if apps.is_empty() {
            if !skipped.is_empty() {
                let names = skipped
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                self.set_error(format!("受保护的应用未加入队列：{names}"));
            }
            return;
        }
        let mut options = self.wizard_options();
        if let Some(quiet) = quiet_override {
            options.quiet = quiet;
        }
        self.wizard.open_with_options(apps, options);
        self.wizard.protected_skipped = skipped;
    }

    pub(super) fn change_tab(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.settings_dirty = true;
        // Drop any Treemap/table hover hand-off from the previous view so the
        // first frame of the new tab cannot highlight a stale tile or row.
        self.hover_sync = HoverSync::default();
        self.selected_popover.close();
        self.sync_hidden_view();
        if tab == Tab::Startup && self.startup.listing.is_none() && !self.startup.loading {
            // Boot-column prefetch after AppsLoaded usually already loaded or
            // started loading the listing; only ask when it has not happened.
            self.request_startup_load();
        }
    }

    /// Opens `app_id` from the Startup tab: Applications, row revealed, Inspector
    /// open.
    ///
    /// A startup entry links to an app that the current search, a chip or the
    /// hidden flag may be hiding, so the model clears those itself. A missing app
    /// means the last scan no longer lists it, which is reported instead of
    /// switching to a table that cannot show it.
    pub(super) fn go_to_app(&mut self, app_id: &str) {
        if self.tab != Tab::Applications {
            self.change_tab(Tab::Applications);
        }
        let Some(reveal) = self.model.reveal(app_id) else {
            self.set_error("该应用已不在列表中。请重新扫描以刷新。");
            return;
        };
        self.settings_dirty = true;
        let name = self
            .model
            .app(app_id)
            .map(|app| app.display_name.clone())
            .unwrap_or_else(|| app_id.to_owned());
        self.scroll_to_focused = Some(ScrollRequest::centered(app_id.to_owned()));
        if reveal.adjusted_filters {
            self.set_status(format!("正在显示 {name} · 已清除筛选以显示它"));
        } else {
            self.set_status(format!("正在显示 {name}"));
        }
    }

    /// Opens `entry_id` from the Applications Boot pill or Inspector: Startup,
    /// conflicting filters relaxed, row focused, Inspector open.
    pub(super) fn open_startup_entry(&mut self, entry_id: &str) {
        if self.tab != Tab::Startup {
            self.change_tab(Tab::Startup);
        }
        let Some(reveal) = self.startup.reveal_entry(entry_id) else {
            self.set_error("该启动项已不在列表中。请重新加载启动项管理器。");
            return;
        };
        if reveal.adjusted_filters {
            self.set_status(format!(
                "正在显示 {} · 已清除筛选以显示它",
                reveal.name
            ));
        } else {
            self.set_status(format!("正在显示 {}", reveal.name));
        }
    }

    /// Worker-reported drops and window targets become selection + focus only;
    /// RBU never auto-uninstalls from targeting or drag-and-drop.
    pub(super) fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<std::path::PathBuf> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        if self
            .command_tx
            .send(GuiCommand::ResolveDroppedPaths { paths: dropped })
            .is_err()
        {
            self.set_error("引擎工作进程未运行。");
        } else {
            self.set_status("正在查找拖放的 .lnk 或文件夹对应的应用…");
        }
    }

    /// Capture the window under the OS cursor on the worker thread.
    pub(super) fn capture_window_target(&mut self) {
        self.target_drag_active = false;
        if self
            .command_tx
            .send(GuiCommand::ResolveWindowTarget)
            .is_err()
        {
            self.set_error("引擎工作进程未运行。");
        } else {
            self.set_status("正在读取光标下的窗口…");
        }
    }

    /// Select/focus/reveal one or more matched apps, clear view filters that
    /// hide them, scroll to the first, and open the Inspector.
    pub(super) fn focus_matched_apps(&mut self, ids: &[String]) {
        let mut unique: Vec<String> = Vec::new();
        for id in ids {
            if self.model.app(id).is_some() && !unique.contains(id) {
                unique.push(id.clone());
            }
        }
        let Some(first) = unique.first().cloned() else {
            return;
        };
        if self.tab != Tab::Applications {
            self.change_tab(Tab::Applications);
        }
        if self.model.reveal(&first).is_none() {
            self.set_error("该应用已不在列表中。请重新扫描以刷新。");
            return;
        }
        let hidden: Vec<String> = unique
            .iter()
            .filter(|id| self.model.is_hidden(id))
            .cloned()
            .collect();
        if !hidden.is_empty() {
            self.model.unhide_apps(&hidden);
        }
        self.model.show_hidden = false;
        self.model.selected = unique.iter().cloned().collect();
        self.model.focused = Some(first.clone());
        self.model.recompute();
        self.settings_dirty = true;
        self.scroll_to_focused = Some(ScrollRequest::centered(first.clone()));
        let count = unique.len();
        if count > 1 {
            self.set_status(format!("{count} 个匹配的应用"));
        } else {
            let name = self
                .model
                .app(&first)
                .map(|app| app.display_name.clone())
                .unwrap_or(first);
            self.set_status(format!("正在显示 {name}"));
        }
    }

    pub(super) fn restart_elevated(&mut self) {
        self.flush_persist(true);
        let state = RestartState {
            tab: self.tab,
            search: self.model.search.clone(),
            filters: self.model.filters.clone(),
            sort: self.model.sort.clone(),
            theme: self.theme,
            selected: self.model.selected.iter().cloned().collect(),
            focused: self.model.focused.clone(),
            wizard: self.wizard.open.then(|| WizardResume {
                app_ids: self.wizard.apps.iter().map(|app| app.id.clone()).collect(),
                step: self.wizard.step,
                options: self.wizard.options.clone(),
            }),
        };
        if self
            .command_tx
            .send(GuiCommand::RestartElevated { state })
            .is_err()
        {
            self.set_error("引擎工作进程未运行");
        }
    }
}
