//! Consent modal: the processes that must end before an uninstall can continue.

use super::*;

pub(super) fn show(ctx: &egui::Context, wizard: &mut WizardState, commands: &Sender<GuiCommand>) {
    show_at(ctx, wizard, commands, std::time::Instant::now());
}

pub(super) fn show_at(
    ctx: &egui::Context,
    wizard: &mut WizardState,
    commands: &Sender<GuiCommand>,
    now: std::time::Instant,
) {
    let Some(prompt) = wizard.consent.clone() else {
        return;
    };
    // The queue owns the real timeout; the modal only mirrors it, so a live
    // countdown needs its own repaint cadence.
    ctx.request_repaint_after(std::time::Duration::from_millis(250));
    let tokens = theme::tokens_for(ctx.style_of(ctx.theme()).visuals.dark_mode);
    let mut action = None;
    egui::Modal::new(egui::Id::new("rbu-consent-modal"))
        .backdrop_color(egui::Color32::from_black_alpha(140))
        .frame(
            egui::Frame::new()
                .fill(tokens.surface)
                .stroke(egui::Stroke::new(1.0, tokens.border))
                .corner_radius(8)
                .inner_margin(Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.label(theme::semibold("进程正在锁定文件", 16.0));
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "{} 的卸载程序正在等待 {} 个进程。",
                    prompt.display_name,
                    prompt.processes.len()
                ))
                .size(12.0)
                .color(tokens.text_muted),
            );
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(tokens.sunken)
                .stroke(egui::Stroke::new(1.0, tokens.border))
                .corner_radius(6)
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                        for process in &prompt.processes {
                            ui.label(
                                RichText::new(format!("{}（PID {}）", process.name, process.pid))
                                    .font(egui::FontId::monospace(11.5))
                                    .color(tokens.text),
                            );
                        }
                    });
                });
            ui.add_space(8.0);
            let remaining = prompt.remaining_seconds(now);
            ui.label(
                RichText::new(if remaining == 0 {
                    "同意确认即将超时。".to_owned()
                } else {
                    format!("同意确认将在 {remaining} 秒后超时。")
                })
                .size(11.0)
                .color(tokens.text_muted),
            );
            ui.add_space(10.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if danger_button(ui, "结束进程并继续").clicked() {
                    action = Some(QueueControl::AllowKill {
                        app_id: prompt.app_id.clone(),
                    });
                }
                // `Skip current` lives on the Progress step; offering two near
                // identical skips next to the danger action only adds doubt.
                if secondary_button(ui, "跳过应用").clicked() {
                    action = Some(QueueControl::SkipApp {
                        app_id: prompt.app_id.clone(),
                    });
                }
                if ghost_button(ui, "中止").clicked() {
                    action = Some(QueueControl::Abort);
                }
            });
        });
    if let Some(control) = action {
        let _ = commands.send(GuiCommand::QueueControl(control));
        wizard.consent = None;
    }
}
