//! Startup chrome: the action toolbar, warning banner, loading card, and empty
//! states. Search and filters live in the collapsible left sidebar.

use super::*;
use crate::ui::toolbar::{rescan_button, sidebar_toggle_button};

/// What the command bar asked the view to apply after the paint.
#[derive(Default)]
pub(super) struct BarOutput {
    pub rescan: bool,
    pub action: Option<BulkAction>,
    pub restart_as_admin: bool,
    pub toggle_sidebar: bool,
}

pub(super) fn loading_card(ui: &mut Ui, tokens: &theme::Tokens) {
    egui::Frame::new()
        .fill(tokens.surface)
        .stroke(egui::Stroke::new(1.0, tokens.border))
        .corner_radius(6)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new("正在加载启动项…")
                        .size(12.0)
                        .color(tokens.text_muted),
                );
            });
        });
}

pub(super) fn warnings(
    ui: &mut Ui,
    listing: &StartupListing,
    warning_ids: &BTreeSet<String>,
    tokens: &theme::Tokens,
) -> bool {
    let missing: Vec<&StartupEntry> = listing
        .entries
        .iter()
        .filter(|entry| warning_ids.contains(&entry.id))
        .collect();
    let total = listing.failures.len() + missing.len();
    if total == 0 {
        return false;
    }
    egui::Frame::new()
        .fill(tokens.warning_soft)
        .stroke(egui::Stroke::new(1.0, tokens.warning_border))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::CollapsingHeader::new(
                RichText::new(format!("启动警告（{total}）"))
                    .size(12.0)
                    .strong()
                    .color(tokens.warning),
            )
            .id_salt("startup-warnings")
            .default_open(false)
            .show_background(false)
            .show(ui, |ui| {
                for failure in &listing.failures {
                    ui.label(
                        RichText::new(format!("{}: {}", failure.source.label(), failure.message))
                            .size(12.0)
                            .color(tokens.text),
                    );
                }
                for entry in &missing {
                    ui.label(
                        RichText::new(format!(
                            "{}：未找到目标（{}）",
                            entry.name, entry.command
                        ))
                        .size(12.0)
                        .color(tokens.text),
                    );
                }
            });
        });
    true
}

/// Applications-style action bar: the sidebar collapse toggle on the left and
/// the Startup actions right-aligned, matching the Applications toolbars.
pub(super) fn toolbar(
    ui: &mut Ui,
    state: &mut StartupUiState,
    plan: &BulkPlan,
    sidebar_collapsed: bool,
) -> BarOutput {
    let mut output = BarOutput::default();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if sidebar_toggle_button(ui, sidebar_collapsed).clicked() {
            output.toggle_sidebar = true;
        }
        action_cluster(ui, state, plan, &mut output);
    });

    if plan.skipped > 0 {
        elevation_notice(ui, plan, &mut output);
    }
    output
}

fn action_cluster(
    ui: &mut Ui,
    state: &mut StartupUiState,
    plan: &BulkPlan,
    output: &mut BarOutput,
) {
    let selected = state.selection.count();
    let busy = state.busy;
    let blocked = selected > 0 && plan.is_empty();
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let label = if selected > 0 {
            format!("删除所选（{selected}）")
        } else {
            "删除所选".to_owned()
        };
        let delete = ui
            .add_enabled_ui(!busy && selected > 0 && !blocked, |ui| {
                danger_button(ui, label)
            })
            .inner;
        let delete = if blocked {
            delete.on_disabled_hover_text(MACHINE_ELEVATION_REASON)
        } else if selected == 0 {
            delete.on_disabled_hover_text("选择要删除的启动项")
        } else {
            delete.on_hover_text("删除所选启动项")
        };
        if delete.clicked() {
            output.action = Some(BulkAction::Delete);
        }

        let rescan = ui
            .add_enabled_ui(!state.loading, |ui| rescan_button(ui, state.loading))
            .inner;
        if rescan
            .on_hover_text(if state.loading {
                "正在重新加载启动项…"
            } else {
                "重新加载启动项 (F5)"
            })
            .clicked()
        {
            output.rescan = true;
        }

        // Present only with a selection, mirroring `Export selected` next to the
        // Applications Rescan.
        if selected > 0 {
            for (action, label) in [
                (BulkAction::Disable, "禁用"),
                (BulkAction::Enable, "启用"),
            ] {
                let button = ui
                    .add_enabled_ui(!busy && !blocked, |ui| secondary_button(ui, label))
                    .inner;
                let button = if blocked {
                    button.on_disabled_hover_text(MACHINE_ELEVATION_REASON)
                } else {
                    button.on_hover_text(match action {
                        BulkAction::Enable => "让每个所选条目随 Windows 启动",
                        _ => "阻止每个所选条目随 Windows 启动",
                    })
                };
                if button.clicked() {
                    output.action = Some(action);
                }
            }
        }
    });
}

/// Compact administration notice under the bar, never a banner over the table.
fn elevation_notice(ui: &mut Ui, plan: &BulkPlan, output: &mut BarOutput) {
    let tokens = *theme::tokens(ui);
    let text = if plan.skipped == 1 {
        "1 个全机范围条目需要管理员权限".to_owned()
    } else {
        format!("{} 个全机条目需要管理员权限", plan.skipped)
    };
    ui.add_space(4.0);
    egui::Frame::new()
        .fill(tokens.warning_soft)
        .stroke(egui::Stroke::new(1.0, tokens.warning_border))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(text).size(11.5).color(tokens.warning))
                    .on_hover_text(MACHINE_ELEVATION_REASON);
                if ghost_button(ui, "以管理员身份重启")
                    .on_hover_text("以提升的权限重新启动 RBU，以访问全机范围的条目")
                    .clicked()
                {
                    output.restart_as_admin = true;
                }
            });
        });
}

pub(super) fn filtered_empty(ui: &mut Ui, state: &mut StartupUiState, tokens: &theme::Tokens) {
    let mut cleared = false;
    egui::Frame::new()
        .fill(tokens.surface)
        .stroke(egui::Stroke::new(1.0, tokens.border))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(120.0);
            ui.vertical_centered(|ui| {
                ui.add_space(18.0);
                ui.label(theme::semibold("没有启动项匹配", 13.0));
                ui.add_space(2.0);
                ui.label(
                    RichText::new("调整搜索或清除筛选标签。")
                        .size(12.0)
                        .color(tokens.text_muted),
                );
                ui.add_space(8.0);
                if ghost_button(ui, "清除搜索和筛选").clicked() {
                    cleared = true;
                }
            });
        });
    if cleared {
        state.query.clear();
        state.filters = StartupFilters::default();
    }
}

pub(super) fn empty_hint(ui: &mut Ui) {
    let tokens = *theme::tokens(ui);
    egui::Frame::new()
        .fill(tokens.surface)
        .stroke(egui::Stroke::new(1.0, tokens.border))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(140.0);
            ui.vertical_centered(|ui| {
                ui.add_space(24.0);
                ui.label(theme::semibold("未找到启动项", 14.0));
                ui.add_space(2.0);
                ui.label(
                    RichText::new(
                        "未找到 Run 项、启动文件夹项目或计划任务。",
                    )
                    .size(12.0)
                    .color(tokens.text_muted),
                );
            });
        });
}
