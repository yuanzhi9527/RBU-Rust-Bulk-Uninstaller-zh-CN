//! Row context menu: the per-app actions, the nested `Copy` submenu, and the
//! bulk-aware hide/unhide entries.

use super::rows::RowView;
use super::*;
use crate::state::filters::AppTag;

/// Label for the bulk-aware hide/unhide item.
fn hide_label(show_hidden: bool, count: usize) -> String {
    match (show_hidden, count) {
        (true, 1) => "取消隐藏应用".to_owned(),
        (true, count) => format!("取消隐藏 {count} 个所选应用"),
        (false, 1) => "隐藏应用".to_owned(),
        (false, count) => format!("隐藏所选的 {count} 个应用"),
    }
}

fn protect_label(protected: bool) -> &'static str {
    if protected {
        "取消保护应用"
    } else {
        "保护应用"
    }
}

/// The Hidden tab is a management view: an app has to be unhidden before it
/// can be uninstalled, so neither the separator nor the `Uninstall` item is
/// painted there.
fn shows_uninstall(show_hidden: bool) -> bool {
    !show_hidden
}

pub(super) fn show(response: egui::Response, view: &mut RowView<'_>) {
    let mut menu_response = response;
    // Stable per-app id: opening the Inspector changes the table column
    // mask and width, which must not reset this popup's open state.
    menu_response.id = egui::Id::new(("applications-row-context-menu", view.app_id));
    menu_response.context_menu(|ui| {
        if ui.button("显示详情").clicked() {
            view.actions.push(RowAction::Focus(view.app_id.to_owned()));
            ui.close();
        }
        ui.separator();
        let open_dir = view.app.install_location.is_some();
        if ui
            .add_enabled(open_dir, egui::Button::new("打开安装位置"))
            .clicked()
        {
            view.actions
                .push(RowAction::OpenInstallDir(view.app_id.to_owned()));
            ui.close();
        }
        if ui
            .add_enabled(
                view.app.registry_key.is_some(),
                egui::Button::new("在注册表编辑器中打开"),
            )
            .clicked()
        {
            view.actions
                .push(RowAction::OpenRegedit(view.app_id.to_owned()));
            ui.close();
        }
        // On-demand Authenticode check for this one row: enabled
        // whenever a local uninstaller resolved at scan time.
        let has_uninstaller = view.model.has_uninstaller(view.app_id);
        let verifying = view.model.is_verifying(view.app_id);
        let verify_label = if verifying {
            "正在验证签名…"
        } else {
            "验证签名"
        };
        if ui
            .add_enabled(
                has_uninstaller && !verifying,
                egui::Button::new(verify_label),
            )
            .on_hover_text(if has_uninstaller {
                "检查卸载程序的 Authenticode 签名"
            } else {
                "未找到本地卸载程序可执行文件"
            })
            .clicked()
        {
            view.actions
                .push(RowAction::VerifySignature(view.app_id.to_owned()));
            ui.close();
        }
        if ui.button("网页搜索").clicked() {
            view.actions
                .push(RowAction::SearchWeb(view.app_id.to_owned()));
            ui.close();
        }
        ui.menu_button("复制", |ui| {
            let location = view
                .app
                .install_location
                .as_ref()
                .map(|path| path.display().to_string());
            let command = view.app.uninstaller_command();
            let registry = registry_path(view.app);
            copy_item(
                ui,
                "名称",
                "名称",
                Some(&view.app.display_name),
                view.actions,
            );
            copy_item(
                ui,
                "发布者",
                "发布者",
                view.app.publisher.as_deref(),
                view.actions,
            );
            copy_item(
                ui,
                "版本",
                "版本",
                view.app.version.as_deref(),
                view.actions,
            );
            copy_item(
                ui,
                "安装位置",
                "安装位置",
                location.as_deref(),
                view.actions,
            );
            copy_item(
                ui,
                "卸载命令",
                "卸载命令",
                command,
                view.actions,
            );
            // The digest needs a real file, so it is disabled when
            // the tokenizer resolved nothing.
            if ui
                .add_enabled(has_uninstaller, egui::Button::new("卸载程序 SHA-256"))
                .on_hover_text(if has_uninstaller {
                    "复制卸载程序可执行文件的小写 SHA-256"
                } else {
                    "未找到本地卸载程序可执行文件"
                })
                .clicked()
            {
                view.actions
                    .push(RowAction::CopyUninstallerDigest(view.app_id.to_owned()));
                ui.close();
            }
            copy_item(
                ui,
                "注册表项",
                "注册表项",
                registry.as_deref(),
                view.actions,
            );
            copy_item(ui, "应用 ID", "应用 ID", Some(&view.app.id), view.actions);
            ui.separator();
            copy_item(
                ui,
                "复制摘要",
                "summary",
                Some(&copy_summary(view.app, location.as_deref())),
                view.actions,
            );
        });
        ui.menu_button("标签", |ui| {
            let current = view.model.tags_for(view.app_id);
            for tag in AppTag::ALL {
                let active = current.contains(&tag);
                let mut button = egui::Button::new(tag.label()).selected(active);
                if active {
                    button = button.right_text("✓");
                }
                if ui.add(button).clicked() {
                    let mut next = current.clone();
                    if active {
                        next.remove(&tag);
                    } else {
                        next.insert(tag);
                    }
                    view.actions.push(RowAction::SetTags {
                        id: view.app_id.to_owned(),
                        tags: next,
                    });
                    ui.close();
                }
            }
            ui.separator();
            if ui
                .add_enabled(!current.is_empty(), egui::Button::new("清除标签"))
                .clicked()
            {
                view.actions.push(RowAction::SetTags {
                    id: view.app_id.to_owned(),
                    tags: BTreeSet::new(),
                });
                ui.close();
            }
        });
        if ui.button("编辑标签和备注").clicked() {
            view.actions
                .push(RowAction::EditNote(view.app_id.to_owned()));
            ui.close();
        }
        ui.separator();
        // Exporting always acts on the selection, the same target the
        // selection bar and the Tools ▾ entry use.
        if ui
            .add_enabled(
                !view.model.selected.is_empty(),
                egui::Button::new("导出所选…"),
            )
            .on_hover_text("将所选应用写为应用 ID、CSV 或 JSON")
            .on_disabled_hover_text("先选择一个或多个应用")
            .clicked()
        {
            view.actions.push(RowAction::ExportSelected);
            ui.close();
        }

        // Hiding is bulk-aware: right-clicking inside a multi-row
        // selection acts on the whole selection.
        let bulk = view.model.selected.contains(view.app_id) && view.model.selected.len() > 1;
        let targets: Vec<String> = if bulk {
            view.model.selected.iter().cloned().collect()
        } else {
            vec![view.app_id.to_owned()]
        };
        let count = targets.len();
        let label = hide_label(view.model.show_hidden, count);
        if ui.button(label).clicked() {
            let action = if view.model.show_hidden {
                RowAction::UnhideApps(targets)
            } else {
                RowAction::HideApps(targets)
            };
            view.actions.push(action);
            ui.close();
        }

        if ui
            .button(protect_label(view.model.is_protected(view.app_id)))
            .on_hover_text(if view.model.is_protected(view.app_id) {
                "重新将该应用纳入批量卸载"
            } else {
                "将此应用排除在批量卸载和卸载队列之外"
            })
            .clicked()
        {
            view.actions
                .push(RowAction::ToggleProtect(view.app_id.to_owned()));
            ui.close();
        }

        if view.model.is_dead_registry(view.app_id) {
            let selected_dead = if view.model.selected.contains(view.app_id) {
                view.model
                    .selected
                    .iter()
                    .filter(|id| view.model.is_dead_registry(id))
                    .count()
            } else {
                0
            };
            let label = if selected_dead > 1 {
                format!("删除 {selected_dead} 个失效的注册表条目…")
            } else {
                "删除失效的注册表条目…".to_owned()
            };
            if ui
                .add_enabled(view.can_remove, egui::Button::new(label))
                .clicked()
            {
                view.actions
                    .push(RowAction::RemoveDeadRegistry(view.app_id.to_owned()));
                ui.close();
            }
        }
        if shows_uninstall(view.model.show_hidden) {
            ui.separator();
            // Protected apps are refused by the queue, so the item explains the
            // block instead of silently doing nothing.
            let protected = view.model.is_protected(view.app_id);
            if ui
                .add_enabled(!protected, egui::Button::new("卸载"))
                .on_disabled_hover_text("取消保护该应用以卸载它")
                .clicked()
            {
                view.actions
                    .push(RowAction::Uninstall(view.app_id.to_owned()));
                ui.close();
            }
            let force_block = crate::state::view_model::force_block_reason(view.app, protected);
            let force = ui.add_enabled(
                !protected && force_block.is_none(),
                egui::Button::new("强制卸载"),
            );
            let force = if protected {
                force.on_disabled_hover_text("取消保护该应用以卸载它")
            } else if let Some(reason) = force_block.as_deref() {
                force.on_disabled_hover_text(reason)
            } else {
                force
                    .on_hover_text("跳过厂商卸载程序，仅删除检测到的残留")
            };
            if force.clicked() {
                view.actions
                    .push(RowAction::ForceUninstall(view.app_id.to_owned()));
                ui.close();
            }
        }
    });
}

fn copy_item(
    ui: &mut egui::Ui,
    label: &str,
    noun: &str,
    value: Option<&str>,
    actions: &mut Vec<RowAction>,
) {
    let value = value.filter(|value| !value.trim().is_empty());
    if ui
        .add_enabled(value.is_some(), egui::Button::new(label))
        .clicked()
    {
        if let Some(value) = value {
            actions.push(RowAction::Copy {
                label: noun.to_owned(),
                text: value.to_owned(),
            });
        }
        ui.close();
    }
}

fn copy_summary(app: &AppEntry, location: Option<&str>) -> String {
    let command = app.uninstaller_command();
    let or_dash = |value: Option<&str>| {
        value
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("—")
            .to_owned()
    };
    format!(
        "名称：{}\\n发布者：{}\\n版本：{}\\n来源：{}\\n位置：{}\\n卸载：{}",
        app.display_name,
        or_dash(app.publisher.as_deref()),
        or_dash(app.version.as_deref()),
        source_label(app.source),
        or_dash(location),
        or_dash(command),
    )
}

fn column_toggle(ui: &mut Ui, label: &str, value: &mut bool, changed: &mut bool) {
    if crate::ui::fluent_checkbox_row(ui, *value, label, true).clicked() {
        *value = !*value;
        *changed = true;
    }
}

/// Header right-click popover: per-column visibility checkboxes plus a reset.
/// The popup stays open across toggles so several columns can be flipped in one
/// visit; clicks outside or Escape dismiss it. The caller has already opened
/// the popup id when the secondary click landed anywhere on the header band.
pub(super) fn column_chooser(
    _ui: &mut Ui,
    header: &egui::Response,
    current: ColumnVisibility,
    actions: &mut Vec<RowAction>,
) {
    let popup_id = egui::Id::new("apps-column-chooser");
    egui::Popup::from_response(header)
        .id(popup_id)
        .open_memory(None)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(4.0)
        .show(|ui| {
            ui.set_min_width(190.0);
            let tokens = *theme::tokens(ui);
            ui.label(theme::semibold("列", 12.0).color(tokens.text));
            ui.add_space(4.0);
            let mut next = current;
            let mut changed = false;
            column_toggle(ui, "发布者", &mut next.publisher, &mut changed);
            column_toggle(ui, "版本", &mut next.version, &mut changed);
            column_toggle(ui, "安装日期", &mut next.install_date, &mut changed);
            column_toggle(ui, "来源", &mut next.source, &mut changed);
            column_toggle(ui, "证书", &mut next.certificate, &mut changed);
            column_toggle(ui, "静默", &mut next.quiet, &mut changed);
            column_toggle(ui, "启动", &mut next.boot, &mut changed);
            if changed {
                actions.push(RowAction::SetColumnVisibility(next));
            }
            ui.add_space(4.0);
            ui.separator();
            if crate::ui::ghost_button(ui, "重置列").clicked()
                && next != ColumnVisibility::default()
            {
                actions.push(RowAction::SetColumnVisibility(ColumnVisibility::default()));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hide_labels_name_the_action_not_the_view() {
        assert_eq!(hide_label(false, 1), "Hide app");
        assert_eq!(hide_label(true, 1), "Unhide app");
        assert_eq!(hide_label(false, 3), "Hide 3 selected apps");
        assert_eq!(hide_label(true, 3), "Unhide 3 selected apps");
    }

    #[test]
    fn hidden_tab_has_no_uninstall_tail_and_no_dangling_separator() {
        assert!(shows_uninstall(false));
        assert!(
            !shows_uninstall(true),
            "the Hidden tab must not paint the separator or the Uninstall item"
        );
    }
}
