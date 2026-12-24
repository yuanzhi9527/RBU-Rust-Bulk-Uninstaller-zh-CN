//! Uninstall History modal: recorded removals, the space they reclaimed, and
//! the registry backups those runs left behind.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use egui::{Align, CornerRadius, Id, Layout, Margin, Rect, RichText, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};

use crate::state::history::{HistoryView, RemovalOutcome, UninstallHistory, UninstallHistoryEntry};
use crate::state::view_model::format_size;
use crate::theme;
use crate::ui::toolbar::filter_field;
use crate::ui::{
    badge, danger_button, danger_ghost_button, ghost_button, hairline, notice, primary_button,
    secondary_button, Tone,
};
use crate::worker::GuiCommand;

/// Wider than the other modals because the history table needs five columns.
const MODAL_MAX_WIDTH: f32 = 680.0;
const MODAL_MIN_WIDTH: f32 = 420.0;
const TABLE_HEIGHT: f32 = 300.0;
const HEADER_HEIGHT: f32 = 32.0;
const ROW_HEIGHT: f32 = 34.0;
const DATE_WIDTH: f32 = 108.0;
const SOURCE_WIDTH: f32 = 96.0;
const RECLAIMED_WIDTH: f32 = 92.0;
const OUTCOME_WIDTH: f32 = 122.0;
/// Leading inset of the first table column, shared with the app table's gutter.
const CELL_INSET: f32 = 10.0;

/// Open/closed state plus the transient bits the modal owns.
#[derive(Default)]
pub struct HistoryUiState {
    pub open: bool,
    pub query: String,
    /// First click on `Clear history` arms the inline confirmation.
    pub clear_armed: bool,
    pub error: Option<String>,
    /// Selected row, by history index. The backup actions act on this entry.
    pub selected: Option<usize>,
    /// First click on `Restore .reg` arms the inline confirmation.
    pub restore_armed: bool,
    /// The open modal already landed on its newest backup.
    preselected: bool,
    /// A restore is in flight; the actions stay disabled until it reports.
    pub restoring: bool,
    /// One-line result of the last restore, kept beside the path it touched.
    notice: Option<String>,
    /// Backup folder and its `.reg` files, for each entry that has them.
    backups: BTreeMap<usize, (PathBuf, Vec<PathBuf>)>,
    /// A worker snapshot has been installed since the last open/clear, so the
    /// modal may preselect from it. Painting never probes folders itself.
    backups_ready: bool,
    /// Memoized filtered rows and pre-formatted UTC timestamps.
    view: HistoryView,
}

impl HistoryUiState {
    /// Open with a clean filter and an unarmed clear action.
    pub fn begin(&mut self) {
        self.open = true;
        self.query.clear();
        self.clear_armed = false;
        self.restore_armed = false;
        self.restoring = false;
        self.preselected = false;
        self.error = None;
        self.notice = None;
        self.selected = None;
        // The worker re-enumerates the folders on open: the user may have
        // deleted them since the last look, so the stale cache cannot select.
        self.backups.clear();
        self.backups_ready = false;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.clear_armed = false;
        self.restore_armed = false;
    }

    /// Row indices that match `query`.
    ///
    /// The modal repaints on every pointer move, so the filter must not re-run
    /// unless the query or the history actually changed.
    fn sync(&mut self, history: &UninstallHistory) {
        self.view.sync(history, &self.query);
        self.prune_selection();
    }

    /// Installs the backup enumeration the worker computed off the UI thread.
    ///
    /// Pruning runs here too: a folder the worker no longer finds drops the
    /// selection (and any armed restore) in the same drain that installs it.
    pub fn install_backups(&mut self, backups: BTreeMap<usize, (PathBuf, Vec<PathBuf>)>) {
        self.backups = backups;
        self.backups_ready = true;
        self.prune_selection();
    }

    /// Drops the cache and selection immediately, before the worker's fresh
    /// snapshot (or lack of one) arrives.
    pub fn clear_backups(&mut self) {
        self.backups.clear();
        self.backups_ready = false;
        self.preselected = false;
        self.selected = None;
        self.restore_armed = false;
    }

    /// Keeps the selection honest: a row that stopped having backups loses it.
    fn prune_selection(&mut self) {
        if let Some(index) = self.selected {
            if !self.backups.contains_key(&index) {
                self.selected = None;
                self.restore_armed = false;
            }
        }
    }

    /// Selects the row a click landed on; rows without backups clear it.
    pub fn select(&mut self, index: usize) {
        if self.selected == Some(index) {
            return;
        }
        self.selected = self.backups.contains_key(&index).then_some(index);
        self.restore_armed = false;
        self.notice = None;
    }

    /// Folder and `.reg` files of the selected entry.
    pub fn selected_backup(&self) -> Option<(&Path, &[PathBuf])> {
        let index = self.selected?;
        let (directory, files) = self.backups.get(&index)?;
        Some((directory.as_path(), files.as_slice()))
    }

    /// Whether the worker's cache found a usable backup for this row.
    pub fn has_backup(&self, index: usize) -> bool {
        self.backups.contains_key(&index)
    }

    /// Esc and backdrop dismissal wait for an in-flight restore to report.
    pub fn can_dismiss(&self) -> bool {
        !self.restoring
    }

    /// Newest entry that still has backups, so opening History lands on
    /// something actionable.
    pub fn newest_backup(&self) -> Option<usize> {
        self.backups.keys().next().copied()
    }

    /// Drop the memo when a reload replaces the backing history wholesale,
    /// because a fresh file starts at generation zero again.
    pub fn invalidate_view(&mut self) {
        self.view = HistoryView::default();
    }

    /// Folds a restore result back into the modal.
    pub fn on_restored(&mut self, result: Result<String, String>) {
        self.restoring = false;
        self.restore_armed = false;
        match result {
            Ok(message) => {
                self.error = None;
                self.notice = Some(message);
            }
            Err(message) => {
                self.notice = None;
                self.error = Some(message);
            }
        }
    }
}

pub fn show(
    ctx: &egui::Context,
    state: &mut HistoryUiState,
    history: &mut UninstallHistory,
    commands: &Sender<GuiCommand>,
    restore_blocked: bool,
) {
    if !state.open {
        return;
    }
    let tokens = theme::tokens_for(ctx.style_of(ctx.theme()).visuals.dark_mode);
    let frame = egui::Frame::new()
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(16.0);
    let viewport_width = ctx.content_rect().width();
    let width = (viewport_width - 96.0).clamp(MODAL_MIN_WIDTH, MODAL_MAX_WIDTH);
    let modal_id = Id::new("rbu-uninstall-history-modal");
    // The footer carries two-step destructive actions (Clear history, Restore
    // .reg). Consume plain Enter before the body so a focused danger button
    // can never fire accidentally; text-field focus is exempt by the helper.
    let _ = crate::ui::modal::primary_enter(ctx, modal_id, false, true);

    let modal = egui::Modal::new(modal_id)
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(128))
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.label(theme::semibold("卸载历史", 16.0));

            ui.add_space(8.0);
            summary(ui, history, tokens);

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                filter_field(
                    ui,
                    Id::new("rbu-history-filter"),
                    &mut state.query,
                    "筛选历史记录…",
                );
                if !state.query.is_empty() && ghost_button(ui, "清除筛选").clicked() {
                    state.query.clear();
                }
            });

            state.sync(history);
            // Land once on the newest run that still has a backup, so the
            // actions below start with a target; after that the selection is
            // the user's, including a deliberate "无备份" row.
            // Wait for the worker's fresh cache: preselecting from an empty
            // pre-load cache would miss the newest backup entirely.
            if !state.preselected && state.backups_ready {
                state.preselected = true;
                state.selected = state.newest_backup();
            }

            ui.add_space(8.0);
            if state.view.is_empty() {
                empty_state(ui, state, tokens);
            } else {
                table(ui, history, state, tokens);
            }

            if state.selected.is_some() {
                ui.add_space(8.0);
                backup_strip(ui, state, tokens, commands, restore_blocked);
            }

            if let Some(error) = &state.error {
                ui.add_space(6.0);
                notice(ui, Tone::Danger, error);
            } else if let Some(message) = &state.notice {
                ui.add_space(6.0);
                notice(ui, Tone::Success, message);
            }

            // Pinned footer: neither action scrolls with the table.
            ui.add_space(10.0);
            hairline(ui, tokens.divider);
            ui.add_space(8.0);
            footer(ui, state, history, tokens, commands);
        });

    if modal.should_close() && state.can_dismiss() {
        state.close();
    }
}

fn summary(ui: &mut egui::Ui, history: &UninstallHistory, tokens: &theme::Tokens) {
    egui::Frame::new()
        .fill(tokens.well)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                stat(
                    ui,
                    history.total_removals().to_string(),
                    "已记录的移除",
                    tokens,
                );
                ui.add_space(32.0);
                stat(
                    ui,
                    format_size(Some(history.total_reclaimed())),
                    "预计释放空间",
                    tokens,
                );
            });
        });
}

fn stat(ui: &mut egui::Ui, value: String, label: &str, tokens: &theme::Tokens) {
    ui.vertical(|ui| {
        ui.label(theme::semibold(value, 16.0).color(tokens.text));
        ui.label(RichText::new(label).size(11.0).color(tokens.text_faint));
    });
}

fn table(
    ui: &mut egui::Ui,
    history: &UninstallHistory,
    state: &mut HistoryUiState,
    tokens: &theme::Tokens,
) {
    let compact = ui.available_width() < 600.0;
    let (date, source, reclaimed, outcome, gap) = if compact {
        (92.0, 72.0, 76.0, 96.0, 6.0)
    } else {
        (
            DATE_WIDTH,
            SOURCE_WIDTH,
            RECLAIMED_WIDTH,
            OUTCOME_WIDTH,
            10.0,
        )
    };
    let view = &state.view;
    let mut clicked_row = None;
    egui::Frame::new()
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(gap, 0.0);
            ui.style_mut().interaction.selectable_labels = false;

            let card = ui.max_rect();
            let band = Rect::from_min_size(card.min, Vec2::new(card.width(), HEADER_HEIGHT));
            ui.painter().rect_filled(
                band,
                CornerRadius {
                    nw: 7,
                    ne: 7,
                    sw: 0,
                    se: 0,
                },
                tokens.surface_subtle,
            );

            TableBuilder::new(ui)
                .id_salt("uninstall-history-table")
                .striped(false)
                .resizable(false)
                .auto_shrink([false, true])
                .max_scroll_height(TABLE_HEIGHT)
                .sense(egui::Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(Column::exact(date))
                .column(Column::remainder().clip(true))
                .column(Column::exact(source))
                .column(Column::exact(reclaimed))
                .column(Column::exact(outcome))
                .header(HEADER_HEIGHT, |mut header| {
                    header.col(|ui| {
                        // Match the app table's leading inset so the first column
                        // never starts on the card stroke.
                        ui.add_space(CELL_INSET);
                        header_label(ui, "日期 (UTC)", tokens, false);
                    });
                    header.col(|ui| header_label(ui, "应用程序", tokens, false));
                    header.col(|ui| header_label(ui, "来源", tokens, false));
                    header.col(|ui| header_label(ui, "已回收", tokens, true));
                    header.col(|ui| header_label(ui, "结果", tokens, false));
                })
                .body(|body| {
                    body.rows(ROW_HEIGHT, view.indices().len(), |mut row| {
                        let index = view.indices()[row.index()];
                        // Only a row that carries a backup is a selection
                        // target: the strip below it would have nothing to act on.
                        row.set_selected(state.selected == Some(index));
                        let entry = &history.entries()[index];
                        row.col(|ui| {
                            row_divider(ui, card, tokens);
                            ui.add_space(CELL_INSET);
                            ui.label(
                                RichText::new(view.timestamp(index))
                                    .font(egui::FontId::monospace(11.5))
                                    .color(tokens.text_muted),
                            );
                        });
                        row.col(|ui| {
                            let details = details(entry);
                            let name = || {
                                egui::Label::new(
                                    RichText::new(&entry.display_name)
                                        .size(12.5)
                                        .color(tokens.text),
                                )
                                .truncate()
                            };
                            if state.has_backup(index) {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    badge(
                                        ui,
                                        "备份",
                                        Tone::Success,
                                        "此条目有可用的缓存注册表备份",
                                    );
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(name()).on_hover_text(details);
                                    });
                                });
                            } else {
                                ui.add(name()).on_hover_text(details);
                            }
                        });
                        row.col(|ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&entry.source)
                                        .size(11.5)
                                        .color(tokens.text_muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&entry.source);
                        });
                        row.col(|ui| {
                            // Right-aligned numeric cell painted exactly, with the
                            // same gutter as its header; an RTL label would overshoot
                            // the cell clip.
                            let text = format_size(Some(entry.reclaimed_bytes));
                            let galley = ui.painter().layout_no_wrap(
                                text,
                                egui::FontId::monospace(11.5),
                                tokens.text,
                            );
                            let (rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 16.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().galley(
                                egui::pos2(
                                    rect.right() - crate::ui::table::SIZE_GUTTER - galley.size().x,
                                    rect.center().y - galley.size().y / 2.0,
                                ),
                                galley,
                                tokens.text,
                            );
                        });
                        row.col(|ui| outcome_cell(ui, entry.outcome, tokens));

                        // A click selects the run; an entry whose folder no
                        // longer holds `.reg` files simply has no strip.
                        if row.response().clicked() {
                            clicked_row = Some(index);
                        }
                    });
                });
        });
    if let Some(index) = clicked_row {
        state.select(index);
    }
}

/// The selected run's registry backup, with the two actions that use it.
///
/// Shown only when the run actually wrote `.reg` files: an entry recorded
/// before RBU backed up registry keys, or whose folder was deleted afterwards,
/// has nothing to restore and gets no dead controls.
fn backup_strip(
    ui: &mut egui::Ui,
    state: &mut HistoryUiState,
    tokens: &theme::Tokens,
    commands: &Sender<GuiCommand>,
    restore_blocked: bool,
) {
    let Some((directory, files)) = state.selected_backup() else {
        return;
    };
    let directory = directory.to_path_buf();
    let path_text = directory.display().to_string();
    let count = files.len();

    egui::Frame::new()
        .fill(tokens.well)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let mut restore = false;
            ui.horizontal(|ui| {
                ui.label(theme::semibold("注册表备份", 12.0));
                ui.add(
                    egui::Label::new(
                        RichText::new(&path_text)
                            .font(egui::FontId::monospace(11.0))
                            .color(tokens.text_muted),
                    )
                    .truncate(),
                )
                .on_hover_text(&path_text);
                ui.label(
                    RichText::new(format!(
                        "{count} 个 .reg 文件{}",
                        if count == 1 { "" } else { "s" }
                    ))
                    .size(11.0)
                    .color(tokens.text_faint),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if state.restoring {
                        ui.spinner();
                        ui.label(
                            RichText::new("正在还原…")
                                .size(11.0)
                                .color(tokens.text_muted),
                        );
                    } else if state.restore_armed {
                        if restore_blocked {
                            ui.add_enabled_ui(false, |ui| danger_button(ui, "确认恢复"))
                                .inner
                                .on_hover_text("等待当前卸载运行完成");
                        } else if danger_button(ui, "确认恢复").clicked() {
                            restore = true;
                        }
                        if ghost_button(ui, "保留").clicked() {
                            state.restore_armed = false;
                        }
                    } else if restore_blocked {
                        // Reading history and opening the backup folder stay
                        // available mid-run; only the restore is gated, since
                        // the worker rejects it while a queue is active.
                        ui.add_enabled_ui(false, |ui| secondary_button(ui, "还原 .reg"))
                            .inner
                            .on_hover_text("等待当前卸载运行完成");
                        if secondary_button(ui, "打开备份")
                            .on_hover_text("在资源管理器中打开备份文件夹")
                            .clicked()
                        {
                            let _ = commands.send(GuiCommand::OpenFolder {
                                path: directory.clone(),
                            });
                        }
                    } else {
                        if secondary_button(ui, "还原 .reg")
                            .on_hover_text(
                                "使用 reg.exe 导入这些注册表备份；不会删除任何内容",
                            )
                            .clicked()
                        {
                            state.restore_armed = true;
                            state.notice = None;
                        }
                        if secondary_button(ui, "打开备份")
                            .on_hover_text("在资源管理器中打开备份文件夹")
                            .clicked()
                        {
                            let _ = commands.send(GuiCommand::OpenFolder {
                                path: directory.clone(),
                            });
                        }
                    }
                });
            });

            if restore && !restore_blocked {
                state.restoring = true;
                state.restore_armed = false;
                if commands
                    .send(GuiCommand::RestoreRegistryBackup {
                        directory: directory.clone(),
                    })
                    .is_err()
                {
                    state.restoring = false;
                    state.error = Some("引擎工作进程未运行".to_owned());
                }
            }
        });
}

/// Opaque per-row hairline, painted inside the first cell so it spans the card.
fn row_divider(ui: &egui::Ui, card: Rect, tokens: &theme::Tokens) {
    let rect = ui.max_rect();
    let clip = ui.clip_rect();
    let y = (rect.bottom() - 1.0).round();
    let line = Rect::from_min_max(
        egui::pos2(card.left(), y),
        egui::pos2(card.right(), y + 1.0),
    );
    let viewport = Rect::from_min_max(
        egui::pos2(card.left(), clip.top()),
        egui::pos2(card.right(), clip.bottom()),
    );
    if line.intersects(viewport) {
        ui.painter()
            .with_clip_rect(viewport)
            .rect_filled(line, 0.0, tokens.divider);
    }
}

fn header_label(ui: &mut egui::Ui, text: &str, tokens: &theme::Tokens, right: bool) {
    let font = egui::FontId::new(11.0, theme::semibold_family());
    if right {
        // Painted right-aligned: an RTL label inside a table cell overshoots
        // the cell clip.
        let galley = ui
            .painter()
            .layout_no_wrap(text.to_owned(), font, tokens.text_muted);
        let (rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), egui::Sense::hover());
        ui.painter().galley(
            egui::pos2(
                rect.right() - crate::ui::table::SIZE_GUTTER - galley.size().x,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            tokens.text_muted,
        );
    } else {
        ui.label(RichText::new(text).font(font).color(tokens.text_muted));
    }
}

fn outcome_cell(ui: &mut egui::Ui, outcome: RemovalOutcome, tokens: &theme::Tokens) {
    // Exception-only badges: a normal removal stays quiet text.
    match outcome {
        RemovalOutcome::Uninstalled => {
            ui.label(
                RichText::new(outcome.label())
                    .size(11.0)
                    .color(tokens.text_faint),
            );
        }
        RemovalOutcome::DeadEntryRemoved => {
            ui.label(
                RichText::new("失效条目")
                    .size(11.0)
                    .color(tokens.text_faint),
            )
            .on_hover_text("失效的卸载注册表键已删除；无可回收的应用空间");
        }
        RemovalOutcome::PartialCleanup => {
            badge(
                ui,
                outcome.label(),
                Tone::Warning,
                "应用已卸载，但至少一项残留无法删除",
            );
        }
        RemovalOutcome::RebootScheduled => {
            badge(
                ui,
                outcome.label(),
                Tone::Warning,
                "被锁定的残留已排队在下次重启时删除；其占用的空间尚未回收",
            );
        }
        RemovalOutcome::Failed => {
            badge(
                ui,
                outcome.label(),
                Tone::Danger,
                "卸载程序失败；未回收任何空间",
            );
        }
    }
}

fn details(entry: &UninstallHistoryEntry) -> String {
    let mut parts = vec![entry.display_name.clone()];
    if let Some(publisher) = &entry.publisher {
        parts.push(publisher.clone());
    }
    if let Some(version) = &entry.version {
        parts.push(format!("v{version}"));
    }
    parts.push(format!(
        "已释放 {}",
        format_size(Some(entry.reclaimed_bytes))
    ));
    parts.join(" · ")
}

fn empty_state(ui: &mut egui::Ui, state: &mut HistoryUiState, tokens: &theme::Tokens) {
    let filtered = !state.query.trim().is_empty();
    egui::Frame::new()
        .fill(tokens.well)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(16.0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(132.0);
            ui.vertical_centered(|ui| {
                ui.add_space(22.0);
                ui.label(theme::semibold(
                    if filtered {
                        "没有条目符合此筛选条件"
                    } else {
                        "尚无卸载历史记录"
                    },
                    14.0,
                ));
                ui.add_space(2.0);
                if filtered {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "试试其他应用、发布者、来源或结果。",
                            )
                            .size(12.0)
                            .color(tokens.text_muted),
                        )
                        .wrap(),
                    );
                } else {
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "已完成的卸载和失效注册表项删除记录会显示在这里。",
                            )
                            .size(12.0)
                            .color(tokens.text_muted),
                        )
                        .wrap(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new("存储在 gui-state.json 旁。")
                                .size(12.0)
                                .color(tokens.text_faint),
                        )
                        .wrap(),
                    );
                }
                if filtered {
                    ui.add_space(10.0);
                    if secondary_button(ui, "清除筛选").clicked() {
                        state.query.clear();
                    }
                }
            });
        });
}

fn footer(
    ui: &mut egui::Ui,
    state: &mut HistoryUiState,
    history: &mut UninstallHistory,
    tokens: &theme::Tokens,
    commands: &Sender<GuiCommand>,
) {
    ui.horizontal(|ui| {
        if state.clear_armed {
            if danger_button(ui, "确认清除").clicked() {
                match history.clear() {
                    Ok(()) => {
                        state.clear_armed = false;
                        state.error = None;
                        state.query.clear();
                        state.clear_backups();
                        let _ = commands.send(GuiCommand::LoadHistory);
                    }
                    Err(error) => {
                        state.clear_armed = false;
                        state.error = Some(format!("无法清除卸载历史记录：{error}"));
                    }
                }
            }
            if ghost_button(ui, "保留").clicked() {
                state.clear_armed = false;
            }
        } else if ui
            .add_enabled_ui(!history.entries().is_empty(), |ui| {
                danger_ghost_button(ui, "清除历史记录")
            })
            .inner
            .on_hover_text("删除所有已记录的移除记录；应用不受影响")
            .clicked()
        {
            state.clear_armed = true;
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if primary_button(ui, "关闭").clicked() {
                state.close();
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new("Esc")
                    .font(egui::FontId::monospace(10.5))
                    .color(tokens.text_faint),
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::settings::ThemeSetting;
    use crate::test_support::{
        clipped_text, hairline_rects, is_opaque, paint, rects_with_radius, text_color, texts,
        THEMES,
    };
    use std::path::Path;

    fn entry(
        name: &str,
        timestamp: u64,
        bytes: u64,
        outcome: RemovalOutcome,
    ) -> UninstallHistoryEntry {
        UninstallHistoryEntry {
            timestamp,
            display_name: name.to_owned(),
            publisher: Some("Example Publisher".to_owned()),
            version: Some("1.2.3".to_owned()),
            source: "Registry".to_owned(),
            reclaimed_bytes: bytes,
            outcome,
            backup_dir: None,
        }
    }

    fn populated(dir: &Path) -> UninstallHistory {
        let mut history = UninstallHistory::load(dir.join("uninstall-history.json"));
        history
            .record(vec![
                entry(
                    "Ghost App",
                    1_700_000_000,
                    3_072,
                    RemovalOutcome::Uninstalled,
                ),
                entry("Broken Tool", 1_700_050_000, 0, RemovalOutcome::Failed),
                entry(
                    "Dead Key",
                    1_700_100_000,
                    0,
                    RemovalOutcome::DeadEntryRemoved,
                ),
            ])
            .unwrap();
        history
    }

    fn empty(dir: &Path) -> UninstallHistory {
        UninstallHistory::load(dir.join("uninstall-history.json"))
    }

    fn paint_modal(
        theme: ThemeSetting,
        history: &mut UninstallHistory,
        state: &mut HistoryUiState,
    ) -> Vec<egui::epaint::ClippedShape> {
        let (commands, _commands_rx) = std::sync::mpsc::channel();
        paint(900.0, 760.0, theme, |ui| {
            super::show(ui.ctx(), state, history, &commands, false);
        })
    }

    /// A history whose newest run wrote two `.reg` backups.
    fn with_backup(dir: &Path) -> (UninstallHistory, std::path::PathBuf) {
        let backup = dir.join("backups").join("gui-uninstall-1700000000");
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::write(backup.join("key-1.reg"), b"Windows Registry Editor").unwrap();
        std::fs::write(backup.join("key-2.reg"), b"Windows Registry Editor").unwrap();
        let mut history = UninstallHistory::load(dir.join("uninstall-history.json"));
        // `record` reverses the batch, so the last entry becomes row 0.
        history
            .record(vec![
                entry(
                    "Dead Key",
                    1_700_100_000,
                    0,
                    RemovalOutcome::DeadEntryRemoved,
                ),
                UninstallHistoryEntry {
                    backup_dir: Some(backup.clone()),
                    ..entry(
                        "Ghost App",
                        1_700_000_000,
                        3_072,
                        RemovalOutcome::Uninstalled,
                    )
                },
            ])
            .unwrap();
        (history, backup)
    }

    /// Simulates the worker snapshot: enumerates folders here (test-only) and
    /// hands the result to the modal exactly as `HistoryLoaded` would.
    fn install_cache(state: &mut HistoryUiState, history: &UninstallHistory) {
        let backups = history
            .entries()
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let directory = entry.backup_dir.as_deref()?;
                let files = crate::state::history::backup_reg_files(directory);
                (!files.is_empty()).then(|| (index, (directory.to_path_buf(), files)))
            })
            .collect();
        state.install_backups(backups);
    }

    /// Painted audit of the populated modal in both themes: 680px radius-10 card,
    /// opaque hairlines, summary totals, tabular reclaimed column, and only the
    /// failing row carrying a toned outcome badge.
    #[test]
    fn populated_modal_matches_the_history_spec_in_both_themes() {
        for theme_setting in THEMES {
            let dir = tempfile::tempdir().unwrap();
            let mut history = populated(dir.path());
            let mut state = HistoryUiState {
                open: true,
                ..HistoryUiState::default()
            };
            let shapes = paint_modal(theme_setting, &mut history, &mut state);
            let tokens = theme::tokens_for(theme_setting == ThemeSetting::Dark);
            let painted = texts(&shapes);
            let has = |label: &str| painted.iter().any(|(text, _)| text == label);

            let cards = rects_with_radius(&shapes, 10);
            assert!(
                cards
                    .iter()
                    .any(|rect| (rect.width() - (MODAL_MAX_WIDTH + 32.0)).abs() <= 2.0),
                "{theme_setting:?}: no 680px radius-10 modal card, got {cards:?}"
            );

            for label in [
                "Uninstall history",
                "recorded removals",
                "estimated space reclaimed",
                "3.0 KB",
                "Date (UTC)",
                "Application",
                "Source",
                "Reclaimed",
                "Outcome",
                "Ghost App",
                "Broken Tool",
                "Dead Key",
                "2023-11-14 22:13",
                "Clear history",
                "Close",
            ] {
                assert!(has(label), "{theme_setting:?}: {label:?} is not painted");
            }

            // Exception-only outcome colours: only Failed is a danger badge.
            assert_eq!(
                text_color(&shapes, "Failed"),
                Some(tokens.badge_invalid_fg),
                "{theme_setting:?}: Failed is not a danger badge"
            );
            let quiet = text_color(&shapes, "Uninstalled")
                .unwrap_or_else(|| panic!("{theme_setting:?}: the normal outcome is missing"));
            assert_ne!(
                quiet, tokens.badge_invalid_fg,
                "{theme_setting:?}: a normal removal must not be a danger badge"
            );
            assert_ne!(
                quiet, tokens.badge_unsigned_fg,
                "{theme_setting:?}: a normal removal must not be a warning badge"
            );

            let hairlines = hairline_rects(&shapes);
            assert!(
                !hairlines.is_empty(),
                "{theme_setting:?}: no row or footer hairlines"
            );
            for (rect, color) in hairlines {
                assert!(
                    is_opaque(color),
                    "{theme_setting:?}: translucent hairline {color:?} at {rect:?}"
                );
            }

            let clipped = clipped_text(&shapes);
            assert!(
                clipped.is_empty(),
                "{theme_setting:?}: modal text is clipped: {clipped:?}"
            );
        }
    }

    #[test]
    fn empty_modal_shows_the_empty_state_in_both_themes() {
        for theme_setting in THEMES {
            let dir = tempfile::tempdir().unwrap();
            let mut history = empty(dir.path());
            let mut state = HistoryUiState {
                open: true,
                ..HistoryUiState::default()
            };
            let shapes = paint_modal(theme_setting, &mut history, &mut state);
            let tokens = theme::tokens_for(theme_setting == ThemeSetting::Dark);
            let painted = texts(&shapes);
            let has = |label: &str| painted.iter().any(|(text, _)| text == label);

            assert!(
                has("No uninstall history yet"),
                "{theme_setting:?}: empty state is missing"
            );
            assert!(has("Close"));
            assert!(
                !has("Reclaimed"),
                "{theme_setting:?}: no table header without rows"
            );
            let clear = text_color(&shapes, "Clear history")
                .unwrap_or_else(|| panic!("{theme_setting:?}: Clear history is missing"));
            assert!(
                clear.a() < 255 || clear == tokens.text_faint,
                "{theme_setting:?}: Clear history must be disabled on an empty log, got {clear:?}"
            );
            assert!(
                clipped_text(&shapes).is_empty(),
                "{theme_setting:?}: empty state text is clipped: {:?}",
                clipped_text(&shapes)
            );
        }
    }

    #[test]
    fn the_filter_narrows_the_table() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = populated(dir.path());
        let mut state = HistoryUiState {
            open: true,
            query: "broken".to_owned(),
            ..HistoryUiState::default()
        };
        let shapes = paint_modal(ThemeSetting::Dark, &mut history, &mut state);
        let painted = texts(&shapes);
        assert!(painted.iter().any(|(text, _)| text == "Broken Tool"));
        assert!(!painted.iter().any(|(text, _)| text == "Ghost App"));
    }

    #[test]
    fn clear_history_needs_a_second_click() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = populated(dir.path());
        let mut state = HistoryUiState {
            open: true,
            ..HistoryUiState::default()
        };
        // The first activation only arms the confirmation.
        state.clear_armed = true;
        assert_eq!(history.total_removals(), 3);
        let (commands, _commands_rx) = std::sync::mpsc::channel();
        let shapes = paint(900.0, 760.0, ThemeSetting::Light, |ui| {
            super::show(ui.ctx(), &mut state, &mut history, &commands, false);
        });
        let painted = texts(&shapes);
        assert!(painted.iter().any(|(text, _)| text == "Confirm clear"));
        assert!(painted.iter().any(|(text, _)| text == "Keep"));
        assert_eq!(history.total_removals(), 3, "painting never clears the log");
    }

    #[test]
    fn modal_width_caps_to_the_viewport() {
        let dir = tempfile::tempdir().unwrap();
        let mut history = populated(dir.path());
        let mut state = HistoryUiState {
            open: true,
            ..HistoryUiState::default()
        };
        let (commands, _commands_rx) = std::sync::mpsc::channel();
        let shapes = paint(560.0, 700.0, ThemeSetting::Light, |ui| {
            super::show(ui.ctx(), &mut state, &mut history, &commands, false);
        });
        let cards = rects_with_radius(&shapes, 10);
        assert!(
            cards
                .iter()
                .any(|rect| rect.width() < 520.0 && rect.width() > 400.0),
            "the modal must shrink with the viewport, got {cards:?}"
        );
    }

    /// The backup strip in both themes: the two actions, the `.reg` count, an
    /// opaque panel hairline, and no text cut by a clip box.
    #[test]
    fn backup_strip_paints_both_actions_in_both_themes() {
        for theme_setting in THEMES {
            let dir = tempfile::tempdir().unwrap();
            let (mut history, backup) = with_backup(dir.path());
            let mut state = HistoryUiState {
                open: true,
                ..HistoryUiState::default()
            };
            install_cache(&mut state, &history);
            let shapes = paint_modal(theme_setting, &mut history, &mut state);
            let painted = texts(&shapes);
            let has = |label: &str| painted.iter().any(|(text, _)| text == label);

            // Opening the modal lands on the newest run that has a backup.
            assert_eq!(
                state
                    .selected
                    .and_then(|index| history.entries().get(index))
                    .map(|entry| entry.display_name.as_str()),
                Some("Ghost App"),
                "the strip opens on the run whose backups still exist"
            );
            for label in [
                "Registry backup",
                "Open backup",
                "Restore .reg",
                "2 .reg files",
                "Ghost App",
            ] {
                assert!(has(label), "{theme_setting:?}: {label:?} is not painted");
            }
            // The full path is in the tooltip, not squeezed into the strip.
            assert!(
                painted
                    .iter()
                    .any(|(text, _)| text.contains("gui-uninstall-1700000000")),
                "{theme_setting:?}: the backup folder is not named"
            );
            assert!(
                clipped_text(&shapes).is_empty(),
                "{theme_setting:?}: backup strip text is clipped: {:?}",
                clipped_text(&shapes)
            );
            // Secondary buttons carry the 3:1 control outline in both themes.
            let tokens = theme::tokens_for(theme_setting == ThemeSetting::Dark);
            assert!(
                shapes.iter().any(|clipped| matches!(
                    &clipped.shape,
                    egui::Shape::Rect(rect)
                        if rect.stroke.color == tokens.control_border
                            && (rect.stroke.width - 1.0).abs() < f32::EPSILON
                )),
                "{theme_setting:?}: the strip buttons have no control outline"
            );
            // The restored path is the folder the run recorded.
            assert_eq!(
                state
                    .selected_backup()
                    .map(|(dir, files)| (dir, files.len())),
                Some((backup.as_path(), 2))
            );
        }
    }

    /// While an uninstall run is active the restore controls stay visible
    /// (disabled) and Open backup keeps working; nothing arms or dispatches.
    #[test]
    fn backup_strip_stays_visible_but_blocked_during_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let (mut history, _backup) = with_backup(dir.path());
        let mut state = HistoryUiState {
            open: true,
            ..HistoryUiState::default()
        };
        install_cache(&mut state, &history);
        let (commands, _commands_rx) = std::sync::mpsc::channel();
        let shapes = paint(900.0, 760.0, ThemeSetting::Light, |ui| {
            super::show(ui.ctx(), &mut state, &mut history, &commands, true);
        });
        let painted = texts(&shapes);
        for label in ["Registry backup", "Restore .reg", "Open backup"] {
            assert!(
                painted.iter().any(|(text, _)| text == label),
                "{label:?} is not painted"
            );
        }
        assert!(!state.restore_armed, "a blocked restore must not arm");
        assert!(!state.restoring, "a blocked restore must not start");
    }

    /// A stale folder leaves no action on screen; a fresh result turns into a
    /// success notice, and the confirm step never fires twice.
    #[test]
    fn backup_actions_track_the_folder_and_the_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let (mut history, backup) = with_backup(dir.path());
        std::fs::remove_dir_all(&backup).unwrap();

        let mut state = HistoryUiState {
            open: true,
            ..HistoryUiState::default()
        };
        // The worker snapshot after the deletion carries no cache entry.
        install_cache(&mut state, &history);
        let shapes = paint_modal(ThemeSetting::Light, &mut history, &mut state);
        let painted = texts(&shapes);
        assert!(!painted.iter().any(|(text, _)| text == "Restore .reg"));
        assert_eq!(state.selected, None, "a deleted folder is not selectable");

        // With the folder back, arming swaps the pair for a confirmation.
        std::fs::create_dir_all(&backup).unwrap();
        std::fs::write(backup.join("key-1.reg"), b"x").unwrap();
        let mut state = HistoryUiState {
            open: true,
            selected: Some(0),
            restore_armed: true,
            ..HistoryUiState::default()
        };
        install_cache(&mut state, &history);
        let shapes = paint_modal(ThemeSetting::Dark, &mut history, &mut state);
        let painted = texts(&shapes);
        assert!(painted.iter().any(|(text, _)| text == "Confirm restore"));
        assert!(painted.iter().any(|(text, _)| text == "Keep"));
        assert!(!painted.iter().any(|(text, _)| text == "Restore .reg"));

        state.on_restored(Ok("Restored 1 registry backup(s)".into()));
        assert!(!state.restoring);
        assert!(!state.restore_armed);
        let shapes = paint_modal(ThemeSetting::Dark, &mut history, &mut state);
        let painted = texts(&shapes);
        assert!(
            painted
                .iter()
                .any(|(text, _)| text.starts_with("Restored 1 registry backup")),
            "the success notice is painted"
        );
        assert!(
            !painted.iter().any(|(text, _)| text == "Confirm restore"),
            "a finished restore disarms the confirmation"
        );

        // Selecting a run with no backups drops the strip instead of acting on
        // the previous run's folder.
        state.select(1);
        assert_eq!(state.selected, None);
        assert!(state.selected_backup().is_none());
        let shapes = paint_modal(ThemeSetting::Dark, &mut history, &mut state);
        let painted = texts(&shapes);
        assert!(!painted.iter().any(|(text, _)| text == "Restore .reg"));
        assert!(!painted.iter().any(|(text, _)| text == "Registry backup"));
    }

    /// Painting renders only from the installed cache: deleting the folder
    /// underneath changes nothing until the worker installs a fresh snapshot,
    /// and a fresh empty snapshot prunes the vanished selection.
    #[test]
    fn cached_backups_render_without_probing_and_fresh_cache_prunes() {
        let dir = tempfile::tempdir().unwrap();
        let (mut history, backup) = with_backup(dir.path());
        let mut state = HistoryUiState {
            open: true,
            ..HistoryUiState::default()
        };
        install_cache(&mut state, &history);
        std::fs::remove_dir_all(&backup).unwrap();

        let shapes = paint_modal(ThemeSetting::Light, &mut history, &mut state);
        let painted = texts(&shapes);
        assert!(painted.iter().any(|(text, _)| text == "2 .reg files"));
        assert_eq!(
            painted.iter().filter(|(text, _)| text == "Backup").count(),
            1,
            "only the cached row carries the backup badge"
        );
        assert!(state.has_backup(0));
        assert!(!state.has_backup(1));
        assert_eq!(
            state.selected_backup().map(|(_, files)| files.len()),
            Some(2)
        );

        // The worker's fresh snapshot (folder gone) prunes the selection.
        state.restore_armed = true;
        state.install_backups(BTreeMap::new());
        assert_eq!(state.selected, None);
        assert!(!state.restore_armed);
        assert!(state.selected_backup().is_none());
        assert!(!state.has_backup(0));
    }

    #[test]
    fn backup_badge_stays_inside_the_narrow_modal() {
        let dir = tempfile::tempdir().unwrap();
        let (mut history, _backup) = with_backup(dir.path());
        let mut state = HistoryUiState {
            open: true,
            ..HistoryUiState::default()
        };
        install_cache(&mut state, &history);
        let (commands, _commands_rx) = std::sync::mpsc::channel();
        let shapes = paint(560.0, 700.0, ThemeSetting::Light, |ui| {
            super::show(ui.ctx(), &mut state, &mut history, &commands, false);
        });
        let painted = texts(&shapes);
        assert!(painted.iter().any(|(text, _)| text == "Backup"));
        assert!(
            clipped_text(&shapes).is_empty(),
            "the backup badge clips in a narrow modal: {:?}",
            clipped_text(&shapes)
        );
    }

    #[test]
    fn esc_dismissal_waits_for_an_in_flight_restore() {
        let mut state = HistoryUiState::default();
        assert!(state.can_dismiss());
        state.restoring = true;
        assert!(!state.can_dismiss());
        state.restoring = false;
        assert!(state.can_dismiss());
    }

    /// Before any worker snapshot lands, painting selects nothing rather than
    /// locking in an empty preselection.
    #[test]
    fn preselection_waits_for_the_worker_cache() {
        let dir = tempfile::tempdir().unwrap();
        let (mut history, _backup) = with_backup(dir.path());
        let mut state = HistoryUiState {
            open: true,
            ..HistoryUiState::default()
        };
        let _ = paint_modal(ThemeSetting::Light, &mut history, &mut state);
        assert_eq!(state.selected, None);
        assert!(!state.preselected);
    }
}
