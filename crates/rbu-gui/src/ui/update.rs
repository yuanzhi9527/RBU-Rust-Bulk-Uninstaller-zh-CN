//! The in-app update modal: download, verify, then hand off.

use std::sync::mpsc::Sender;

use egui::{Align, Id, Layout, RichText, Stroke};

use crate::theme;
use crate::ui::{badge, ghost_button, hairline, notice, primary_button, secondary_button, Tone};
use crate::update::{self, UpdateInfo, UpdateTarget};
use crate::worker::GuiCommand;

const MODAL_WIDTH: f32 = 500.0;
const NOTES_HEIGHT: f32 = 176.0;
const NOTES_LIMIT: usize = 4000;

/// What the modal is doing right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdatePhase {
    #[default]
    Idle,
    Downloading {
        downloaded: u64,
        total: u64,
    },
    Verifying,
    Applying,
    Failed(String),
    Cancelled,
}

impl UpdatePhase {
    fn busy(&self) -> bool {
        matches!(self, Self::Downloading { .. } | Self::Verifying)
    }
}

#[derive(Default)]
pub struct UpdateUiState {
    pub open: bool,
    pub info: Option<UpdateInfo>,
    pub target: Option<UpdateTarget>,
    pub phase: UpdatePhase,
}

impl UpdateUiState {
    /// Open the modal for a newer release and forget the previous attempt.
    pub fn begin(&mut self, info: UpdateInfo) {
        if self.open && self.phase.busy() {
            return;
        }
        self.target = update::detect_target().ok();
        self.info = Some(info);
        self.phase = UpdatePhase::Idle;
        self.open = true;
    }

    pub fn start_download(&mut self, commands: &Sender<GuiCommand>) {
        let Some(info) = self.info.clone() else {
            return;
        };
        self.phase = UpdatePhase::Downloading {
            downloaded: 0,
            total: 0,
        };
        let _ = commands.send(GuiCommand::DownloadAndPrepareUpdate(Box::new(info)));
    }

    pub fn on_progress(&mut self, downloaded: u64, total: u64) {
        if !self.phase.busy() {
            return;
        }
        // The last tick of the byte stream is also the end of the download.
        self.phase = if total > 0 && downloaded >= total {
            UpdatePhase::Verifying
        } else {
            UpdatePhase::Downloading { downloaded, total }
        };
    }

    /// The bytes are verified; the worker is now replacing the copy.
    ///
    /// Returns `false` when a cancelled download raced this event, so the caller
    /// must not apply a result the user gave up on.
    pub fn on_ready(&mut self) -> bool {
        if !self.phase.busy() {
            return false;
        }
        self.phase = UpdatePhase::Applying;
        true
    }

    pub fn on_failed(&mut self, message: String) {
        if !matches!(self.phase, UpdatePhase::Cancelled) {
            self.phase = UpdatePhase::Failed(message);
        }
    }

    pub fn cancel(&mut self, commands: &Sender<GuiCommand>) {
        if self.phase.busy() {
            self.phase = UpdatePhase::Cancelled;
            let _ = commands.send(GuiCommand::CancelUpdateDownload);
        }
    }

    /// Esc and the backdrop must not dismiss a half-applied update.
    pub fn can_dismiss(&self) -> bool {
        !matches!(self.phase, UpdatePhase::Applying)
    }
}

pub fn show(ctx: &egui::Context, state: &mut UpdateUiState, commands: &Sender<GuiCommand>) {
    if !state.open {
        return;
    }
    let Some(info) = state.info.clone() else {
        state.open = false;
        return;
    };
    let tokens = theme::tokens_for(ctx.style_of(ctx.theme()).visuals.dark_mode);
    let frame = egui::Frame::new()
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(8)
        .inner_margin(16.0);

    let modal = egui::Modal::new(Id::new("rbu-update-modal"))
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(128))
        .show(ctx, |ui| {
            ui.set_width(MODAL_WIDTH);
            ui.vertical(|ui| {
                header(ui, &info, state);
                ui.add_space(10.0);
                notes(ui, &info, tokens);
                ui.add_space(10.0);
                status(ui, state, tokens);
                ui.add_space(8.0);
                hairline(ui, tokens.divider);
                ui.add_space(8.0);
                footer(ui, state, &info, commands);
            });
        });

    if modal.should_close() && state.can_dismiss() {
        if state.phase.busy() {
            state.cancel(commands);
        }
        state.open = false;
    }
}

fn header(ui: &mut egui::Ui, info: &UpdateInfo, state: &UpdateUiState) {
    ui.horizontal(|ui| {
        ui.label(theme::semibold("有可用更新", 16.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(target) = &state.target {
                badge(ui, &target.label(), Tone::Accent, "检测到的安装类型");
            }
        });
    });
    ui.add_space(2.0);
    ui.label(
        RichText::new(format!("v{} → v{}", update::current_version(), info.latest))
            .font(egui::FontId::monospace(12.5))
            .color(theme::tokens(ui).text_muted),
    );
}

fn notes(ui: &mut egui::Ui, info: &UpdateInfo, tokens: &theme::Tokens) {
    let summary = info.summary(NOTES_LIMIT);
    ui.label(
        RichText::new("发行说明")
            .size(11.5)
            .color(tokens.text_faint),
    );
    ui.add_space(3.0);
    if summary.is_empty() {
        // A missing section reads as a rendering bug; say there is nothing.
        ui.label(
            RichText::new("此版本未提供发行说明。")
                .size(12.0)
                .color(tokens.text_muted),
        );
        return;
    }
    egui::Frame::new()
        .fill(tokens.sunken)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(NOTES_HEIGHT)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.label(RichText::new(summary).size(12.0).color(tokens.text_muted));
                });
        });
}

fn status(ui: &mut egui::Ui, state: &UpdateUiState, tokens: &theme::Tokens) {
    match &state.phase {
        UpdatePhase::Idle | UpdatePhase::Cancelled => {}
        UpdatePhase::Downloading { downloaded, total } => {
            stage(ui, "正在下载…", tokens);
            progress(ui, *downloaded, *total, tokens);
        }
        UpdatePhase::Verifying => stage(ui, "正在验证 SHA-256…", tokens),
        UpdatePhase::Applying => stage(ui, "正在启动更新程序…", tokens),
        UpdatePhase::Failed(message) => {
            notice(ui, Tone::Danger, message);
        }
    }
}

fn stage(ui: &mut egui::Ui, label: &str, tokens: &theme::Tokens) {
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(RichText::new(label).size(12.0).color(tokens.text_muted));
    });
    ui.add_space(4.0);
}

fn progress(ui: &mut egui::Ui, downloaded: u64, total: u64, tokens: &theme::Tokens) {
    let fraction = if total > 0 {
        (downloaded as f32 / total as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ui.add(egui::ProgressBar::new(fraction).desired_width(ui.available_width()));
    let label = if total > 0 {
        format!(
            "{} / {} ({}%)",
            megabytes(downloaded),
            megabytes(total),
            (fraction * 100.0).round() as u32
        )
    } else {
        megabytes(downloaded)
    };
    ui.label(RichText::new(label).size(11.5).color(tokens.text_faint));
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn footer(
    ui: &mut egui::Ui,
    state: &mut UpdateUiState,
    info: &UpdateInfo,
    commands: &Sender<GuiCommand>,
) {
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            match state.phase.clone() {
                UpdatePhase::Idle | UpdatePhase::Cancelled => {
                    let label = match state.target.as_ref().map(|target| target.mode) {
                        Some(rbu_core::update::InstallMode::Portable) => "下载并重启",
                        _ => "下载并安装",
                    };
                    if primary_button(ui, label).clicked() {
                        state.start_download(commands);
                    }
                    if secondary_button(ui, "在 GitHub 上打开").clicked() {
                        update::open_release(ui.ctx(), &info.html_url);
                    }
                    if ghost_button(ui, "稍后").clicked() {
                        state.open = false;
                    }
                }
                UpdatePhase::Downloading { .. } | UpdatePhase::Verifying => {
                    if ghost_button(ui, "取消").clicked() {
                        state.cancel(commands);
                    }
                    if secondary_button(ui, "在 GitHub 上打开").clicked() {
                        update::open_release(ui.ctx(), &info.html_url);
                    }
                }
                UpdatePhase::Applying => {
                    ui.add_enabled_ui(false, |ui| {
                        let _ = primary_button(ui, "正在启动更新程序…");
                    });
                }
                UpdatePhase::Failed(_) => {
                    if primary_button(ui, "重试").clicked() {
                        state.start_download(commands);
                    }
                    if secondary_button(ui, "在 GitHub 上打开").clicked() {
                        update::open_release(ui.ctx(), &info.html_url);
                    }
                    if ghost_button(ui, "关闭").clicked() {
                        state.open = false;
                    }
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::Version;
    use std::sync::mpsc::channel;

    fn info() -> UpdateInfo {
        UpdateInfo {
            latest: Version::parse("0.4.0").expect("version"),
            html_url: "https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller/releases/tag/v0.4.0"
                .to_owned(),
            notes: "Notes".to_owned(),
            assets: Vec::new(),
        }
    }

    fn state() -> UpdateUiState {
        let mut state = UpdateUiState::default();
        state.begin(info());
        state
    }

    #[test]
    fn begins_idle_and_open() {
        let state = state();
        assert!(state.open);
        assert_eq!(state.phase, UpdatePhase::Idle);
        assert!(state.can_dismiss());
    }

    #[test]
    fn download_moves_idle_to_downloading_to_verifying() {
        let (commands, _rx) = channel();
        let mut state = state();
        state.start_download(&commands);
        assert!(matches!(
            state.phase,
            UpdatePhase::Downloading {
                downloaded: 0,
                total: 0
            }
        ));

        state.on_progress(512, 4096);
        assert_eq!(
            state.phase,
            UpdatePhase::Downloading {
                downloaded: 512,
                total: 4096
            }
        );

        state.on_progress(4096, 4096);
        assert_eq!(state.phase, UpdatePhase::Verifying);
    }

    #[test]
    fn verified_download_moves_to_applying_and_blocks_dismissal() {
        let (commands, _rx) = channel();
        let mut state = state();
        state.start_download(&commands);
        state.on_progress(10, 10);
        state.on_ready();
        assert_eq!(state.phase, UpdatePhase::Applying);
        assert!(!state.can_dismiss());
    }

    #[test]
    fn progress_before_a_download_is_ignored() {
        let mut state = state();
        state.on_progress(1, 2);
        assert_eq!(state.phase, UpdatePhase::Idle);
    }

    #[test]
    fn failure_after_verification_reports_the_reason() {
        let (commands, _rx) = channel();
        let mut state = state();
        state.start_download(&commands);
        state.on_progress(10, 10);
        state.on_ready();
        state.on_failed("SHA-256 mismatch".to_owned());
        assert_eq!(
            state.phase,
            UpdatePhase::Failed("SHA-256 mismatch".to_owned())
        );
        assert!(state.can_dismiss());
    }

    #[test]
    fn cancel_stops_a_download_and_ignores_late_events() {
        let (commands, rx) = channel();
        let mut state = state();
        state.start_download(&commands);
        let _ = rx.try_recv().expect("download command was sent");
        state.cancel(&commands);
        assert_eq!(state.phase, UpdatePhase::Cancelled);
        assert!(matches!(
            rx.try_recv(),
            Ok(GuiCommand::CancelUpdateDownload)
        ));

        state.on_progress(10, 10);
        assert!(!state.on_ready(), "cancelled update must not apply");
        state.on_failed("late failure".to_owned());
        assert_eq!(state.phase, UpdatePhase::Cancelled);
    }

    #[test]
    fn applying_cannot_be_cancelled() {
        let (commands, _rx) = channel();
        let mut state = state();
        state.start_download(&commands);
        state.on_ready();
        state.cancel(&commands);
        assert_eq!(state.phase, UpdatePhase::Applying);
    }

    /// Painted audit against DESIGN.md § Modals: 500px surface card, radius 8,
    /// 16px padding, a sunken well for the notes, an opaque footer hairline, and
    /// the three footer actions at 28px.
    #[test]
    fn update_modal_matches_the_modal_spec_in_both_themes() {
        use crate::test_support::{
            hairline_rects, is_opaque, paint, rects_with_radius, text_color, texts, THEMES,
        };

        for theme_setting in THEMES {
            let mut state = state();
            let (commands, _rx) = channel();
            let shapes = paint(900.0, 700.0, theme_setting, |ui| {
                super::show(ui.ctx(), &mut state, &commands);
            });

            // The 500px modal plus 16px padding on both sides.
            let cards = rects_with_radius(&shapes, 8);
            assert!(
                cards.iter().any(|rect| (rect.width() - 532.0).abs() <= 2.0),
                "{theme_setting:?}: no 500px radius-8 modal card, got {cards:?}"
            );
            // The notes block is a radius-6 well.
            assert!(
                !rects_with_radius(&shapes, 6).is_empty(),
                "{theme_setting:?}: the notes well is missing"
            );

            // Structural lines are opaque tokens.
            let hairlines = hairline_rects(&shapes);
            assert!(
                !hairlines.is_empty(),
                "{theme_setting:?}: the footer hairline is missing"
            );
            for (rect, color) in hairlines {
                assert!(
                    is_opaque(color),
                    "{theme_setting:?}: translucent hairline {color:?} at {rect:?}"
                );
            }

            // Title is 16 semibold: taller than the 12px body text.
            let title = texts(&shapes)
                .into_iter()
                .find(|(text, _)| text == "Update available")
                .expect("modal title painted");
            assert!(
                title.1.height() > 16.0,
                "{theme_setting:?}: title is only {:.1}px tall",
                title.1.height()
            );

            // Footer actions. The primary label follows the detected install mode,
            // which is "Portable" when the tests run straight out of target/.
            let primary = match state.target.as_ref().map(|target| target.mode) {
                Some(rbu_core::update::InstallMode::Portable) => "Download & Restart",
                _ => "Download & Install",
            };
            for label in [primary, "Open on GitHub", "Later"] {
                assert!(
                    text_color(&shapes, label).is_some(),
                    "{theme_setting:?}: {label} is missing from the footer"
                );
            }
        }
    }
}
