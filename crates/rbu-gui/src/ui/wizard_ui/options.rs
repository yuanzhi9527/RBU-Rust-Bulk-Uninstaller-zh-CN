//! Options stage: uninstall behavior and safety switches.

use super::*;

fn option_row(ui: &mut Ui, value: &mut bool, label: &str, description: &str, tooltip: &str) {
    let tokens = *theme::tokens(ui);
    if fluent_checkbox_row(ui, *value, label, true)
        .on_hover_text(tooltip)
        .clicked()
    {
        *value = !*value;
    }
    ui.label(
        RichText::new(description)
            .size(11.0)
            .color(tokens.text_muted),
    );
    ui.add_space(4.0);
}

pub(super) fn show(
    ui: &mut Ui,
    wizard: &mut WizardState,
    commands: &Sender<GuiCommand>,
    elevated: bool,
) -> bool {
    let force = wizard.is_force();
    let tokens = *theme::tokens(ui);
    card(ui, |ui| {
        section_title(ui, "卸载行为");
        ui.add_space(4.0);
        if force {
            ui.horizontal(|ui| {
                badge(
                    ui,
                    "强制模式",
                    Tone::Danger,
                    "本次运行跳过厂商卸载程序",
                );
                ui.label(
                    RichText::new("已跳过原生卸载程序 · 静默选项不适用")
                        .size(12.0)
                        .color(tokens.text_muted),
                );
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "仅清理检测到的残留文件、注册表项和快捷方式。绝不会启动厂商卸载程序。",
                )
                .size(11.5)
                .color(tokens.text_muted),
            );
        } else {
            option_row(
                ui,
                &mut wizard.options.quiet,
                "静默模式",
                "有静默命令时使用静默命令；否则交互运行。此选择会被记住。",
                "有静默卸载命令时使用；否则交互运行。此选择会为新的卸载运行保存。",
            );
            option_row(
                ui,
                &mut wizard.options.kill_locking,
                "自动结束占用进程",
                "关闭时，每个锁定应用都会征求同意；此选择会被记住。",
                "关闭时，每个锁定应用在结束进程前都会征求同意。此选择会为新的卸载运行保存。",
            );
        }
    });
    ui.add_space(8.0);
    let restart = elevation_notice(ui, wizard, elevated);
    card(ui, |ui| {
        section_title(ui, "安全性");
        ui.add_space(4.0);
        if force {
            ui.horizontal(|ui| {
                badge(
                    ui,
                    "必须备份",
                    Tone::Warning,
                    "强制卸载在清理前始终备份注册表残留",
                );
                ui.label(
                    RichText::new("注册表残留会在清理前备份为 .reg 文件。")
                        .size(11.5)
                        .color(tokens.text_muted),
                );
            });
        } else {
            option_row(
                ui,
                &mut wizard.options.restore_point,
                "创建还原点",
                "需要提升权限。如果创建失败，将在日志中提示并继续卸载；此选择会被记住。",
                "创建还原点需要提升权限；失败会在日志中提示并继续卸载。此选择会保存并用于新的卸载运行。",
            );
            option_row(
                ui,
                &mut wizard.options.backup_registry,
                "清理前备份注册表残留",
                "注册表残留始终需要 .reg 备份；否则将保留它们。此选择会被记住。",
                "注册表残留始终需要 .reg 备份。如果关闭此项，将保留注册表残留，仅清理文件。此选择会保存并用于新的卸载运行。",
            );
        }
    });

    if !force {
        let missing_quiet = wizard
            .apps
            .iter()
            .filter(|app| {
                app.quiet_uninstall_string
                    .as_deref()
                    .is_none_or(|value| value.trim().is_empty())
                    && !wizard.options.quiet_overrides.contains_key(&app.id)
            })
            .count();
        if missing_quiet > 0 {
            ui.add_space(8.0);
            notice(
                ui,
                Tone::Warning,
                &format!(
                    "{missing_quiet} 个应用没有静默卸载命令，可能会显示交互式卸载程序。"
                ),
            );
        }
        let overridden = wizard
            .apps
            .iter()
            .filter(|app| wizard.options.quiet_overrides.contains_key(&app.id))
            .count();
        if overridden > 0 && wizard.options.quiet {
            ui.add_space(8.0);
            notice(
                ui,
                Tone::Accent,
                &format!("{overridden} 个应用将使用检查器中保存的自定义静默参数运行。"),
            );
        }
        if !wizard.options.backup_registry {
            ui.add_space(8.0);
            notice(
                ui,
                Tone::Warning,
                "备份已关闭：不会删除注册表残留键。",
            );
        }
    }

    ui.add_space(8.0);
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let start = ui
            .add_enabled_ui(wizard.can_start(), |ui| {
                primary_button(ui, "开始卸载")
            })
            .inner;
        let start = if force && !wizard.force_confirmed {
            start.on_disabled_hover_text("请先在“检查”步骤确认强制卸载")
        } else {
            start
        };
        if start.clicked() {
            let ids = wizard.start();
            // Directory-uninstall entries are synthesized in the GUI and are
            // not in the worker's discovered catalog; send them along.
            let extra_apps: Vec<_> = wizard
                .apps
                .iter()
                .filter(|app| app.id.starts_with("directory:"))
                .cloned()
                .collect();
            if !ids.is_empty()
                && commands
                    .send(GuiCommand::StartUninstall {
                        app_ids: ids,
                        extra_apps,
                        options: wizard.options.clone(),
                    })
                    .is_err()
            {
                wizard.error = Some("引擎工作进程未运行".into());
            }
        }
        if secondary_button(ui, "返回").clicked() {
            wizard.back_to_review();
        }
        if ghost_button(ui, "取消").clicked() {
            wizard.close();
        }
    });
    restart
}
