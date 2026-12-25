//! Modal and dialog coordination: every overlay is painted after the main
//! workspace so a dialog always owns the frame it opens in.

use super::*;

impl RbuApp {
    /// Paints the tool dialogs, notes, the startup confirmation, history, and
    /// the update prompt. Returns nothing: each dialog folds its own result
    /// back into app state.
    pub(super) fn show_overlays(&mut self, ctx: &egui::Context) {
        if !self.onboarding_completed {
            let onboarding = ui::onboarding::show(
                ctx,
                &mut self.onboarding,
                &mut self.wizard_prefs.quiet,
                &mut self.wizard_prefs.restore_point,
                &mut self.show_treemap,
                &mut self.classic_bcu_row_tint,
            );
            if onboarding.dirty || onboarding.completed {
                self.settings_dirty = true;
            }
            if onboarding.completed {
                self.onboarding_completed = true;
            }
            let drop_hover = ctx.input(|input| !input.raw.hovered_files.is_empty());
            ui::target_picker::show(ctx, self.target_drag_active, drop_hover);
            return;
        }
        let tool_restart = if self.wizard.open {
            false
        } else {
            ui::tools::show(
                ctx,
                &mut self.tools,
                &self.command_tx,
                self.elevated,
                self.apps_loaded && !self.scanning,
            )
        };
        if tool_restart {
            self.restart_elevated();
        }

        let dead_restart = ui::dead_registry::show(
            ctx,
            &mut self.dead_registry,
            &self.command_tx,
            self.elevated,
            self.apps_loaded && !self.scanning,
        );
        if dead_restart {
            self.restart_elevated();
        }

        if let Some((app_id, note, tags)) = ui::notes::show(ctx, &mut self.note_editor) {
            self.model.set_note(&app_id, note);
            self.model.set_tags(&app_id, tags);
            self.settings_dirty = true;
            self.status = Some(StatusMessage {
                text: "自定义备注和标签已保存".into(),
                error: false,
                at: Instant::now(),
            });
        }
        ui::startup::show_delete_confirm(ctx, &mut self.startup, &self.command_tx);
        if let Some(history) = self.history.as_mut() {
            ui::history::show(
                ctx,
                &mut self.history_ui,
                history,
                &self.command_tx,
                self.wizard.open,
            );
        }
        ui::export::show(ctx, &mut self.export, &self.command_tx);
        let preset_apply = {
            let apps = &self.model.apps;
            ui::presets_modal::show(ctx, &mut self.preset_modal, apps).apply
        };
        if let Some(loaded) = preset_apply {
            self.apply_loaded_preset(loaded);
        }
        ui::update::show(ctx, &mut self.update_ui, &self.command_tx);
        let settings = ui::settings_modal::show(
            ctx,
            &mut self.settings_modal_open,
            &mut self.wizard_prefs,
            &mut self.classic_bcu_row_tint,
            &mut self.search_engine,
            &mut self.custom_portable_folders,
            self.portable_folder_dialog_open,
            &mut self.parallel_non_msi,
            &mut self.pre_uninstall_command,
            &mut self.post_uninstall_command,
            &mut self.flash_taskbar,
            &mut self.completion_chime,
            self.pending_theme.unwrap_or(self.theme),
        );
        if settings.dirty {
            self.wizard_prefs = settings.preferences;
            self.classic_bcu_row_tint = settings.classic_bcu_row_tint;
            self.search_engine = settings.search_engine;
            self.parallel_non_msi = settings.parallel_non_msi;
            self.pre_uninstall_command = settings.pre_uninstall_command;
            self.post_uninstall_command = settings.post_uninstall_command;
            self.flash_taskbar = settings.flash_taskbar;
            self.completion_chime = settings.completion_chime;
            self.settings_dirty = true;
            if settings.theme != self.pending_theme.unwrap_or(self.theme) {
                self.pending_theme = Some(settings.theme);
                ctx.request_repaint();
            }
        }
        if settings.folders_changed {
            self.settings_dirty = true;
            if self
                .command_tx
                .send(GuiCommand::UpdatePortableFolders {
                    folders: self.custom_portable_folders.clone(),
                })
                .is_err()
            {
                self.set_error("引擎工作进程未运行。");
            }
        }
        if settings.add_folder && !self.portable_folder_dialog_open {
            if self
                .command_tx
                .send(GuiCommand::PickPortableFolder)
                .is_err()
            {
                self.set_error("引擎工作进程未运行。");
            } else {
                self.portable_folder_dialog_open = true;
            }
        }
        if let Some(path) = self.pending_directory_uninstall.clone() {
            let mut action: Option<bool> = None;
            let close = ui::modal::show(
                ctx,
                egui::Id::new("rbu-directory-uninstall-offer"),
                "从目录卸载",
                480.0,
                |_| {},
                |ui| {
                    ui.label("没有已安装的应用与拖放的项目匹配。它可能是绿色软件（便携版），没有已安装条目。");
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(path.display().to_string())
                            .size(12.0)
                            .monospace(),
                    );
                    ui.add_space(6.0);
                    ui.label("可以改为从目录卸载：删除该目录（移到回收站），然后扫描快捷方式、AppData、注册表和启动项残留。下一步会再次确认。");
                    ui::modal::footer(ui, |ui| {
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui::danger_button(ui, "从目录卸载…").clicked() {
                                    action = Some(true);
                                }
                                if ui::ghost_button(ui, "取消").clicked() {
                                    action = Some(false);
                                }
                            },
                        );
                    });
                },
            );
            match action {
                Some(true) => {
                    self.pending_directory_uninstall = None;
                    self.open_directory_uninstall(&path);
                }
                Some(false) => self.pending_directory_uninstall = None,
                None if close => self.pending_directory_uninstall = None,
                None => {}
            }
        }
        let other_overlay = !self.onboarding_completed
            || self.pending_directory_uninstall.is_some()
            || self.wizard.open
            || self.wizard.consent.is_some()
            || self.note_editor.is_some()
            || !self.startup.delete_targets.is_empty()
            || self.dead_registry.open
            || self.update_ui.open
            || self.history_ui.open
            || self.export.open
            || self.settings_modal_open
            || self.preset_modal.open
            || self.preset_dialog_open
            || self.tools.modal_open();
        if other_overlay {
            self.selected_popover.close();
        } else {
            let action = ui::selected_popover::show(
                ctx,
                &mut self.selected_popover,
                &self.model,
                &mut self.icons,
                &self.icon_service.requests,
            );
            self.apply_selected_popover_action(action);
        }
        let drop_hover = ctx.input(|input| !input.raw.hovered_files.is_empty());
        ui::target_picker::show(ctx, self.target_drag_active, drop_hover);
    }
}
