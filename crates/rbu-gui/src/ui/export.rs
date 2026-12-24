//! "导出所选应用" modal: the format toggle, the target path, and the
//! result notice.
//!
//! Both slow operations run off the UI thread and are polled once per frame
//! in [`show`]: the OneDrive-aware Desktop lookup that seeds the default
//! path, and the native Browse… save dialog. Each background thread clones
//! the `egui::Context` and requests a repaint when it finishes, so the poll
//! lands on the very next frame without a busy loop.

use std::sync::mpsc::Sender;

use egui::{Align, CornerRadius, Id, Layout, RichText, Stroke};

use crate::state::export::{ExportFormat, ExportState};
use crate::theme;
use crate::ui::toolbar::path_field;
use crate::ui::{modal, notice, primary_button, secondary_button, segmented_toggle, Tone};
use crate::worker::GuiCommand;

const MODAL_WIDTH: f32 = 520.0;

/// Width reserved for the Browse… button so the path field cannot take the
/// whole row and push the button out of the modal.
const BROWSE_RESERVE: f32 = 96.0;

/// Paints the modal when `state.open`. Returns nothing: the result arrives as a
/// worker event, because writing the file must not block the frame.
pub fn show(ctx: &egui::Context, state: &mut ExportState, commands: &Sender<GuiCommand>) {
    if !state.open {
        return;
    }
    // Land any background result first, then (lazily, on first open) start
    // the Desktop lookup exactly once.
    state.poll_default_dir();
    state.poll_browse_result();
    ensure_default_dir_resolution(ctx, state);

    let tokens = theme::tokens_for(ctx.style_of(ctx.theme()).visuals.dark_mode);
    let frame = egui::Frame::new()
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(16.0);

    let finished = state.done.is_some();
    let modal_id = Id::new("rbu-export-modal");
    let enter = modal::primary_enter(ctx, modal_id, !state.pending, false);
    let dialog = egui::Modal::new(modal_id)
        .frame(frame)
        .backdrop_color(egui::Color32::from_black_alpha(128))
        .show(ctx, |ui| {
            ui.set_width(MODAL_WIDTH);
            ui.label(theme::semibold("导出所选应用", 16.0));
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!(
                    "已选择 {} 个应用{}",
                    state.count(),
                    if state.count() == 1 { "" } else { "s" }
                ))
                .size(12.0)
                .color(tokens.text_muted),
            );

            ui.add_space(12.0);
            let mut picked = None;
            if let Some(format) = segmented_toggle(ui, state.format, &ExportFormat::all()) {
                picked = Some(format);
            }
            if let Some(format) = picked {
                state.set_format(format);
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(state.format.tooltip())
                    .size(12.0)
                    .color(tokens.text_faint),
            );

            ui.add_space(12.0);
            ui.label(theme::semibold("保存到", 13.0));
            ui.add_space(4.0);
            let mut browse_clicked = false;
            ui.horizontal(|ui| {
                let mut field_changed = false;
                ui.scope(|ui| {
                    ui.set_max_width((ui.available_width() - BROWSE_RESERVE).max(160.0));
                    let response = path_field(
                        ui,
                        Id::new("rbu-export-path"),
                        &mut state.path,
                        r"%USERPROFILE%\Desktop\rbu-selected.txt",
                    );
                    field_changed = response.changed();
                });
                if field_changed {
                    state.user_chosen = true;
                }
                let browse = ui
                    .add_enabled_ui(!state.browse_pending(), |ui| {
                        secondary_button(ui, "浏览…")
                    })
                    .inner;
                browse_clicked = browse.clicked();
            });
            if browse_clicked {
                start_browse(ui.ctx(), state);
            }

            if let Some(error) = &state.error {
                ui.add_space(8.0);
                notice(ui, Tone::Danger, error);
            } else if let Some(done) = &state.done {
                ui.add_space(8.0);
                notice(ui, Tone::Success, done);
            }

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if finished {
                        if primary_button(ui, "关闭").clicked() {
                            state.close();
                        }
                    } else {
                        let export_button = ui
                            .add_enabled_ui(!state.pending, |ui| {
                                primary_button(ui, "导出")
                                    .on_hover_text("将选择写入此文件")
                            })
                            .inner;
                        if export_button.clicked() {
                            export(ui.ctx(), state, commands);
                        }
                    }
                    if !finished {
                        let cancel = ui
                            .add_enabled_ui(!state.pending, |ui| secondary_button(ui, "取消"))
                            .inner;
                        if cancel.clicked() {
                            state.close();
                        }
                    }
                });
            });
        });

    let enter = enter && dialog.is_top_modal;
    if finished {
        if enter {
            state.close();
        }
    } else if enter && !state.pending {
        export(ctx, state, commands);
    }
    if dialog.should_close() && !state.pending {
        state.close();
    }
}

/// Starts the OneDrive-aware Desktop lookup on a detached thread, once.
///
/// Skipped when a directory is already cached, a lookup is in flight, or a
/// previous lookup already finished (successfully or by falling back), so a
/// resolution failure cannot respawn a thread every frame.
fn ensure_default_dir_resolution(ctx: &egui::Context, state: &mut ExportState) {
    if state.default_dir.is_some() || state.default_dir_resolved || state.default_dir_rx.is_some() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    state.default_dir_rx = Some(rx);
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("rbu-export-desktop".into())
        .spawn(move || {
            let resolved = rbu_win32::desktop_directory()
                .ok()
                .filter(|path| !path.as_os_str().is_empty());
            let _ = tx.send(resolved);
            ctx.request_repaint();
        });
    if spawned.is_err() {
        // Fall back to the probe-free default; never retry per frame.
        state.default_dir_rx = None;
        state.default_dir_resolved = true;
    }
}

/// Opens the native save dialog on a detached thread (one at a time).
///
/// The thread is never joined, so leaving the app while the dialog is open
/// cannot block shutdown; its result arrives through
/// [`ExportState::poll_browse_result`] on the next repaint it requests.
fn start_browse(ctx: &egui::Context, state: &mut ExportState) {
    if state.browse_pending() {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    state.browse_rx = Some(rx);
    let default_dir = state.default_dir.clone();
    let default_name = state.browse_default_name();
    let format = win32_format(state.format);
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new()
        .name("rbu-export-browse".into())
        .spawn(move || {
            let result = rbu_win32::save_export_file(default_dir.as_deref(), &default_name, format)
                .map_err(|error| error.to_string());
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    if let Err(error) = spawned {
        state.browse_rx = None;
        state.error = Some(format!("无法打开文件对话框：{error}"));
    }
}

/// Maps the GUI format onto the dialog crate's format (same extensions).
fn win32_format(format: ExportFormat) -> rbu_win32::ExportFileFormat {
    match format {
        ExportFormat::AppIds => rbu_win32::ExportFileFormat::AppIds,
        ExportFormat::Csv => rbu_win32::ExportFileFormat::Csv,
        ExportFormat::Json => rbu_win32::ExportFileFormat::Json,
    }
}

/// Validates the path, clears the previous notice, and hands the write to the
/// worker. Errors stay inline so the dialog never closes on a bad path.
fn export(ctx: &egui::Context, state: &mut ExportState, commands: &Sender<GuiCommand>) {
    let path = match state.target_path() {
        Ok(path) => path,
        Err(message) => {
            state.error = Some(message);
            state.done = None;
            return;
        }
    };
    if state.app_ids.is_empty() {
        state.error = Some("先选择一个或多个应用。".to_owned());
        return;
    }
    state.error = None;
    state.done = None;
    if commands
        .send(GuiCommand::ExportSelection {
            path,
            format: state.format,
            app_ids: state.app_ids.clone(),
        })
        .is_err()
    {
        state.error = Some("引擎工作进程未运行".to_owned());
        return;
    }
    state.pending = true;
    // Focus leaves the text field so the modal's own keyboard handling applies.
    ctx.memory_mut(|memory| memory.stop_text_input());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::settings::ThemeSetting;
    use crate::test_support::{
        clipped_text_except_editable, paint, text_past_except_editable, texts, THEMES,
    };
    use std::path::{Path, PathBuf};

    const WINDOWS_TEMP_PATH: &str =
        r"C:\Users\RUNNER~1\AppData\Local\Temp\.tmpWWWWWW\rbu-selected.txt";
    const ONEDRIVE_PATH: &str = r"C:\Users\runneradmin\OneDrive - Contoso Corporation\EnterpriseSoftwareInventoryArchiveForManagedWindowsWorkstationsAcrossAllRegionalOfficesAndSubsidiaries\2026\Q4\rbu-selected.txt";
    const LONG_WINDOWS_PATHS: [&str; 2] = [WINDOWS_TEMP_PATH, ONEDRIVE_PATH];

    fn path_in(dir: &Path) -> String {
        dir.join("rbu-selected.txt").display().to_string()
    }

    fn state_for(dir: &Path) -> ExportState {
        let mut state = ExportState::default();
        state.begin(vec!["app:1".into(), "app:2".into()]);
        state.path = path_in(dir);
        state
    }

    fn paint_modal(
        theme: ThemeSetting,
        state: &mut ExportState,
    ) -> Vec<egui::epaint::ClippedShape> {
        let (commands, _commands_rx) = std::sync::mpsc::channel();
        paint(900.0, 700.0, theme, |ui| {
            super::show(ui.ctx(), state, &commands);
        })
    }

    fn content_right(painted: &[(String, egui::Rect)]) -> f32 {
        painted
            .iter()
            .find_map(|(text, rect)| (text == "Export selected apps").then(|| rect.left()))
            .expect("the modal title anchors the content box")
            + MODAL_WIDTH
    }

    /// The long path must be present in a horizontally-scrollable single-line
    /// field that clips it to the field's own rect, not to the window edge.
    fn assert_path_field_scrolls(
        shapes: &[egui::epaint::ClippedShape],
        path: &str,
        content_right: f32,
    ) {
        let (galley, rect, clip) = shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == path => Some((
                    &text.galley,
                    egui::Rect::from_min_size(text.pos, text.galley.size()),
                    clipped.clip_rect,
                )),
                _ => None,
            })
            .expect("the path field paints the full path");
        assert!(
            galley.job.wrap.max_width.is_infinite(),
            "the path field must keep its single-line scrollable galley"
        );
        assert!(
            rect.right() > clip.right() + 0.5,
            "the test path must be wider than the field so scrolling is exercised"
        );
        assert!(
            clip.right() <= content_right + 0.5,
            "the path field must clip its content inside the modal"
        );
    }

    /// Both themes paint the whole dialog without clipping a label.
    #[test]
    fn export_modal_matches_the_spec_in_both_themes() {
        for theme_setting in THEMES {
            for path in LONG_WINDOWS_PATHS {
                let mut state = ExportState::default();
                state.begin(vec!["app:1".into(), "app:2".into()]);
                state.path = path.to_owned();
                let shapes = paint_modal(theme_setting, &mut state);
                let painted = texts(&shapes);
                let has = |label: &str| painted.iter().any(|(text, _)| text == label);
                for label in [
                    "Export selected apps",
                    "2 apps selected",
                    "App IDs",
                    "CSV",
                    "JSON",
                    state.format.tooltip(),
                    "Save to",
                    "Browse…",
                    "Cancel",
                    "Export",
                ] {
                    assert!(has(label), "{theme_setting:?}: {label:?} is not painted");
                }
                assert!(
                    has(path),
                    "{theme_setting:?}: the path field must paint the full path {path:?}"
                );
                let content_right = content_right(&painted);
                assert_path_field_scrolls(&shapes, path, content_right);
                assert!(
                    clipped_text_except_editable(&shapes, &[path]).is_empty(),
                    "{theme_setting:?}: export text is clipped for {path:?}: {:?}",
                    clipped_text_except_editable(&shapes, &[path])
                );
                assert!(
                    text_past_except_editable(&shapes, content_right, &[path]).is_empty(),
                    "{theme_setting:?}: export text overflows its content box for {path:?}: {:?}",
                    text_past_except_editable(&shapes, content_right, &[path])
                );
                // The primary is the accent fill the design system specifies, so a
                // theme that lost the token would fail here.
                let tokens = theme::tokens_for(theme_setting == ThemeSetting::Dark);
                assert!(
                    shapes.iter().any(|clipped| matches!(
                        &clipped.shape,
                        egui::Shape::Rect(rect) if rect.fill == tokens.accent
                    )),
                    "{theme_setting:?}: the Export primary has no accent fill"
                );
            }
        }
    }

    /// A successful write swaps the primary to Close and keeps the path.
    #[test]
    fn a_finished_export_reports_the_path_in_both_themes() {
        for theme_setting in THEMES {
            for path in LONG_WINDOWS_PATHS {
                let mut state = ExportState::default();
                state.begin(vec!["app:1".into(), "app:2".into()]);
                state.path = path.to_owned();
                let message = format!("Exported 2 app(s) to {path}");
                state.on_finished(Ok(message.clone()));
                let shapes = paint_modal(theme_setting, &mut state);
                let painted = texts(&shapes);
                assert!(
                    painted.iter().any(|(text, _)| text == &message),
                    "{theme_setting:?}: the success notice is not painted for {path:?}"
                );
                assert!(
                    painted.iter().any(|(text, _)| text == "Close"),
                    "{theme_setting:?}: a finished export must offer Close"
                );
                assert!(
                    !painted.iter().any(|(text, _)| text == "Cancel"),
                    "{theme_setting:?}: a finished export has nothing to cancel"
                );
                let content_right = content_right(&painted);
                assert_path_field_scrolls(&shapes, path, content_right);
                assert!(
                    clipped_text_except_editable(&shapes, &[path]).is_empty(),
                    "{theme_setting:?}: the notice is clipped for {path:?}: {:?}",
                    clipped_text_except_editable(&shapes, &[path])
                );
                assert!(
                    text_past_except_editable(&shapes, content_right, &[path]).is_empty(),
                    "{theme_setting:?}: the notice overflows the modal for {path:?}: {:?}",
                    text_past_except_editable(&shapes, content_right, &[path])
                );
            }
        }
    }

    /// A bad path keeps the dialog open with the reason, without writing.
    #[test]
    fn an_invalid_path_reports_inline() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_for(dir.path());
        let (commands, commands_rx) = std::sync::mpsc::channel();
        state.path = "relative.txt".to_owned();
        let ui_ctx = egui::Context::default();
        let _ = ui_ctx.run_ui(egui::RawInput::default(), |ui| {
            export(ui.ctx(), &mut state, &commands);
        });
        assert_eq!(
            state.error.as_deref(),
            Some("The export path must be absolute.")
        );
        assert!(commands_rx.try_recv().is_err(), "nothing is written");
        assert!(state.done.is_none());
    }

    /// A locked-down worker reports instead of panicking.
    #[test]
    fn a_stopped_worker_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_for(dir.path());
        let (commands, commands_rx) = std::sync::mpsc::channel::<GuiCommand>();
        drop(commands_rx);
        let ui_ctx = egui::Context::default();
        let _ = ui_ctx.run_ui(egui::RawInput::default(), |ui| {
            export(ui.ctx(), &mut state, &commands);
        });
        assert_eq!(
            state.error.as_deref(),
            Some("The engine worker is not running")
        );
    }

    /// A Browse… choice delivered through the stored receiver (as the
    /// background thread + repaint would) replaces the typed path.
    #[test]
    fn a_browsed_path_replaces_the_typed_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_for(dir.path());
        state.error = Some("stale".into());
        let chosen: PathBuf = dir.path().join("picked.csv");
        let (tx, rx) = std::sync::mpsc::channel();
        state.browse_rx = Some(rx);
        tx.send(Ok(Some(chosen.clone()))).unwrap();
        let _shapes = paint_modal(ThemeSetting::Light, &mut state);
        assert_eq!(state.path, chosen.display().to_string());
        assert!(state.user_chosen);
        assert!(state.error.is_none());
        assert!(!state.browse_pending());
    }

    #[test]
    fn cancelling_browse_leaves_the_path_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_for(dir.path());
        let before = state.path.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        state.browse_rx = Some(rx);
        tx.send(Ok(None)).unwrap();
        let _shapes = paint_modal(ThemeSetting::Dark, &mut state);
        assert_eq!(state.path, before);
        assert!(!state.user_chosen);
        assert!(!state.browse_pending());
    }

    #[test]
    fn a_browse_failure_shows_the_inline_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_for(dir.path());
        let (tx, rx) = std::sync::mpsc::channel();
        state.browse_rx = Some(rx);
        tx.send(Err("The save dialog failed: boom".to_owned()))
            .unwrap();
        let shapes = paint_modal(ThemeSetting::Light, &mut state);
        assert_eq!(state.error.as_deref(), Some("The save dialog failed: boom"));
        assert!(
            texts(&shapes)
                .iter()
                .any(|(text, _)| text == "The save dialog failed: boom"),
            "the browse error is not painted inline"
        );
    }

    /// While a dialog is pending the Browse… action stays but is inert:
    /// starting another one must not replace the pending receiver.
    #[test]
    fn a_pending_browse_is_not_restarted() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_for(dir.path());
        let (tx, rx) = std::sync::mpsc::channel();
        state.browse_rx = Some(rx);
        let ctx = egui::Context::default();
        start_browse(&ctx, &mut state);
        assert!(state.browse_pending(), "the original receiver must survive");
        drop(tx);
    }

    /// The resolved Desktop retargets an untouched auto-generated path…
    #[test]
    fn resolved_default_dir_updates_an_untouched_auto_path_when_painted() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = ExportState::default();
        state.begin(vec!["app:1".into()]);
        let auto_name = Path::new(&state.path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        state.default_dir_rx = Some(rx);
        tx.send(Some(dir.path().to_path_buf())).unwrap();
        let _shapes = paint_modal(ThemeSetting::Light, &mut state);
        assert_eq!(state.default_dir.as_deref(), Some(dir.path()));
        assert_eq!(
            state.path,
            dir.path().join(&auto_name).display().to_string()
        );
    }

    /// …but never a path the user has already chosen.
    #[test]
    fn resolved_default_dir_never_overwrites_a_user_path_when_painted() {
        let dir = tempfile::tempdir().unwrap();
        let resolved = tempfile::tempdir().unwrap();
        let mut state = state_for(dir.path());
        state.user_chosen = true;
        let before = state.path.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        state.default_dir_rx = Some(rx);
        tx.send(Some(resolved.path().to_path_buf())).unwrap();
        let _shapes = paint_modal(ThemeSetting::Dark, &mut state);
        assert_eq!(state.default_dir.as_deref(), Some(resolved.path()));
        assert_eq!(state.path, before);
    }

    #[test]
    fn gui_formats_map_to_the_dialog_formats() {
        for (gui, win32) in [
            (ExportFormat::AppIds, rbu_win32::ExportFileFormat::AppIds),
            (ExportFormat::Csv, rbu_win32::ExportFileFormat::Csv),
            (ExportFormat::Json, rbu_win32::ExportFileFormat::Json),
        ] {
            assert_eq!(win32_format(gui), win32);
            assert_eq!(win32.extension(), gui.extension());
        }
    }

    #[test]
    fn enter_exports_once_and_closes_only_after_the_write_finishes() {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut applied_theme = None;
        let mut applied_dark = None;
        crate::theme::apply(
            &ctx,
            ThemeSetting::Light,
            &mut applied_theme,
            &mut applied_dark,
        );
        let dir = tempfile::tempdir().unwrap();
        let mut state = state_for(dir.path());
        let (commands, sent) = std::sync::mpsc::channel();
        let frame = |state: &mut ExportState, events: Vec<egui::Event>| -> egui::FullOutput {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                super::show(ui.ctx(), state, &commands);
            })
        };
        let enter = || {
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: Some(egui::Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        for _ in 0..3 {
            let _ = frame(&mut state, Vec::new());
        }

        let _ = frame(&mut state, enter());
        let first: Vec<GuiCommand> = sent.try_iter().collect();
        assert_eq!(
            first
                .iter()
                .filter(|command| matches!(command, GuiCommand::ExportSelection { .. }))
                .count(),
            1,
            "Enter should enqueue exactly one export"
        );
        assert!(state.pending);
        assert!(state.open);

        let _ = frame(&mut state, enter());
        assert!(
            sent.try_iter().collect::<Vec<_>>().is_empty(),
            "Enter while pending must not enqueue a second write"
        );
        assert!(state.open);

        state.on_finished(Ok("Wrote the selection.".to_owned()));
        let _ = frame(&mut state, enter());
        assert!(!state.open, "Enter should close a finished export");
        assert!(sent.try_iter().collect::<Vec<_>>().is_empty());

        let escape = || {
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: Some(egui::Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        let mut state = state_for(dir.path());
        state.pending = true;
        for _ in 0..3 {
            let _ = frame(&mut state, Vec::new());
        }
        let _ = frame(&mut state, escape());
        assert!(state.open, "Esc must not dismiss a pending export");
        state.pending = false;
        let _ = frame(&mut state, escape());
        assert!(!state.open, "Esc should dismiss an idle export");
    }
}
