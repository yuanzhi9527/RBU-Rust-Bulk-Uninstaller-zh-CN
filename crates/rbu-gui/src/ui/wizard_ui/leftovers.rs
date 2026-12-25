//! Leftovers stage: confidence groups, selection, manual-review actions, and
//! the clean action.

use super::*;

/// What a manual-review row asked for this frame.
///
/// Collected instead of sent inline because the row loop only holds `&wizard`;
/// mutating the wizard and the command channel happens once, after the scroll
/// area, exactly like the checkbox toggles below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManualRequest {
    DisableTask,
    OpenRegedit,
    OpenServices,
    /// Right-click: reveal the leftover file/folder in Explorer.
    OpenExplorer,
    /// Right-click: open Regedit at the leftover registry key.
    OpenRegeditLeftover,
}

pub(super) fn show(
    ui: &mut Ui,
    wizard: &mut WizardState,
    commands: &Sender<GuiCommand>,
    elevated: bool,
) {
    let tokens = *theme::tokens(ui);
    let force = wizard.is_force();
    // Force runs always back up registry leftovers, regardless of the native
    // per-run toggle (which is hidden in Force mode).
    let backup_registry = force || wizard.options.backup_registry;
    if force {
        notice(
            ui,
            Tone::Danger,
            "强制卸载运行：已跳过厂商卸载程序。仅显示检测到的残留文件、注册表项和快捷方式。必须备份注册表。",
        );
        ui.add_space(8.0);
    }
    if wizard.leftover_scanning {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("正在扫描已成功卸载应用的残留…")
                        .size(12.0)
                        .color(tokens.text_muted),
                );
            });
        });
        return;
    }

    let failed_count = wizard.failed_results().count();
    if failed_count > 0 {
        notice(
            ui,
            Tone::Warning,
            &format!(
                "{failed_count} 个应用卸载失败；残留项仅涵盖卸载成功的应用。"
            ),
        );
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
                .size(11.0)
                .color(tokens.danger),
            );
        }
        ui.add_space(8.0);
    }

    if wizard.leftovers.is_empty() {
        let succeeded = wizard.succeeded_count();
        if succeeded == 0 {
            notice(
                ui,
                Tone::Warning,
                "没有应用成功卸载，因此未扫描残留。",
            );
        } else if wizard.has_failures() {
            notice(
                ui,
                Tone::Warning,
                "对于成功卸载的应用，未找到残留候选项，但有些卸载失败了。",
            );
        } else {
            notice(ui, Tone::Success, "未找到残留候选项。");
        }
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if primary_button(ui, "关闭").clicked() {
                wizard.close();
            }
        });
        return;
    }

    if !backup_registry {
        notice(
            ui,
            Tone::Warning,
            "备份已关闭：会显示注册表候选项，但无法清理。",
        );
        ui.add_space(8.0);
    }
    let has_risky = wizard.leftovers.iter().any(is_risky);
    let risky_unlocked = wizard.leftover_risky_unlocked;
    ui.horizontal(|ui| {
        if secondary_button(ui, "选择安全项").clicked() {
            wizard.select_safe_leftovers();
        }
        if ghost_button(ui, "清除").clicked() {
            wizard.clear_leftovers();
        }
        if has_risky {
            let label = if risky_unlocked {
                "锁定有风险的项目"
            } else {
                "解锁风险项"
            };
            if ghost_button(ui, label)
                .on_hover_text(
                    "评级差的候选项默认不选中。解锁后仅选择你已核实的项。",
                )
                .clicked()
            {
                wizard.set_leftover_risky_unlocked(!risky_unlocked);
            }
        }
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "已选择 {} 个（共 {} 个候选）",
                wizard.leftover_selected.len(),
                wizard.leftovers.len()
            ))
            .size(11.0)
            .color(tokens.text_muted),
        );
    });
    ui.add_space(6.0);
    let reboot_response = ui
        .add_enabled_ui(elevated, |ui| {
            ui.horizontal(|ui| {
                let checkbox = fluent_checkbox(
                    ui,
                    elevated && wizard.leftover_delete_on_reboot,
                    false,
                    "将锁定项安排为重启时删除",
                );
                ui.label(
                    RichText::new("将锁定项安排为重启时删除")
                        .size(11.0)
                        .color(if elevated {
                            tokens.text
                        } else {
                            tokens.text_faint
                        }),
                );
                checkbox
            })
            .inner
        })
        .inner;
    let reboot_response = if elevated {
        reboot_response.on_hover_text(
            "如果所选残留被正在运行的进程锁定，则将其登记为下次重启时删除。",
        )
    } else {
        reboot_response.on_disabled_hover_text("需要管理员权限")
    };
    if reboot_response.clicked() {
        wizard.leftover_delete_on_reboot = !wizard.leftover_delete_on_reboot;
    }
    if wizard.leftover_risky_unlocked {
        ui.add_space(6.0);
        notice(
            ui,
            Tone::Danger,
            "风险项已解锁。差评候选项不会被“选择安全项”选中；选择前请逐一查看原因。",
        );
    }
    ui.add_space(6.0);

    let mut toggled = None;
    let mut pending: Vec<(String, ManualRequest)> = Vec::new();
    ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
        for (level, indices) in wizard.groups() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    badge(
                        ui,
                        level.label(),
                        confidence_tone(level),
                        "置信度等级",
                    );
                    ui.label(theme::semibold(
                        format!("{} 个候选", indices.len()),
                        12.0,
                    ));
                });
                ui.add_space(4.0);
                for index in indices {
                    let candidate = &wizard.leftovers[index];
                    let selectable = wizard.leftover_is_selectable(candidate);
                    let selected = wizard.leftover_selected.contains(&candidate.id);
                    let reason = candidate
                        .reasons
                        .first()
                        .cloned()
                        .unwrap_or_else(|| candidate.id.clone());
                    // Full path leads the tooltip and is also painted on its
                    // own second line below: the leaf name alone cannot tell
                    // same-named leftovers apart (BCU shows the full path).
                    let location = candidate.full_location();
                    let tooltip = format!("{location}\n{reason}");
                    ui.horizontal(|ui| {
                        let response = ui
                            .add_enabled_ui(selectable, |ui| {
                                fluent_checkbox(ui, selected, false, "选择残留候选项")
                            })
                            .inner;
                        let response = if selectable {
                            response
                        } else if candidate.hard_blocked {
                            response.on_disabled_hover_text(format!(
                                "已阻止：{reason}\n{}",
                                candidate.display
                            ))
                        } else if is_risky(candidate) {
                            response.on_disabled_hover_text(
                                "风险项已锁定。使用工具栏中的“解锁风险项”来选择它。",
                            )
                        } else {
                            response.on_disabled_hover_text(
                                "此候选项由其手动复查操作处理。",
                            )
                        };
                        if response.clicked() {
                            toggled = Some(candidate.id.clone());
                        }
                        ui.label(
                            RichText::new(candidate.kind.label())
                                .size(11.0)
                                .color(tokens.text_muted),
                        );
                        let name_response = ui.add(
                            egui::Label::new(
                                RichText::new(&candidate.display)
                                    .size(12.0)
                                    .color(tokens.text),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        );
                        name_response.clone().on_hover_text(tooltip);
                        leftover_context_menu(
                            &name_response,
                            candidate,
                            &location,
                            &mut pending,
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format_size(candidate.size_bytes))
                                    .font(egui::FontId::monospace(11.5))
                                    .color(tokens.text_muted),
                            );
                            if candidate.manual_only {
                                badge(
                                    ui,
                                    "人工复查",
                                    Tone::Warning,
                                    "服务和计划任务不会自动删除",
                                );
                            }
                            if candidate.kind.is_registry() {
                                badge(
                                    ui,
                                    "registry",
                                    Tone::Accent,
                                    "注册表候选项需要 .reg 备份",
                                );
                            }
                        });
                    });
                    if location != candidate.display {
                        ui.horizontal(|ui| {
                            ui.add_space(24.0);
                            let path_response = ui.add(
                                egui::Label::new(
                                    RichText::new(&location)
                                        .size(11.0)
                                        .color(tokens.text_muted),
                                )
                                .wrap()
                                .sense(egui::Sense::click()),
                            );
                            path_response.clone().on_hover_text(&location);
                            leftover_context_menu(
                                &path_response,
                                candidate,
                                &location,
                                &mut pending,
                            );
                        });
                    }
                    if candidate.hard_blocked {
                        ui.horizontal(|ui| {
                            ui.add_space(24.0);
                            ui.label(
                                RichText::new(hard_block_summary(candidate))
                                    .size(11.0)
                                    .color(tokens.text_muted),
                            )
                            .on_hover_text(reason);
                        });
                    }
                    // Services and scheduled tasks are never deleted
                    // automatically: the row carries the repair action instead.
                    if candidate.manual_only {
                        manual_action_row(ui, wizard, candidate, elevated, &tokens, &mut pending);
                    }
                }
            });
            ui.add_space(6.0);
        }
        if !wizard.leftover_failures.is_empty() {
            ui.add_space(2.0);
            notice(
                ui,
                Tone::Warning,
                "部分残留位置无法扫描。",
            );
            for failure in &wizard.leftover_failures {
                ui.label(
                    RichText::new(format!("{}: {}", failure.label, failure.message))
                        .size(11.0)
                        .color(tokens.warning),
                );
            }
        }
    });
    if let Some(id) = toggled {
        wizard.toggle_leftover(&id);
    }
    for (candidate_id, request) in pending {
        apply_manual_request(wizard, commands, &candidate_id, request);
    }

    let has_cleanable = wizard
        .leftovers
        .iter()
        .any(|candidate| !candidate.hard_blocked && !candidate.manual_only);
    if !has_cleanable {
        let all_hard_blocked = wizard
            .leftovers
            .iter()
            .all(|candidate| candidate.hard_blocked);
        notice(
            ui,
            Tone::Neutral,
            if all_hard_blocked {
                "其余候选项均为被阻止的共享/系统项，因此“清理”已禁用。"
            } else {
                "仅剩被阻止或需手动审核的候选项，因此“清理”已禁用；请使用上方行中的操作。"
            },
        );
    }
    ui.add_space(8.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let candidate_ids: Vec<String> = wizard
            .cleanup_candidates(backup_registry)
            .into_iter()
            .map(|candidate| candidate.id.clone())
            .collect();
        let count = candidate_ids.len();
        if ui
            .add_enabled_ui(!candidate_ids.is_empty() && !wizard.cleanup_pending, |ui| {
                primary_button(ui, format!("清理 {count} 个候选项"))
            })
            .inner
            .clicked()
            && wizard.begin_cleanup()
            && commands
                .send(GuiCommand::Cleanup {
                    candidate_ids,
                    backup_registry,
                    allow_risky: wizard.leftover_risky_unlocked,
                    delete_on_reboot: elevated && wizard.leftover_delete_on_reboot,
                })
                .is_err()
        {
            wizard.on_cleanup_failure("引擎工作进程未运行".into());
        }
        if wizard.cleanup_pending {
            ui.spinner();
            ui.label(
                RichText::new("正在清理所选残留…")
                    .size(11.0)
                    .color(tokens.text_muted),
            );
        }
        if ghost_button(ui, "关闭").clicked() {
            wizard.close();
        }
    });
}

/// Short inline explanation for a permanently blocked row, with the full
/// safety reason available in its hover tooltip.
fn hard_block_summary(candidate: &rbu_core::JunkCandidate) -> &'static str {
    let reason = candidate
        .reasons
        .first()
        .map(|reason| reason.to_ascii_lowercase())
        .unwrap_or_default();
    if reason.contains("symlink") || reason.contains("junction") {
        "已阻止：符号链接或联接"
    } else if reason.contains("overlaps") || reason.contains("still-installed") {
        "已阻止：正被已安装应用使用"
    } else if reason.contains("generic") {
        "已阻止：名称过于通用"
    } else {
        "已阻止：共享/系统路径"
    }
}

/// Whether disabling a task must wait for elevation.
///
/// Only a proven user-scoped task can be disabled unelevated; a machine-wide
/// task and an unknown-scope task (`None`) are both blocked conservatively.
fn disable_task_blocked(scope: Option<rbu_core::StartupScope>, elevated: bool) -> bool {
    scope != Some(rbu_core::StartupScope::User) && !elevated
}

/// Second line of a manual-review row: the status of the last action and the
/// repair actions themselves.
///
/// The actions sit under the row rather than inside it: a service's two
/// buttons plus a 34px row would squeeze the path to nothing, and DESIGN.md
/// wants the leftover text readable before the buttons are.
fn manual_action_row(
    ui: &mut Ui,
    wizard: &WizardState,
    candidate: &rbu_core::JunkCandidate,
    elevated: bool,
    tokens: &theme::Tokens,
    pending: &mut Vec<(String, ManualRequest)>,
) {
    let action = wizard.manual_action(&candidate.id);
    ui.horizontal(|ui| {
        ui.add_space(24.0);
        status_text(ui, &action, tokens);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            match candidate.kind {
                rbu_core::JunkKind::ScheduledTask => {
                    // Only a proven user task needs no administrator rights;
                    // machine-wide and unknown-scope tasks stay gated until
                    // elevated. The worker repeats the machine-wide guard.
                    let scope = wizard.task_scope(&candidate.id);
                    let blocked = disable_task_blocked(scope, elevated);
                    let busy = action.is_busy();
                    let enabled = !busy && !blocked;
                    // The label stays constant; the status line names the
                    // progress, so the row never reads as two different actions.
                    let response = ui
                        .add_enabled_ui(enabled, |ui| secondary_button(ui, "禁用任务"))
                        .inner;
                    let response = if scope.is_none() {
                        if enabled {
                            response.on_hover_text("无法确定任务的范围")
                        } else {
                            response
                                .on_disabled_hover_text("无法确定任务的范围")
                        }
                    } else if blocked {
                        response.on_disabled_hover_text(
                            "以管理员身份重启 RBU 以禁用全机范围的任务",
                        )
                    } else {
                        response.on_hover_text("禁用此任务但不删除它")
                    };
                    if response.clicked() {
                        pending.push((candidate.id.clone(), ManualRequest::DisableTask));
                    }
                }
                rbu_core::JunkKind::Service => {
                    if ghost_button(ui, "打开“服务”")
                        .on_hover_text("打开 Windows 服务控制台")
                        .clicked()
                    {
                        pending.push((candidate.id.clone(), ManualRequest::OpenServices));
                    }
                    let has_key = candidate.registry_key.is_some();
                    let response = ui
                        .add_enabled_ui(has_key, |ui| secondary_button(ui, "在注册表编辑器中打开"))
                        .inner;
                    let response = if has_key {
                        response.on_hover_text("跳转到此服务的注册表项")
                    } else {
                        response.on_disabled_hover_text("此候选项没有注册表项")
                    };
                    if response.clicked() {
                        pending.push((candidate.id.clone(), ManualRequest::OpenRegedit));
                    }
                }
                _ => {}
            }
        });
    });
    ui.add_space(4.0);
}

/// One-line result of the row's last action; the full text stays in a tooltip.
fn status_text(ui: &mut Ui, action: &crate::state::wizard::ManualAction, tokens: &theme::Tokens) {
    use crate::state::wizard::ManualAction;
    let (text, color) = match action {
        ManualAction::Idle => return,
        ManualAction::Busy => ("正在禁用…", tokens.text_muted),
        ManualAction::Done(message) => (message.as_str(), tokens.success),
        ManualAction::Failed(message) => (message.as_str(), tokens.danger),
    };
    ui.add(egui::Label::new(RichText::new(text).size(11.0).color(color)).truncate())
        .on_hover_text(text);
}

/// Right-click menu for a leftover row: open its location or copy the path.
///
/// File/folder leftovers open in Explorer (revealing the item), registry
/// leftovers open Regedit at the key. A path that no longer exists disables
/// the open entry instead of failing after the click.
fn leftover_context_menu(
    response: &egui::Response,
    candidate: &rbu_core::JunkCandidate,
    location: &str,
    pending: &mut Vec<(String, ManualRequest)>,
) {
    let candidate_id = candidate.id.clone();
    let has_path = candidate.path.is_some();
    let path_exists = candidate
        .path
        .as_ref()
        .is_some_and(|path| path.exists());
    let has_key = candidate.registry_key.is_some();
    let location = location.to_owned();
    response.context_menu(|ui| {
        if has_path {
            let open = ui.add_enabled(path_exists, egui::Button::new("在文件资源管理器中打开"));
            if !path_exists {
                open.on_disabled_hover_text("路径已不存在");
            } else if open.clicked() {
                pending.push((candidate_id.clone(), ManualRequest::OpenExplorer));
                ui.close();
            }
        }
        if has_key && ui.button("在注册表编辑器中打开").clicked() {
            pending.push((candidate_id.clone(), ManualRequest::OpenRegeditLeftover));
            ui.close();
        }
        if ui.button("复制路径").clicked() {
            ui.ctx().copy_text(location.clone());
            ui.close();
        }
    });
}

/// Sends the collected manual-review request.
///
/// Only the scheduled-task disable tracks a pending state: opening Regedit or
/// Services is a navigation with no result to wait for.
fn apply_manual_request(
    wizard: &mut WizardState,
    commands: &Sender<GuiCommand>,
    candidate_id: &str,
    request: ManualRequest,
) {
    match request {
        ManualRequest::DisableTask => {
            if !wizard.begin_manual_action(candidate_id) {
                return;
            }
            let task_file = wizard
                .leftovers
                .iter()
                .find(|candidate| candidate.id == candidate_id)
                .and_then(|candidate| candidate.path.clone());
            let Some(task_file) = task_file else {
                wizard.finish_manual_action(
                    candidate_id,
                    Err("任务定义文件不可用。".to_owned()),
                );
                return;
            };
            if commands
                .send(GuiCommand::DisableScheduledTask {
                    candidate_id: candidate_id.to_owned(),
                    task_file,
                })
                .is_err()
            {
                wizard.finish_manual_action(
                    candidate_id,
                    Err("引擎工作进程未运行".to_owned()),
                );
            }
        }
        ManualRequest::OpenRegedit => {
            let key = wizard
                .leftovers
                .iter()
                .find(|candidate| candidate.id == candidate_id)
                .and_then(|candidate| candidate.registry_key.clone());
            match key {
                Some(key) => {
                    let _ = commands.send(GuiCommand::OpenRegeditKey { key });
                }
                None => {
                    wizard.error = Some("此候选项没有注册表项".to_owned());
                }
            }
        }
        ManualRequest::OpenExplorer => {
            let path = wizard
                .leftovers
                .iter()
                .find(|candidate| candidate.id == candidate_id)
                .and_then(|candidate| candidate.path.clone());
            match path {
                Some(path) if path.exists() => {
                    let _ = commands.send(GuiCommand::OpenLeftoverInExplorer { path });
                }
                _ => {
                    wizard.error = Some("路径已不存在".to_owned());
                }
            }
        }
        ManualRequest::OpenRegeditLeftover => {
            let key = wizard
                .leftovers
                .iter()
                .find(|candidate| candidate.id == candidate_id)
                .and_then(|candidate| candidate.registry_key.clone());
            match key {
                Some(key) => {
                    let _ = commands.send(GuiCommand::OpenRegeditKey { key });
                }
                None => {
                    wizard.error = Some("此候选项没有注册表项".to_owned());
                }
            }
        }
        ManualRequest::OpenServices => {
            if commands.send(GuiCommand::OpenServices).is_err() {
                wizard.error = Some("引擎工作进程未运行".to_owned());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{disable_task_blocked, show};
    use crate::state::settings::ThemeSetting;
    use crate::state::wizard::{sample_candidate, WizardState};
    use crate::test_support::texts;
    use crate::worker::GuiCommand;
    use egui::{Context, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
    use rbu_core::{ConfidenceLevel, JunkKind, StartupScope};
    use std::sync::mpsc;

    const VIEW: Vec2 = Vec2::new(1100.0, 900.0);

    fn context() -> Context {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx);
        let mut applied_theme = None;
        let mut applied_dark = None;
        let _ = crate::theme::apply(
            &ctx,
            ThemeSetting::Light,
            &mut applied_theme,
            &mut applied_dark,
        );
        let active = ctx.theme();
        let mut style = (*ctx.style_of(active)).clone();
        style.animation_time = 0.0;
        ctx.set_style_of(active, style);
        ctx
    }

    fn frame(
        ctx: &Context,
        wizard: &mut WizardState,
        commands: &mpsc::Sender<GuiCommand>,
        events: Vec<Event>,
    ) -> FullOutput {
        frame_with_elevation(ctx, wizard, commands, events, false)
    }

    fn frame_with_elevation(
        ctx: &Context,
        wizard: &mut WizardState,
        commands: &mpsc::Sender<GuiCommand>,
        events: Vec<Event>,
        elevated: bool,
    ) -> FullOutput {
        ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, VIEW)),
                events,
                ..Default::default()
            },
            |ui| show(ui, wizard, commands, elevated),
        )
    }

    fn render(
        ctx: &Context,
        wizard: &mut WizardState,
        commands: &mpsc::Sender<GuiCommand>,
    ) -> FullOutput {
        let _ = frame(ctx, wizard, commands, Vec::new());
        frame(ctx, wizard, commands, Vec::new())
    }

    fn render_with_elevation(
        ctx: &Context,
        wizard: &mut WizardState,
        commands: &mpsc::Sender<GuiCommand>,
        elevated: bool,
    ) -> FullOutput {
        let _ = frame_with_elevation(ctx, wizard, commands, Vec::new(), elevated);
        frame_with_elevation(ctx, wizard, commands, Vec::new(), elevated)
    }

    fn pointer_button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn click(
        ctx: &Context,
        wizard: &mut WizardState,
        commands: &mpsc::Sender<GuiCommand>,
        pos: Pos2,
    ) -> FullOutput {
        click_with_elevation(ctx, wizard, commands, pos, false)
    }

    fn click_with_elevation(
        ctx: &Context,
        wizard: &mut WizardState,
        commands: &mpsc::Sender<GuiCommand>,
        pos: Pos2,
        elevated: bool,
    ) -> FullOutput {
        let _ = frame_with_elevation(
            ctx,
            wizard,
            commands,
            vec![Event::PointerMoved(pos)],
            elevated,
        );
        let _ = frame_with_elevation(
            ctx,
            wizard,
            commands,
            vec![pointer_button(pos, true)],
            elevated,
        );
        frame_with_elevation(
            ctx,
            wizard,
            commands,
            vec![pointer_button(pos, false)],
            elevated,
        )
    }

    fn text_center(shapes: &[egui::epaint::ClippedShape], label: &str) -> Pos2 {
        texts(shapes)
            .into_iter()
            .find(|(text, _)| text == label)
            .map(|(_, rect)| rect.center())
            .unwrap_or_else(|| panic!("missing painted text {label:?}"))
    }

    fn checkbox_center(shapes: &[egui::epaint::ClippedShape], display: &str) -> Pos2 {
        let label_rect = texts(shapes)
            .into_iter()
            .find(|(text, _)| text == display)
            .map(|(_, rect)| rect)
            .unwrap_or_else(|| panic!("missing candidate row {display:?}"));
        shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect)
                    if (rect.rect.width() - 16.0).abs() < 0.01
                        && (rect.rect.height() - 16.0).abs() < 0.01 =>
                {
                    Some(rect.rect.center())
                }
                _ => None,
            })
            .min_by(|a, b| {
                (a.y - label_rect.center().y)
                    .abs()
                    .total_cmp(&(b.y - label_rect.center().y).abs())
            })
            .expect("candidate checkbox")
    }

    fn path_candidate(
        id: &str,
        display: &str,
        confidence: ConfidenceLevel,
        hard_blocked: bool,
    ) -> rbu_core::JunkCandidate {
        let mut candidate = sample_candidate(id, JunkKind::InstallDirectory, confidence, false);
        candidate.display = display.into();
        candidate.hard_blocked = hard_blocked;
        candidate.selected_by_default = confidence != ConfidenceLevel::Bad;
        candidate.reasons = vec![if hard_blocked {
            "registry key is inside protected subtree software\\microsoft".into()
        } else {
            "tree contains .dll or .sys outside the app's own install directory".into()
        }];
        candidate
    }

    fn leftover_wizard(candidates: Vec<rbu_core::JunkCandidate>) -> WizardState {
        let mut wizard = WizardState::default();
        wizard.on_leftovers(candidates, Vec::new());
        wizard
    }

    #[test]
    fn disable_task_gate_blocks_non_user_scopes_when_unelevated() {
        assert!(disable_task_blocked(None, false));
        assert!(disable_task_blocked(Some(StartupScope::Machine), false));
        assert!(!disable_task_blocked(Some(StartupScope::User), false));
        assert!(!disable_task_blocked(None, true));
        assert!(!disable_task_blocked(Some(StartupScope::Machine), true));
        assert!(!disable_task_blocked(Some(StartupScope::User), true));
    }

    #[test]
    fn leftover_row_paints_full_path_below_leaf_name() {
        // Regression: same-named leftovers (e.g. three "VMware" AppData
        // folders) were indistinguishable because only the leaf name showed.
        let ctx = context();
        let (commands, _received) = mpsc::channel();
        let mut candidate = path_candidate(
            "junk:vmware",
            "VMware",
            ConfidenceLevel::Questionable,
            false,
        );
        candidate.path = Some(std::path::PathBuf::from(
            r"C:\Users\zjw\AppData\Roaming\VMware",
        ));
        let mut wizard = leftover_wizard(vec![candidate]);
        let output = render(&ctx, &mut wizard, &commands);
        assert!(
            texts(&output.shapes)
                .iter()
                .any(|(text, _)| text.contains(r"AppData\Roaming\VMware")),
            "leftover row must paint the full path, got: {:?}",
            texts(&output.shapes)
                .iter()
                .map(|(text, _)| text.clone())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn clicking_a_candidate_checkbox_selects_it_and_enables_clean() {
        let ctx = context();
        let (commands, received) = mpsc::channel();
        let display = r"C:\Program Files\Good";
        let mut wizard = leftover_wizard(vec![path_candidate(
            "junk:good",
            display,
            ConfidenceLevel::Good,
            false,
        )]);
        wizard.clear_leftovers();

        let output = render(&ctx, &mut wizard, &commands);
        assert!(wizard.leftover_selected.is_empty());
        let checkbox = checkbox_center(&output.shapes, display);
        let _ = click(&ctx, &mut wizard, &commands, checkbox);

        assert!(wizard.leftover_selected.contains("junk:good"));
        let output = render(&ctx, &mut wizard, &commands);
        let clean_label = "Clean 1 candidate(s)";
        let _ = text_center(&output.shapes, clean_label);

        let _ = click(&ctx, &mut wizard, &commands, checkbox);
        assert!(wizard.leftover_selected.is_empty());
        let output = render(&ctx, &mut wizard, &commands);
        assert!(texts(&output.shapes)
            .iter()
            .any(|(text, _)| text == "Clean 0 candidate(s)"));
        let checkbox = checkbox_center(&output.shapes, display);
        let _ = click(&ctx, &mut wizard, &commands, checkbox);
        assert!(wizard.leftover_selected.contains("junk:good"));
        let output = render(&ctx, &mut wizard, &commands);
        let clean = text_center(&output.shapes, clean_label);
        let _ = click(&ctx, &mut wizard, &commands, clean);

        match received
            .try_recv()
            .expect("Clean must send a cleanup command")
        {
            GuiCommand::Cleanup {
                candidate_ids,
                allow_risky,
                ..
            } => {
                assert_eq!(candidate_ids, vec!["junk:good"]);
                assert!(!allow_risky);
            }
            _ => panic!("unexpected command"),
        }
    }

    #[test]
    fn bad_non_system_candidates_unlock_and_select_after_confirmation() {
        let ctx = context();
        let (commands, received) = mpsc::channel();
        let display = r"C:\Program Files\Risky";
        let mut wizard = leftover_wizard(vec![path_candidate(
            "junk:risky",
            display,
            ConfidenceLevel::Bad,
            false,
        )]);

        let output = render(&ctx, &mut wizard, &commands);
        let checkbox = checkbox_center(&output.shapes, display);
        let _ = click(&ctx, &mut wizard, &commands, checkbox);
        assert!(
            wizard.leftover_selected.is_empty(),
            "a locked risky item must not be selectable"
        );

        let output = render(&ctx, &mut wizard, &commands);
        let unlock = text_center(&output.shapes, "Unlock risky items");
        let _ = click(&ctx, &mut wizard, &commands, unlock);
        assert!(wizard.leftover_risky_unlocked);
        let output = render(&ctx, &mut wizard, &commands);
        assert!(
            texts(&output.shapes)
                .iter()
                .any(|(text, _)| text.contains("Risky items are unlocked")),
            "unlocking must paint the danger confirmation note"
        );
        assert!(texts(&output.shapes)
            .iter()
            .any(|(text, _)| text == "Lock risky items"));

        let checkbox = checkbox_center(&output.shapes, display);
        let _ = click(&ctx, &mut wizard, &commands, checkbox);
        assert!(wizard.leftover_selected.contains("junk:risky"));
        let output = render(&ctx, &mut wizard, &commands);
        let clean_label = "Clean 1 candidate(s)";
        let clean = text_center(&output.shapes, clean_label);
        let _ = click(&ctx, &mut wizard, &commands, clean);

        match received
            .try_recv()
            .expect("unlocked risky item must be cleanable")
        {
            GuiCommand::Cleanup {
                candidate_ids,
                allow_risky,
                ..
            } => {
                assert_eq!(candidate_ids, vec!["junk:risky"]);
                assert!(allow_risky);
            }
            _ => panic!("unexpected command"),
        }
    }

    #[test]
    fn hard_blocked_system_candidate_stays_unselectable_with_visible_reason() {
        let ctx = context();
        let (commands, received) = mpsc::channel();
        let display = r"C:\Windows\System32";
        let mut wizard = leftover_wizard(vec![path_candidate(
            "junk:blocked",
            display,
            ConfidenceLevel::Bad,
            true,
        )]);

        let output = render(&ctx, &mut wizard, &commands);
        assert!(
            texts(&output.shapes)
                .iter()
                .any(|(text, _)| text == "Blocked: shared/system path"),
            "hard-blocked row must paint its inline reason"
        );
        assert!(
            texts(&output.shapes)
                .iter()
                .any(|(text, _)| text.contains("All remaining candidates are blocked")),
            "the footer must explain why Clean is disabled"
        );
        let checkbox = checkbox_center(&output.shapes, display);
        let _ = click(&ctx, &mut wizard, &commands, checkbox);
        assert!(wizard.leftover_selected.is_empty());
        assert!(wizard.cleanup_candidates(true).is_empty());
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn unlocking_risky_items_never_enables_hard_blocked_candidates() {
        let ctx = context();
        let (commands, _received) = mpsc::channel();
        let risky_display = r"C:\Program Files\Risky";
        let blocked_display = r"C:\Windows\System32";
        let mut wizard = leftover_wizard(vec![
            path_candidate("junk:risky", risky_display, ConfidenceLevel::Bad, false),
            path_candidate("junk:blocked", blocked_display, ConfidenceLevel::Bad, true),
        ]);

        let output = render(&ctx, &mut wizard, &commands);
        let unlock = text_center(&output.shapes, "Unlock risky items");
        let _ = click(&ctx, &mut wizard, &commands, unlock);
        assert!(wizard.leftover_risky_unlocked);

        let output = render(&ctx, &mut wizard, &commands);
        let blocked = checkbox_center(&output.shapes, blocked_display);
        let _ = click(&ctx, &mut wizard, &commands, blocked);
        assert!(
            !wizard.leftover_selected.contains("junk:blocked"),
            "a hard-blocked item must stay unselectable after unlocking risky items"
        );
        let risky = checkbox_center(&output.shapes, risky_display);
        let _ = click(&ctx, &mut wizard, &commands, risky);
        assert!(wizard.leftover_selected.contains("junk:risky"));
    }

    #[test]
    fn elevated_delete_on_reboot_checkbox_toggles_and_requests_fallback() {
        let ctx = context();
        let (commands, received) = mpsc::channel();
        let display = r"C:\Program Files\Good";
        let mut wizard = leftover_wizard(vec![path_candidate(
            "junk:good",
            display,
            ConfidenceLevel::Good,
            false,
        )]);
        let label = "Schedule locked items for deletion on reboot";

        let output = render_with_elevation(&ctx, &mut wizard, &commands, true);
        let reboot_checkbox = checkbox_center(&output.shapes, label);
        assert!(!wizard.leftover_delete_on_reboot);
        let _ = click_with_elevation(&ctx, &mut wizard, &commands, reboot_checkbox, true);
        assert!(wizard.leftover_delete_on_reboot);

        let output = render_with_elevation(&ctx, &mut wizard, &commands, true);
        let clean = text_center(&output.shapes, "Clean 1 candidate(s)");
        let _ = click_with_elevation(&ctx, &mut wizard, &commands, clean, true);

        match received
            .try_recv()
            .expect("Clean must send a cleanup command")
        {
            GuiCommand::Cleanup {
                delete_on_reboot, ..
            } => assert!(delete_on_reboot),
            _ => panic!("unexpected command"),
        }
    }

    #[test]
    fn unelevated_delete_on_reboot_checkbox_is_disabled_and_stays_off() {
        let ctx = context();
        let (commands, received) = mpsc::channel();
        let display = r"C:\Program Files\Good";
        let mut wizard = leftover_wizard(vec![path_candidate(
            "junk:good",
            display,
            ConfidenceLevel::Good,
            false,
        )]);
        let label = "Schedule locked items for deletion on reboot";

        let output = render_with_elevation(&ctx, &mut wizard, &commands, false);
        let reboot_checkbox = checkbox_center(&output.shapes, label);
        let _ = click_with_elevation(&ctx, &mut wizard, &commands, reboot_checkbox, false);
        assert!(
            !wizard.leftover_delete_on_reboot,
            "a non-elevated run must never enable the reboot fallback"
        );

        let output = render_with_elevation(&ctx, &mut wizard, &commands, false);
        let clean = text_center(&output.shapes, "Clean 1 candidate(s)");
        let _ = click_with_elevation(&ctx, &mut wizard, &commands, clean, false);

        match received
            .try_recv()
            .expect("Clean must send a cleanup command")
        {
            GuiCommand::Cleanup {
                delete_on_reboot, ..
            } => assert!(!delete_on_reboot),
            _ => panic!("unexpected command"),
        }
    }
}
