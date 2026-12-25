//! Review stage: the selected apps, their warnings, and the remove action.

use super::*;

pub(super) fn show(
    ui: &mut Ui,
    wizard: &mut WizardState,
    elevated: bool,
    dead: &BTreeSet<String>,
    remove_dead: &mut Vec<String>,
) -> bool {
    let tokens = *theme::tokens(ui);
    let restart = elevation_notice(ui, wizard, elevated);
    if wizard.is_force() {
        notice(
            ui,
            Tone::Danger,
            "强制卸载会跳过厂商卸载程序，仅删除检测到的残留文件、注册表项和快捷方式。必须备份注册表。此操作无法撤销。",
        );
        ui.add_space(4.0);
        force_confirmation_checkbox(ui, &mut wizard.force_confirmed);
        ui.add_space(6.0);
    }
    let mut remove = None;
    card(ui, |ui| {
        section_title(ui, "已选应用");
        ui.add_space(4.0);
        ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
            for (index, app) in wizard.apps.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(theme::semibold(&app.display_name, 13.0));
                        ui.label(
                            RichText::new(format!(
                                "{} · {} · {}",
                                installer_label(app.installer_type),
                                quiet_label(app.quiet_support),
                                app.source_label()
                            ))
                            .size(11.0)
                            .color(tokens.text_muted),
                        );
                        if !wizard.is_force() {
                            for warning in app_warnings(app) {
                                ui.label(RichText::new(warning).size(11.0).color(tokens.warning));
                            }
                        }
                        if wizard.is_force() {
                            if let Some(location) = &app.install_location {
                                ui.label(
                                    RichText::new(format!(
                                        "{}：{}",
                                        if app.id.starts_with("directory:") {
                                            "将删除的目录（移到回收站）"
                                        } else {
                                            "残留扫描根目录"
                                        },
                                        location.display()
                                    ))
                                    .size(11.0)
                                    .color(tokens.text_muted),
                                );
                            }
                        }
                        if !wizard.is_force()
                            && wizard.options.quiet_overrides.contains_key(&app.id)
                        {
                            ui.label(
                                RichText::new("自定义静默参数")
                                    .size(11.0)
                                    .color(tokens.accent_text),
                            );
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                        if ghost_button(ui, "删除").clicked() {
                            remove = Some(index);
                        }
                    });
                });
                if index + 1 < wizard.apps.len() {
                    crate::ui::hairline(ui, tokens.divider);
                }
            }
        });
    });
    if let Some(index) = remove {
        wizard.remove_app(index);
    }
    let dead_ids = wizard.dead_registry_queued_ids(dead);
    if !dead_ids.is_empty() {
        ui.add_space(6.0);
        notice(
            ui,
            Tone::Warning,
            "部分所选应用没有卸载程序可执行文件，无法正常运行。",
        );
        if secondary_button(ui, "改为删除失效条目…").clicked() {
            remove_dead.extend(dead_ids);
            wizard.close();
        }
    }
    if !wizard.protected_skipped.is_empty() {
        ui.add_space(6.0);
        let names = wizard
            .protected_skipped
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let more = wizard.protected_skipped.len().saturating_sub(3);
        let suffix = if more > 0 {
            format!(" 及另外 {more} 个")
        } else {
            String::new()
        };
        notice(
            ui,
            Tone::Neutral,
            &format!(
                "已跳过 {} 个受保护应用：{names}{suffix}。取消保护后可将其包括在内。",
                wizard.protected_skipped.len()
            ),
        );
    }
    if !wizard.force_skipped.is_empty() {
        ui.add_space(6.0);
        let names = wizard
            .force_skipped
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let more = wizard.force_skipped.len().saturating_sub(3);
        let suffix = if more > 0 {
            format!(" 及另外 {more} 个")
        } else {
            String::new()
        };
        notice(
            ui,
            Tone::Warning,
            &format!(
                "已跳过 {} 个强制卸载无法安全删除的应用：{names}{suffix}。",
                wizard.force_skipped.len()
            ),
        );
    }
    ui.add_space(8.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let next = ui
            .add_enabled_ui(wizard.can_start(), |ui| primary_button(ui, "下一步"))
            .inner;
        let next = if wizard.is_force() && !wizard.force_confirmed {
            next.on_disabled_hover_text(
                "确认你理解强制卸载会跳过原生卸载程序",
            )
        } else {
            next
        };
        if next.clicked() {
            wizard.begin_options();
        }
        if ghost_button(ui, "取消").clicked() {
            wizard.close();
        }
    });
    restart
}

fn force_confirmation_checkbox(ui: &mut Ui, confirmed: &mut bool) -> egui::Response {
    let before = *confirmed;
    let response = fluent_checkbox_row(
        ui,
        *confirmed,
        "我了解强制卸载会跳过原生卸载程序",
        true,
    );
    if response.clicked() {
        *confirmed = !*confirmed;
    }
    // egui treats Enter as a primary click for focused widgets. Force Review
    // reserves its checkbox for an explicit pointer click or Space, so undo
    // any Enter-driven toggle before it can satisfy `can_start`.
    if response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)) {
        *confirmed = before;
    }
    response.on_hover_text(
        "强制卸载运行开始前必须确认。点击复选框，或在复选框获得焦点时按空格键；按 Enter 键绝不会确认。",
    )
}

fn app_warnings(app: &AppEntry) -> Vec<String> {
    let mut warnings = Vec::new();
    if app.source == AppSource::Steam {
        warnings.push("Steam 应用必须通过 Steam 卸载。".into());
    }
    if app.source != AppSource::AppX
        && app
            .uninstall_string
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
        && app
            .quiet_uninstall_string
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
    {
        warnings.push("无卸载命令；此应用将失败。".into());
    }
    if app.is_system_component {
        warnings.push("已选择系统组件。".into());
    }
    if app.quiet_support == rbu_core::QuietSupport::Unsupported {
        warnings.push("已知该安装程序需要交互操作。".into());
    }
    if app
        .uninstaller_command()
        .is_some_and(rbu_core::util::is_launcher_protocol)
    {
        warnings.push(
            "卸载会移交外部启动器，无法无人值守运行；RBU 将跳过它。"
                .into(),
        );
    }
    warnings
}

trait AppSourceLabel {
    fn source_label(&self) -> &'static str;
}

impl AppSourceLabel for AppEntry {
    fn source_label(&self) -> &'static str {
        crate::state::sort::source_label(self.source)
    }
}

#[cfg(test)]
mod tests {
    use super::force_confirmation_checkbox;
    use egui::{Context, Event, Key, Modifiers, RawInput};

    fn key_event(key: Key) -> Event {
        Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn enter_never_confirms_force_checkbox_while_space_does() {
        let ctx = Context::default();
        let mut confirmed = false;
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            let response = force_confirmation_checkbox(ui, &mut confirmed);
            response.request_focus();
        });
        let _ = ctx.run_ui(
            RawInput {
                events: vec![key_event(Key::Enter)],
                ..Default::default()
            },
            |ui| {
                let _ = force_confirmation_checkbox(ui, &mut confirmed);
            },
        );
        assert!(
            !confirmed,
            "Enter must not confirm the Force Review checkbox"
        );
        let _ = ctx.run_ui(
            RawInput {
                events: vec![key_event(Key::Space)],
                ..Default::default()
            },
            |ui| {
                let _ = force_confirmation_checkbox(ui, &mut confirmed);
            },
        );
        assert!(confirmed, "Space toggles the focused Force Review checkbox");
    }
}
