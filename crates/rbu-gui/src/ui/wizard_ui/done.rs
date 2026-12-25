//! Done state: the result statistic grid and closing actions.

use super::*;

fn stat(ui: &mut Ui, label: &str, value: usize, tone: Tone) {
    // Shrink with the column instead of forcing a 120px floor that widens
    // the whole wizard past a narrow window.
    let min_width = (ui.available_width() - 20.0).clamp(0.0, 120.0);
    let tokens = *theme::tokens(ui);
    egui::Frame::new()
        .fill(tokens.sunken)
        .stroke(egui::Stroke::new(1.0, tokens.border))
        .corner_radius(6)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(min_width);
            ui.label(
                RichText::new(value.to_string())
                    .font(egui::FontId::new(18.0, theme::semibold_family()))
                    .color(crate::ui::tone_color(ui, tone)),
            );
            ui.label(RichText::new(label).size(11.0).color(tokens.text_muted));
        });
}

pub(super) fn show(
    ui: &mut Ui,
    wizard: &mut WizardState,
    commands: &Sender<GuiCommand>,
    elevated: bool,
    dead: &BTreeSet<String>,
) -> Option<Vec<String>> {
    let tokens = *theme::tokens(ui);
    let mut remove_dead = None;
    // Cloned: the opt-in action below mutates the wizard while the report is
    // still being rendered.
    if let Some(report) = wizard.cleanup.clone() {
        let recycled = report
            .results
            .iter()
            .filter(|result| result.status == CleanupStatus::Recycled)
            .count();
        let cleaned = report
            .results
            .iter()
            .filter(|result| result.status == CleanupStatus::Cleaned)
            .count();
        let scheduled = report.scheduled_on_reboot();
        let failed = report
            .results
            .iter()
            .filter(|result| result.status == CleanupStatus::Failed)
            .count();
        section_title(ui, "清理报告");
        ui.add_space(6.0);
        ui.columns(4, |columns| {
            stat(&mut columns[0], "已删除", cleaned, Tone::Success);
            stat(&mut columns[1], "已回收至回收站", recycled, Tone::Success);
            stat(
                &mut columns[2],
                "已安排重启时删除",
                scheduled,
                if scheduled > 0 {
                    Tone::Warning
                } else {
                    Tone::Neutral
                },
            );
            stat(
                &mut columns[3],
                "失败",
                failed,
                if failed > 0 {
                    Tone::Danger
                } else {
                    Tone::Neutral
                },
            );
        });
        if scheduled > 0 {
            ui.add_space(6.0);
            notice(
                ui,
                Tone::Warning,
                &format!(
                    "{scheduled} 个被锁定的项目将在下次重启时移除。RBU 不会自动重启。"
                ),
            );
        }
        if let Some(directory) = &report.backup_directory {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("注册表备份：{}", directory.display()))
                        .size(11.0)
                        .color(tokens.text_muted),
                );
                if secondary_button(ui, "打开备份文件夹")
                    .on_hover_text("在资源管理器中打开备份文件夹")
                    .clicked()
                {
                    let _ = commands.send(GuiCommand::OpenFolder {
                        path: directory.clone(),
                    });
                }
            });
        }
        if report.aborted {
            ui.add_space(6.0);
            notice(
                ui,
                Tone::Danger,
                "清理在删除候选项之前已中止。请检查备份目录和权限。",
            );
        }
        ui.add_space(8.0);
        // Locked leftovers are the one failure a reboot fixes, so the Done
        // screen offers it explicitly, with the elevation it needs.
        let locked: Vec<String> = wizard
            .locked_leftovers()
            .iter()
            .map(|candidate| candidate.id.clone())
            .collect();
        if !locked.is_empty() {
            let count = locked.len();
            card(ui, |ui| {
                ui.label(theme::semibold("被锁定的文件仍可删除", 12.0));
                ui.label(
                    RichText::new(format!(
                        "已跳过 {count} 个被锁定的残留项，因为有运行中的进程正占用它们。请以管理员身份启用\"重启时删除被锁定的项目\"后重试；Windows 只会在下次重启后移除它们。"
                    ))
                    .size(11.0)
                    .color(tokens.text_muted),
                );
                if !elevated {
                    ui.add_space(4.0);
                    notice(
                        ui,
                        Tone::Warning,
                        "需要管理员权限。以管理员身份重启 RBU，才能将这些项目安排为重启时删除。",
                    );
                }
                ui.add_space(6.0);
                let label = format!("将 {count} 个锁定文件安排为重启时删除");
                let clicked = ui
                    .add_enabled_ui(elevated && !wizard.cleanup_pending, |ui| {
                        secondary_button(ui, label)
                    })
                    .inner
                    .clicked();
                if clicked
                    && wizard.begin_reboot_schedule()
                    && commands
                        .send(GuiCommand::Cleanup {
                            candidate_ids: locked,
                            backup_registry: false,
                            allow_risky: false,
                            delete_on_reboot: true,
                        })
                        .is_err()
                {
                    // The worker channel is gone: clear the spinner instead of
                    // leaving the action looking busy forever.
                    wizard.on_cleanup_failure("引擎工作进程未运行".to_owned());
                }
                if wizard.cleanup_pending {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new("正在安排重启时删除…")
                                .size(11.0)
                                .color(tokens.text_muted),
                        );
                    });
                }
            });
        }
        if !report.results.is_empty() {
            card(ui, |ui| {
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    egui::Grid::new("cleanup-results")
                        .num_columns(3)
                        .spacing([12.0, 4.0])
                        .max_col_width((ui.available_width() * 0.55).max(80.0))
                        .show(ui, |ui| {
                            for result in &report.results {
                                badge(
                                    ui,
                                    cleanup_status_label(result.status),
                                    cleanup_status_tone(result.status),
                                    &result.message,
                                );
                                ui.label(
                                    RichText::new(result.kind.label())
                                        .size(11.0)
                                        .color(tokens.text_muted),
                                );
                                ui.add(
                                    egui::Label::new(&result.display).truncate(),
                                )
                                .on_hover_text(&result.display);
                                ui.end_row();
                            }
                        });
                });
            });
        }
    } else {
        let succeeded = wizard
            .results
            .iter()
            .filter(|result| {
                matches!(
                    result.status,
                    QueueItemStatus::Succeeded | QueueItemStatus::RebootRequired
                )
            })
            .count();
        let failed = wizard
            .results
            .iter()
            .filter(|result| {
                matches!(
                    result.status,
                    QueueItemStatus::Failed | QueueItemStatus::TimedOut | QueueItemStatus::Skipped
                )
            })
            .count();
        section_title(ui, "卸载摘要");
        ui.add_space(6.0);
        ui.columns(2, |columns| {
            stat(&mut columns[0], "成功", succeeded, Tone::Success);
            stat(
                &mut columns[1],
                "失败",
                failed,
                if failed > 0 {
                    Tone::Danger
                } else {
                    Tone::Neutral
                },
            );
        });
        if wizard.aborted {
            ui.add_space(6.0);
            notice(ui, Tone::Warning, "队列已中止。");
        }
        let failures: Vec<_> = wizard
            .results
            .iter()
            .filter(|result| {
                matches!(
                    result.status,
                    QueueItemStatus::Failed | QueueItemStatus::TimedOut | QueueItemStatus::Skipped
                )
            })
            .collect();
        if !failures.is_empty() {
            ui.add_space(8.0);
            card(ui, |ui| {
                for result in failures {
                    ui.label(
                        RichText::new(format!(
                            "{}: {}",
                            result.display_name,
                            result.message.as_deref().unwrap_or("failed")
                        ))
                        .size(12.0)
                        .color(tokens.danger),
                    );
                }
            });
        }
    }
    ui.add_space(10.0);
    // Footer anchored to the visible width, not the content's desired
    // width, so 关闭 stays on screen at any window size.
    ui.set_max_width(ui.available_width());
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if primary_button(ui, "关闭").clicked() {
            wizard.close();
        }
        let dead_failed = wizard.dead_registry_failed_ids(dead);
        if !dead_failed.is_empty() {
            let label = dead_action_label(dead_failed.len());
            if secondary_button(ui, label).clicked() {
                wizard.close();
                remove_dead = Some(dead_failed);
            }
        }
    });
    remove_dead
}
