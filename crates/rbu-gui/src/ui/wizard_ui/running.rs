//! Progress stage: fraction, progress bar, log, and per-app results.

use super::*;

const LOG_COPY_CONFIRMATION: std::time::Duration = std::time::Duration::from_millis(1500);

/// Detail line for one result: the installer message when present, otherwise
/// the exit code. A launch that never produced a process has neither, and the
/// cell stays empty instead of printing `None`.
fn result_detail(result: &QueueResult) -> String {
    if let Some(message) = result
        .message
        .as_deref()
        .filter(|message| !message.is_empty())
    {
        return message.to_owned();
    }
    match result.exit_code {
        Some(code) => format!("退出码 {code}"),
        None => String::new(),
    }
}

pub(super) fn show(
    ui: &mut Ui,
    wizard: &mut WizardState,
    commands: &Sender<GuiCommand>,
    dead: &BTreeSet<String>,
) -> Option<Vec<String>> {
    let tokens = *theme::tokens(ui);
    let queue_finished = wizard.queue_finished();
    let mut remove_dead = None;
    let fraction = if wizard.total == 0 {
        0.0
    } else {
        (wizard.finished as f32 / wizard.total as f32).clamp(0.0, 1.0)
    };
    ui.label(theme::semibold(
        format!("正在卸载第 {} 个，共 {} 个", wizard.finished, wizard.total),
        13.0,
    ));
    ui.add_space(4.0);
    ui.add(egui::ProgressBar::new(fraction).text(format!(
        "已完成 {} / {} 个应用",
        wizard.finished, wizard.total
    )));
    ui.add_space(6.0);
    if !queue_finished {
        ui.horizontal(|ui| {
            let abort = ui.push_id("wizard-abort-queue", |ui| {
                danger_button(ui, "中止").on_hover_text("停止当前操作并取消其余应用")
            });
            if abort.inner.clicked() {
                let _ = commands.send(GuiCommand::QueueControl(QueueControl::Abort));
            }
            if !wizard.is_force()
                && secondary_button(ui, "跳过当前")
                    .on_hover_text("跳过当前正在运行的应用")
                    .clicked()
            {
                let _ = commands.send(GuiCommand::QueueControl(QueueControl::SkipCurrent));
            }
        });
    }
    if wizard.queue_running {
        let mut retry_target: Option<String> = None;
        let mut terminate_target: Option<String> = None;
        ui.add_space(6.0);
        egui::Frame::new()
            .fill(tokens.surface)
            .stroke(egui::Stroke::new(1.0, tokens.border))
            .corner_radius(6)
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                for app_id in wizard.active_running_apps.clone() {
                    let name = wizard.app_display_name(&app_id).to_owned();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("运行中：{name}"))
                                .size(12.0)
                                .color(tokens.text),
                        );
                        if wizard.can_terminate_app(&app_id) {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let response = danger_button(ui, "终止卡死进程").on_hover_text(
                                    "若当前卸载程序卡住，协作式地结束它",
                                );
                                response.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        ui.is_enabled(),
                                        format!("终止卡死的 {name}"),
                                    )
                                });
                                if response.clicked() {
                                    terminate_target = Some(app_id.clone());
                                }
                            });
                        }
                    });
                }
                for app_id in wizard.retrying_apps.clone() {
                    let name = wizard.app_display_name(&app_id).to_owned();
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("等待重试：{name}"))
                                .size(12.0)
                                .color(tokens.text),
                        );
                        if wizard.can_retry_app(&app_id) {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let response = secondary_button(ui, "重试")
                                    .on_hover_text("立即唤醒自动重试等待");
                                response.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::WidgetType::Button,
                                        ui.is_enabled(),
                                        format!("重试 {name}"),
                                    )
                                });
                                if response.clicked() {
                                    retry_target = Some(app_id.clone());
                                }
                            });
                        }
                    });
                }
                let failed: Vec<(String, String)> = wizard
                    .results
                    .iter()
                    .filter(|result| wizard.can_retry_app(&result.app_id))
                    .map(|result| (result.app_id.clone(), result.display_name.clone()))
                    .collect();
                for (app_id, name) in failed {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("失败：{name}"))
                                .size(12.0)
                                .color(tokens.danger),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let response = secondary_button(ui, "重试").on_hover_text(
                                "将此失败的应用重新加入队列（手动重试次数有限）",
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::WidgetType::Button,
                                    ui.is_enabled(),
                                    format!("重试 {name}"),
                                )
                            });
                            if response.clicked() {
                                retry_target = Some(app_id.clone());
                            }
                        });
                    });
                }
            });
        if let Some(app_id) = retry_target {
            wizard.note_retry_requested(&app_id);
            let _ = commands.send(GuiCommand::QueueControl(QueueControl::Retry { app_id }));
        }
        if let Some(app_id) = terminate_target {
            wizard.note_terminate_requested(&app_id);
            let _ = commands.send(GuiCommand::QueueControl(QueueControl::TerminateHung {
                app_id,
            }));
        }
    }
    ui.add_space(8.0);

    if queue_finished {
        let failed_count = wizard.failed_results().count();
        let succeeded = wizard.succeeded_count();
        let dead_failed = wizard.dead_registry_failed_ids(dead);
        if failed_count > 0 {
            notice(
                ui,
                Tone::Danger,
                &format!(
                    "{failed_count} 个应用卸载失败。仅对卸载成功的应用扫描了残留项。"
                ),
            );
            ui.add_space(4.0);
            card(ui, |ui| {
                for result in wizard.failed_results() {
                    let exit = result
                        .exit_code
                        .map(|code| format!("退出码 {code}"))
                        .unwrap_or_else(|| "无退出码".into());
                    ui.label(
                        RichText::new(format!(
                            "{} — {} — {}",
                            result.display_name,
                            exit,
                            result.message.as_deref().unwrap_or("failed")
                        ))
                        .size(12.0)
                        .color(tokens.danger),
                    );
                }
            });
            ui.add_space(6.0);
        } else if succeeded == 0 {
            let cancelled = wizard
                .results
                .iter()
                .filter(|result| result.status == QueueItemStatus::Cancelled)
                .count();
            notice(
                ui,
                Tone::Warning,
                if cancelled > 0 {
                    "已取消：没有卸载任何应用程序，目录未删除，未扫描残留。"
                } else {
                    "没有卸载任何应用程序；未扫描残留。"
                },
            );
            ui.add_space(6.0);
        }
        let leftovers_ready = !wizard.leftover_scanning && !wizard.leftovers.is_empty();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if leftovers_ready && primary_button(ui, "复查残留").clicked() {
                wizard.step = WizardStep::Leftovers;
            }
            // Footer order is primary, secondary, ghost from the right edge in.
            if !dead_failed.is_empty() {
                let label = dead_action_label(dead_failed.len());
                if secondary_button(ui, label).clicked() {
                    wizard.close();
                    remove_dead = Some(dead_failed);
                }
            }
            if ghost_button(ui, "关闭").clicked() {
                wizard.close();
            }
        });
        ui.add_space(8.0);
    }

    egui::Frame::new()
        .fill(tokens.sunken)
        .stroke(egui::Stroke::new(1.0, tokens.border))
        .corner_radius(6)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("实时日志")
                        .size(11.0)
                        .color(tokens.text_muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let copy = ui
                        .add_enabled_ui(!wizard.log.is_empty(), |ui| ghost_button(ui, "复制日志"))
                        .inner;
                    if copy
                        .on_hover_text("将完整卸载日志复制到剪贴板")
                        .clicked()
                    {
                        ui.ctx().copy_text(wizard.log.join("\n"));
                        wizard.log_copied_at = Some(std::time::Instant::now());
                    }
                    if let Some(copied_at) = wizard.log_copied_at {
                        let elapsed = copied_at.elapsed();
                        if elapsed < LOG_COPY_CONFIRMATION {
                            ui.label(RichText::new("已复制").size(11.0).color(tokens.success));
                            ui.ctx()
                                .request_repaint_after(LOG_COPY_CONFIRMATION - elapsed);
                        } else {
                            wizard.log_copied_at = None;
                        }
                    }
                });
            });
            ui.add_space(2.0);
            ScrollArea::vertical()
                .stick_to_bottom(true)
                .max_height(220.0)
                .show(ui, |ui| {
                    for line in &wizard.log {
                        ui.label(
                            RichText::new(line)
                                .font(egui::FontId::monospace(11.5))
                                .color(tokens.text),
                        );
                    }
                });
        });

    if !wizard.results.is_empty() {
        ui.add_space(8.0);
        card(ui, |ui| {
            section_title(ui, "结果");
            ui.add_space(4.0);
            egui::Grid::new("wizard-results")
                .num_columns(3)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    for result in &wizard.results {
                        // A result without a message still needs a tooltip: an
                        // empty string pops an empty tooltip frame.
                        let tooltip = result
                            .message
                            .as_deref()
                            .filter(|message| !message.is_empty())
                            .unwrap_or_else(|| status_label(result.status));
                        badge(
                            ui,
                            status_label(result.status),
                            status_tone(result.status),
                            tooltip,
                        );
                        ui.label(&result.display_name);
                        ui.label(
                            RichText::new(result_detail(result))
                                .size(11.0)
                                .color(tokens.text_muted),
                        );
                        ui.end_row();
                    }
                });
        });
    }
    remove_dead
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(exit_code: Option<i32>, message: Option<&str>) -> QueueResult {
        QueueResult {
            app_id: "demo".into(),
            display_name: "Demo".into(),
            installer_type: rbu_core::InstallerType::Unknown,
            status: QueueItemStatus::Failed,
            exit_code,
            attempts: 1,
            message: message.map(str::to_owned),
        }
    }

    #[test]
    fn result_detail_prints_a_plain_exit_code() {
        assert_eq!(result_detail(&result(Some(3), None)), "exit 3");
        assert_eq!(result_detail(&result(Some(0), None)), "exit 0");
    }

    #[test]
    fn result_detail_omits_a_missing_exit_code() {
        assert_eq!(result_detail(&result(None, None)), "");
        assert_eq!(
            result_detail(&result(Some(3), Some("blocked by policy"))),
            "blocked by policy"
        );
    }
}
