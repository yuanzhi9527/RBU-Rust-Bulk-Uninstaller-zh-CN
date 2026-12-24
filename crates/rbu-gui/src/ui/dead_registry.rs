//! Confirmation and result dialog for dead uninstall registry keys.

use egui::{Align, Id, Layout, RichText, ScrollArea, Stroke};

use crate::state::dead_registry::DeadRegistryState;
use crate::state::view_model::format_size;
use crate::theme;
use crate::ui::{danger_button, ghost_button, hairline, notice, secondary_button, Tone};
use crate::worker::GuiCommand;

/// Shows the dead-registry dialog. Returns `true` when a restart as admin was requested.
pub fn show(
    ctx: &egui::Context,
    state: &mut DeadRegistryState,
    commands: &std::sync::mpsc::Sender<GuiCommand>,
    elevated: bool,
    can_remove: bool,
) -> bool {
    if !state.open {
        return false;
    }
    let tokens = theme::tokens_for(ctx.style_of(ctx.theme()).visuals.dark_mode);
    let frame = egui::Frame::new()
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(8)
        .inner_margin(16.0);
    let mut restart = false;
    let modal = egui::Modal::new(Id::new("rbu-dead-registry-modal"))
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(128))
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.horizontal(|ui| {
                let title = if state.targets.len() == 1 {
                    "删除失效的注册表条目"
                } else {
                    "删除失效的注册表条目"
                };
                // Modal titles are 16 semibold, matching the update modal.
                ui.label(theme::semibold(title, 16.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if state.busy {
                        ui.spinner();
                    }
                });
            });
            ui.add_space(6.0);

            let total: u64 = state
                .targets
                .iter()
                .filter_map(|target| target.size_bytes)
                .sum();
            let cleared = if total > 0 {
                format!(
                    "Windows 为这些条目报告 {}。删除这些注册表项可清除该痕迹。",
                    format_size(Some(total))
                )
            } else {
                "删除这些项会将这些条目从已安装应用列表中清除。".into()
            };
            ui.label(
                RichText::new(cleared)
                    .size(12.0)
                    .color(tokens.text_muted),
            );
            ui.add_space(8.0);

            // Recessed well: opaque border, radius 6. A well never sits directly on
            // the canvas, and modal bodies are cards.
            egui::Frame::new()
                .fill(tokens.well)
                .stroke(Stroke::new(1.0, tokens.border))
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ScrollArea::vertical()
                        .max_height(180.0)
                        .show(ui, |ui| {
                            for target in &state.targets {
                                ui.label(
                                    RichText::new(&target.display_name)
                                        .size(12.5)
                                        .color(tokens.text),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&target.key_path)
                                            .monospace()
                                            .size(11.5)
                                            .color(tokens.text_muted),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&target.key_path);
                                ui.add_space(6.0);
                            }
                        });
                });

            let hklm = state.targets.iter().any(|target| target.requires_elevation);
            if hklm && !elevated {
                ui.add_space(4.0);
                notice(
                    ui,
                    Tone::Warning,
                    "删除全机范围的 HKLM 注册表条目需要管理员权限",
                );
                if secondary_button(ui, "以管理员身份重启").clicked() {
                    restart = true;
                }
            }

            if state.targets.iter().any(|target| target.install_location_exists) {
                ui.add_space(6.0);
                notice(
                    ui,
                    Tone::Neutral,
                    "安装文件夹仍然存在。仅删除注册表键；文件不受影响。",
                );
            }

            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "删除该键之前，会将带时间戳的 .reg 备份写入 %LOCALAPPDATA%\\\\rbu\\\\backups\\\\。",
                )
                .size(11.5)
                .color(tokens.text_muted),
            );

            if state.busy {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("正在删除条目并写入备份…")
                        .size(12.0)
                        .color(tokens.text_muted),
                );
            } else if let Some(results) = &state.results {
                ui.add_space(8.0);
                hairline(ui, tokens.divider);
                ui.add_space(8.0);
                let removed = state.removed_count();
                notice(
                    ui,
                    if removed == results.len() {
                        Tone::Success
                    } else {
                        Tone::Warning
                    },
                    &format!("已移除 {} 个条目中的 {removed} 个。", results.len()),
                );
                for result in results.iter().filter(|result| result.error.is_some()) {
                    if let Some(error) = &result.error {
                        ui.label(
                            RichText::new(format!("{}: {error}", result.display_name))
                                .size(11.5)
                                .color(tokens.danger),
                        );
                    }
                }
                if let Some(directory) = state.backup_dir() {
                    ui.add_space(6.0);
                    if secondary_button(ui, "打开备份文件夹").clicked() {
                        commands
                            .send(GuiCommand::OpenFolder { path: directory })
                            .ok();
                    }
                }
            }

            if let Some(error) = &state.error {
                ui.add_space(6.0);
                notice(ui, Tone::Danger, error);
            }

            // Pinned footer: the confirmation actions never scroll with the body.
            ui.add_space(10.0);
            hairline(ui, tokens.divider);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if state.results.is_some() {
                        if ghost_button(ui, "关闭").clicked() {
                            state.close();
                        }
                    } else {
                        let label = if state.targets.len() == 1 {
                            "删除条目"
                        } else {
                            "删除条目"
                        };
                        let enabled = (elevated || !hklm)
                            && can_remove
                            && !state.busy
                            && !state.targets.is_empty();
                        if ui
                            .add_enabled_ui(enabled, |ui| danger_button(ui, label))
                            .inner
                            .clicked()
                        {
                            if let Some(ids) = state.begin_remove(elevated) {
                                if commands
                                    .send(GuiCommand::RemoveDeadRegistryEntries { app_ids: ids })
                                    .is_err()
                                {
                                    state.on_failed("工作进程未运行。".into());
                                }
                            }
                        }
                        if ui
                            .add_enabled_ui(!state.busy, |ui| ghost_button(ui, "取消"))
                            .inner
                            .clicked()
                        {
                            state.close();
                        }
                    }
                });
            });
        });

    if modal.should_close() && !state.busy {
        state.close();
    }
    restart
}

#[cfg(test)]
mod tests {
    use super::show;
    use crate::state::dead_registry::{DeadRegistryState, DeadRegistryTarget};
    use crate::test_support::{
        clipped_text, hairline_rects, is_opaque, paint, rects_with_radius, text_color, texts,
        THEMES,
    };
    use std::sync::mpsc;

    fn target() -> DeadRegistryTarget {
        DeadRegistryTarget {
            app_id: "dead:alpha".into(),
            display_name: "Alpha Suite".into(),
            key_path: r"HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\Alpha".into(),
            size_bytes: Some(1024),
            install_location_exists: false,
            requires_elevation: true,
        }
    }

    /// Painted audit: 460px radius-8 surface card, 16 semibold title, a sunken
    /// well for the entries, an opaque footer hairline, and 28px footer buttons.
    #[test]
    fn dead_registry_modal_matches_the_modal_spec_in_both_themes() {
        for theme_setting in THEMES {
            let mut state = DeadRegistryState::default();
            state.begin(vec![target()]);
            let (commands, _rx) = mpsc::channel();
            let shapes = paint(900.0, 700.0, theme_setting, |ui| {
                show(ui.ctx(), &mut state, &commands, true, true);
            });

            let cards = rects_with_radius(&shapes, 8);
            assert!(
                cards.iter().any(|rect| (rect.width() - 492.0).abs() <= 2.0),
                "{theme_setting:?}: no 460px radius-8 modal card, got {cards:?}"
            );
            assert!(
                !rects_with_radius(&shapes, 6).is_empty(),
                "{theme_setting:?}: the entry well is missing"
            );

            let hairlines = hairline_rects(&shapes);
            assert!(
                !hairlines.is_empty(),
                "{theme_setting:?}: the pinned footer hairline is missing"
            );
            for (rect, color) in hairlines {
                assert!(
                    is_opaque(color),
                    "{theme_setting:?}: translucent hairline {color:?} at {rect:?}"
                );
            }

            let title = texts(&shapes)
                .into_iter()
                .find(|(text, _)| text == "Remove dead registry entry")
                .expect("modal title painted");
            assert!(
                title.1.height() > 16.0,
                "{theme_setting:?}: the title is a pre-redesign 13px, {:.1}px tall",
                title.1.height()
            );

            for label in ["Remove entry", "Cancel"] {
                assert!(
                    text_color(&shapes, label).is_some(),
                    "{theme_setting:?}: {label} is missing from the pinned footer"
                );
            }
            assert!(
                clipped_text(&shapes).is_empty(),
                "{theme_setting:?}: clipped text in the dead-registry modal"
            );
        }
    }
}
