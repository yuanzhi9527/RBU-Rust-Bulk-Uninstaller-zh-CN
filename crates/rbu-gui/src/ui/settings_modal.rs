//! Dedicated Settings modal (Phase 1): the four persisted uninstall defaults
//! moved out of the Tools popup, plus the opt-in classic BCU row tint.

use std::path::PathBuf;

use egui::{Align, Context, Id, Label, Layout, RichText, TextEdit, Ui};

use crate::state::settings::{SearchEngine, ThemeSetting};
use crate::state::wizard::WizardPreferences;
use crate::theme;
use crate::ui::{fluent_checkbox_row, modal, primary_button, secondary_button, section_title};

pub const SETTINGS_MODAL_ID: &str = "rbu.settings.modal";
pub const SETTINGS_MODAL_WIDTH: f32 = 600.0;

/// Values produced by one Settings modal frame. `dirty` is true when any
/// preference or the classic tint changed; the caller persists it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingsModalOutput {
    pub dirty: bool,
    pub theme: ThemeSetting,
    pub preferences: WizardPreferences,
    pub classic_bcu_row_tint: bool,
    pub search_engine: SearchEngine,
    pub parallel_non_msi: usize,
    pub pre_uninstall_command: String,
    pub post_uninstall_command: String,
    pub flash_taskbar: bool,
    pub completion_chime: bool,
    /// "添加文件夹…" was clicked; the app asks the worker to open the native
    /// folder picker.
    pub add_folder: bool,
    /// A folder row's Remove button was clicked; `portable_folders` was updated.
    pub folders_changed: bool,
}

fn toggle_row(ui: &mut Ui, checked: &mut bool, label: &str, tooltip: &str) -> bool {
    let clicked = fluent_checkbox_row(ui, *checked, label, true)
        .on_hover_text(tooltip)
        .clicked();
    if clicked {
        *checked = !*checked;
    }
    clicked
}

struct SettingsDraft {
    theme: ThemeSetting,
    preferences: WizardPreferences,
    classic_bcu_row_tint: bool,
    search_engine: SearchEngine,
    parallel_non_msi: usize,
    pre_uninstall_command: String,
    post_uninstall_command: String,
    flash_taskbar: bool,
    completion_chime: bool,
}

fn hook_error(command: &str) -> Option<String> {
    rbu_core::validate_hook(Some(command), &rbu_core::RealFileSystem).err()
}

fn hook_warning(ui: &mut Ui, label: &str, command: &str, tokens: &crate::theme::Tokens) {
    if let Some(error) = hook_error(command) {
        ui.label(
            RichText::new(format!("{label}: {error}"))
                .size(11.0)
                .color(tokens.danger),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn show_left_column(
    ui: &mut Ui,
    draft: &mut SettingsDraft,
    dirty: &mut bool,
    portable_folders: &mut Vec<PathBuf>,
    add_folder_pending: bool,
    add_folder: &mut bool,
    folders_changed: &mut bool,
    tokens: &crate::theme::Tokens,
) {
    section_title(ui, "卸载默认值");
    ui.add_space(4.0);
    if toggle_row(
        ui,
        &mut draft.preferences.quiet,
        "静默模式",
        "新的卸载运行将以此选择开始；向导的“选项”步骤可为每次运行更改它",
    ) {
        *dirty = true;
    }
    ui.add_space(4.0);
    if toggle_row(
        ui,
        &mut draft.preferences.kill_locking,
        "自动结束占用进程",
        "新的卸载运行将以此选择开始；向导的“选项”步骤可为每次运行更改它",
    ) {
        *dirty = true;
    }
    ui.add_space(4.0);
    if toggle_row(
        ui,
        &mut draft.preferences.restore_point,
        "创建还原点",
        "新的卸载运行将以此选择开始；向导的“安全”步骤可为每次运行更改它",
    ) {
        *dirty = true;
    }
    ui.add_space(4.0);
    if toggle_row(
        ui,
        &mut draft.preferences.backup_registry,
        "清理前备份注册表残留",
        "新的卸载运行将以此选择开始；向导的“安全”步骤可为每次运行更改它",
    ) {
        *dirty = true;
    }

    ui.add_space(12.0);
    section_title(ui, "外观");
    ui.add_space(4.0);
    ui.label(RichText::new("主题").size(12.0).color(tokens.text));
    ui.add_space(2.0);
    let mut selected_theme = draft.theme;
    egui::ComboBox::from_id_salt("settings-theme")
        .selected_text(theme_label(selected_theme))
        .width(ui.available_width().clamp(140.0, 240.0))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut selected_theme, ThemeSetting::System, "系统");
            ui.selectable_value(&mut selected_theme, ThemeSetting::Light, "浅色");
            ui.selectable_value(&mut selected_theme, ThemeSetting::Dark, "深色");
        });
    if selected_theme != draft.theme {
        draft.theme = selected_theme;
        *dirty = true;
        ui.ctx().request_repaint();
    }
    ui.add_space(8.0);
    if toggle_row(
        ui,
        &mut draft.classic_bcu_row_tint,
        "经典 BCU 行底色",
        "按状态为整行着色，而不只是左侧边条；关闭则保持平静的默认外观。",
    ) {
        *dirty = true;
    }
    ui.label(
        RichText::new(
            "按状态为整行着色，而不只是左侧边条；关闭则保持平静的默认外观。",
        )
        .size(11.0)
        .color(tokens.text_faint),
    );

    ui.add_space(12.0);
    ui.label(
        RichText::new("网页搜索引擎")
            .size(12.0)
            .color(tokens.text),
    );
    ui.add_space(2.0);
    egui::ComboBox::from_id_salt("settings-web-search-engine")
        .selected_text(draft.search_engine.label())
        .width(ui.available_width().clamp(140.0, 240.0))
        .show_ui(ui, |ui| {
            for engine in SearchEngine::ALL {
                if ui
                    .selectable_label(draft.search_engine == engine, engine.label())
                    .clicked()
                {
                    if draft.search_engine != engine {
                        draft.search_engine = engine;
                        *dirty = true;
                    }
                    ui.close();
                }
            }
        });
    ui.label(
        RichText::new(
            "自动模式使用默认浏览器自身的搜索，失败时回退到 Google。指定引擎则打开其编码后的搜索 URL。",
        )
        .size(11.0)
        .color(tokens.text_faint),
    );

    ui.add_space(12.0);
    section_title(ui, "便携应用文件夹");
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "额外扫描便携应用的文件夹。移除文件夹绝不会删除其文件。",
        )
        .size(11.0)
        .color(tokens.text_faint),
    );
    ui.add_space(4.0);
    if portable_folders.is_empty() {
        ui.label(
            RichText::new("尚无自定义便携文件夹。")
                .size(11.5)
                .color(tokens.text_muted),
        );
    } else {
        let mut remove_index = None;
        for (index, folder) in portable_folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if crate::ui::ghost_button(ui, "删除").clicked() {
                        remove_index = Some(index);
                    }
                    let path = folder.display().to_string();
                    ui.add(
                        Label::new(RichText::new(&path).size(11.5).color(tokens.text)).truncate(),
                    )
                    .on_hover_text(path);
                });
            });
        }
        if let Some(index) = remove_index {
            if index < portable_folders.len() {
                portable_folders.remove(index);
                *folders_changed = true;
            }
        }
    }
    ui.add_space(4.0);
    let add = ui
        .add_enabled_ui(!add_folder_pending, |ui| {
            ui.horizontal(|ui| secondary_button(ui, "添加文件夹…"))
                .inner
        })
        .inner;
    let add = if add_folder_pending {
        add.on_disabled_hover_text("在 Windows 对话框中选择文件夹…")
    } else {
        add.on_hover_text("选择要扫描便携应用的文件夹")
    };
    if add.clicked() {
        *add_folder = true;
    }
    if add_folder_pending {
        ui.label(
            RichText::new("文件夹选择器已打开…")
                .size(11.0)
                .color(tokens.text_muted),
        );
    }
}

fn show_right_column(
    ui: &mut Ui,
    draft: &mut SettingsDraft,
    dirty: &mut bool,
    tokens: &crate::theme::Tokens,
) {
    section_title(ui, "卸载执行");
    ui.add_space(4.0);
    ui.label(RichText::new("并行运行非 MSI 卸载程序").size(12.0));
    ui.add_space(2.0);
    if let Some(picked) = crate::ui::segmented_toggle(
        ui,
        draft.parallel_non_msi,
        &[
            (1, "1", "每次运行一个卸载程序"),
            (2, "2", "并行运行两个非 MSI 卸载程序"),
            (3, "3", "并行运行三个非 MSI 卸载程序"),
            (4, "4", "并行运行 4 个非 MSI 卸载程序"),
        ],
    ) {
        if picked != draft.parallel_non_msi {
            draft.parallel_non_msi = picked;
            *dirty = true;
        }
    }
    ui.label(
        RichText::new("MSI 安装程序始终逐个运行。")
            .size(11.0)
            .color(tokens.text_faint),
    );

    ui.add_space(12.0);
    section_title(ui, "卸载钩子");
    ui.add_space(4.0);
    ui.label(
        RichText::new(
            "仅在配置命令时运行；直接执行，不经 shell。环境变量：RBU_APP_ID、RBU_APP_NAME、RBU_PHASE。",
        )
        .size(11.0)
        .color(tokens.text_faint),
    );
    ui.add_space(4.0);
    ui.label(RichText::new("卸载前命令").size(12.0));
    ui.add(
        TextEdit::singleline(&mut draft.pre_uninstall_command)
            .desired_width(ui.available_width())
            .hint_text("powershell.exe -File before.ps1"),
    );
    hook_warning(
        ui,
        "卸载前命令",
        &draft.pre_uninstall_command,
        tokens,
    );
    ui.add_space(6.0);
    ui.label(RichText::new("卸载后命令").size(12.0));
    ui.add(
        TextEdit::singleline(&mut draft.post_uninstall_command)
            .desired_width(ui.available_width())
            .hint_text("powershell.exe -File after.ps1"),
    );
    hook_warning(
        ui,
        "卸载后命令",
        &draft.post_uninstall_command,
        tokens,
    );

    ui.add_space(12.0);
    section_title(ui, "完成提醒");
    ui.add_space(4.0);
    if toggle_row(
        ui,
        &mut draft.flash_taskbar,
        "完成时闪烁任务栏",
        "非试运行队列完成时，RBU 任务栏按钮闪烁一次。手动中止的运行不会提醒。",
    ) {
        *dirty = true;
    }
    ui.add_space(4.0);
    if toggle_row(
        ui,
        &mut draft.completion_chime,
        "播放完成提示音",
        "非试运行队列完成时播放一次 Windows 通知声音。手动中止的运行保持静默。",
    ) {
        *dirty = true;
    }
    ui.label(
        RichText::new(
            "非试运行的卸载队列完成时触发一次；手动中止的运行保持静默。",
        )
            .size(11.0)
            .color(tokens.text_faint),
    );
}

/// Renders the Settings modal while `*open` is true. Esc/backdrop/Done closes it.
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &Context,
    open: &mut bool,
    preferences: &mut WizardPreferences,
    classic_bcu_row_tint: &mut bool,
    search_engine: &mut SearchEngine,
    portable_folders: &mut Vec<PathBuf>,
    add_folder_pending: bool,
    parallel_non_msi: &mut usize,
    pre_uninstall_command: &mut String,
    post_uninstall_command: &mut String,
    flash_taskbar: &mut bool,
    completion_chime: &mut bool,
    theme: ThemeSetting,
) -> SettingsModalOutput {
    let pre_draft_id = Id::new(SETTINGS_MODAL_ID).with("pre-hook-draft");
    let post_draft_id = Id::new(SETTINGS_MODAL_ID).with("post-hook-draft");
    if !*open {
        ctx.data_mut(|data| {
            let _ = data.remove_temp::<String>(pre_draft_id);
            let _ = data.remove_temp::<String>(post_draft_id);
        });
        return SettingsModalOutput {
            dirty: false,
            theme,
            preferences: *preferences,
            classic_bcu_row_tint: *classic_bcu_row_tint,
            search_engine: *search_engine,
            parallel_non_msi: *parallel_non_msi,
            pre_uninstall_command: pre_uninstall_command.clone(),
            post_uninstall_command: post_uninstall_command.clone(),
            flash_taskbar: *flash_taskbar,
            completion_chime: *completion_chime,
            add_folder: false,
            folders_changed: false,
        };
    }
    let (pre_draft, post_draft) = ctx.data_mut(|data| {
        (
            data.get_temp_mut_or(pre_draft_id, pre_uninstall_command.clone())
                .clone(),
            data.get_temp_mut_or(post_draft_id, post_uninstall_command.clone())
                .clone(),
        )
    });
    let mut draft = SettingsDraft {
        theme,
        preferences: *preferences,
        classic_bcu_row_tint: *classic_bcu_row_tint,
        search_engine: *search_engine,
        parallel_non_msi: (*parallel_non_msi).clamp(1, 4),
        pre_uninstall_command: pre_draft,
        post_uninstall_command: post_draft,
        flash_taskbar: *flash_taskbar,
        completion_chime: *completion_chime,
    };
    let mut dirty = false;
    let mut add_folder = false;
    let mut folders_changed = false;
    let mut close_clicked = false;
    let close_requested = modal::show(
        ctx,
        Id::new(SETTINGS_MODAL_ID),
        "设置",
        SETTINGS_MODAL_WIDTH,
        |_ui| {},
        |ui| {
            let tokens = *theme::tokens(ui);
            let wide = ui.available_width() >= 500.0;
            if wide {
                ui.columns(2, |columns| {
                    show_left_column(
                        &mut columns[0],
                        &mut draft,
                        &mut dirty,
                        portable_folders,
                        add_folder_pending,
                        &mut add_folder,
                        &mut folders_changed,
                        &tokens,
                    );
                    show_right_column(&mut columns[1], &mut draft, &mut dirty, &tokens);
                });
            } else {
                let max_height = (ctx.content_rect().height() - 190.0).clamp(200.0, 560.0);
                egui::ScrollArea::vertical()
                    .max_height(max_height)
                    .show(ui, |ui| {
                        show_left_column(
                            ui,
                            &mut draft,
                            &mut dirty,
                            portable_folders,
                            add_folder_pending,
                            &mut add_folder,
                            &mut folders_changed,
                            &tokens,
                        );
                        ui.add_space(12.0);
                        show_right_column(ui, &mut draft, &mut dirty, &tokens);
                    });
            }

            let hooks_valid = hook_error(&draft.pre_uninstall_command).is_none()
                && hook_error(&draft.post_uninstall_command).is_none();
            modal::footer(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let done = ui
                        .add_enabled_ui(hooks_valid, |ui| primary_button(ui, "完成"))
                        .inner;
                    let done = if hooks_valid {
                        done
                    } else {
                        done.on_disabled_hover_text("关闭前请修正无效的卸载钩子")
                    };
                    if done.clicked() {
                        close_clicked = true;
                    }
                });
            });
        },
    );

    let hooks_valid = hook_error(&draft.pre_uninstall_command).is_none()
        && hook_error(&draft.post_uninstall_command).is_none();
    let hook_dirty = hooks_valid
        && (draft.pre_uninstall_command != *pre_uninstall_command
            || draft.post_uninstall_command != *post_uninstall_command);
    let dirty = dirty || hook_dirty;
    if dirty {
        *preferences = draft.preferences;
        *classic_bcu_row_tint = draft.classic_bcu_row_tint;
        *search_engine = draft.search_engine;
        *parallel_non_msi = draft.parallel_non_msi;
        if hooks_valid {
            *pre_uninstall_command = draft.pre_uninstall_command.clone();
            *post_uninstall_command = draft.post_uninstall_command.clone();
        }
        *flash_taskbar = draft.flash_taskbar;
        *completion_chime = draft.completion_chime;
    }
    if close_requested || close_clicked {
        *open = false;
        ctx.data_mut(|data| {
            let _ = data.remove_temp::<String>(pre_draft_id);
            let _ = data.remove_temp::<String>(post_draft_id);
        });
    } else {
        ctx.data_mut(|data| {
            data.insert_temp(pre_draft_id, draft.pre_uninstall_command.clone());
            data.insert_temp(post_draft_id, draft.post_uninstall_command.clone());
        });
    }
    SettingsModalOutput {
        dirty,
        theme: draft.theme,
        preferences: *preferences,
        classic_bcu_row_tint: *classic_bcu_row_tint,
        search_engine: *search_engine,
        parallel_non_msi: *parallel_non_msi,
        pre_uninstall_command: pre_uninstall_command.clone(),
        post_uninstall_command: post_uninstall_command.clone(),
        flash_taskbar: *flash_taskbar,
        completion_chime: *completion_chime,
        add_folder,
        folders_changed,
    }
}

fn theme_label(theme: ThemeSetting) -> &'static str {
    match theme {
        ThemeSetting::System => "系统",
        ThemeSetting::Light => "浅色",
        ThemeSetting::Dark => "深色",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::settings::ThemeSetting;
    use crate::test_support::{clipped_text, paint, rects_with_radius, texts, THEMES};

    fn show_modal(
        ctx: &Context,
        open: &mut bool,
        prefs: &mut WizardPreferences,
        tint: &mut bool,
        folders: &mut Vec<PathBuf>,
        add_folder_pending: bool,
    ) -> SettingsModalOutput {
        let mut parallel = 1;
        let mut engine = SearchEngine::default();
        let mut pre = String::new();
        let mut post = String::new();
        let mut flash = true;
        let mut chime = false;
        show(
            ctx,
            open,
            prefs,
            tint,
            &mut engine,
            folders,
            add_folder_pending,
            &mut parallel,
            &mut pre,
            &mut post,
            &mut flash,
            &mut chime,
            ThemeSetting::System,
        )
    }

    #[test]
    fn closed_modal_is_inert_and_returns_current_values() {
        let ctx = Context::default();
        let mut open = false;
        let mut prefs = WizardPreferences::default();
        let mut tint = false;
        let mut folders = Vec::new();
        let out = show_modal(&ctx, &mut open, &mut prefs, &mut tint, &mut folders, false);
        assert!(!out.dirty);
        assert_eq!(out.preferences, prefs);
        assert!(!out.classic_bcu_row_tint);
        assert!(!out.add_folder);
        assert!(!out.folders_changed);
    }

    #[test]
    fn settings_modal_paints_sections_and_toggles_in_both_themes() {
        for theme_setting in THEMES {
            let shapes = paint(960.0, 720.0, theme_setting, |ui| {
                let mut open = true;
                let mut prefs = WizardPreferences::default();
                let mut tint = false;
                let mut folders = Vec::new();
                let _ = show_modal(
                    ui.ctx(),
                    &mut open,
                    &mut prefs,
                    &mut tint,
                    &mut folders,
                    false,
                );
            });
            let labels: Vec<String> = texts(&shapes).into_iter().map(|(text, _)| text).collect();
            for expected in [
                "Settings",
                "Uninstall defaults",
                "Quiet mode",
                "Automatically end locking processes",
                "Create restore point",
                "Back up registry leftovers before cleanup",
                "Appearance",
                "Theme",
                "Classic BCU row tinting",
                "Portable app folders",
                "No custom portable folders yet.",
                "Add folder…",
                "Done",
            ] {
                assert!(
                    labels.iter().any(|label| label == expected),
                    "{theme_setting:?}: missing {expected:?}"
                );
            }
            assert!(clipped_text(&shapes).is_empty());
        }
    }

    #[test]
    fn add_folder_button_is_a_compact_secondary_action() {
        for theme_setting in THEMES {
            let tokens = theme::tokens_for(theme_setting == ThemeSetting::Dark);
            let shapes = paint(960.0, 720.0, theme_setting, |ui| {
                let mut open = true;
                let mut prefs = WizardPreferences::default();
                let mut tint = false;
                let mut folders = Vec::new();
                let _ = show_modal(
                    ui.ctx(),
                    &mut open,
                    &mut prefs,
                    &mut tint,
                    &mut folders,
                    false,
                );
            });
            let label = texts(&shapes)
                .into_iter()
                .find(|(text, _)| text == "Add folder…")
                .map(|(_, rect)| rect)
                .expect("Add folder label was painted");
            let button = shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Rect(rect)
                        if rect.corner_radius.nw == 6
                            && rect.fill == tokens.surface
                            && rect.stroke.color == tokens.control_border
                            && (rect.stroke.width - 1.0).abs() < f32::EPSILON
                            && rect.rect.contains(label.center()) =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| {
                    panic!("{theme_setting:?}: Add folder painted no secondary button")
                });
            assert!(
                button.width() <= label.width() + 40.0 && button.width() < 220.0,
                "{theme_setting:?}: Add folder button stretched to {}px (label {}px)",
                button.width(),
                label.width()
            );
        }
    }

    #[test]
    fn portable_folders_render_with_remove_and_picker_state() {
        let shapes = paint(960.0, 720.0, ThemeSetting::Light, |ui| {
            let mut open = true;
            let mut prefs = WizardPreferences::default();
            let mut tint = false;
            let mut folders = vec![PathBuf::from(r"D:\Portable")];
            let _ = show_modal(
                ui.ctx(),
                &mut open,
                &mut prefs,
                &mut tint,
                &mut folders,
                true,
            );
        });
        let labels: Vec<String> = texts(&shapes).into_iter().map(|(text, _)| text).collect();
        for expected in [
            "Portable app folders",
            r"D:\Portable",
            "Remove",
            "Add folder…",
            "Folder picker is open…",
        ] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing portable folder UI {expected:?}"
            );
        }
    }

    #[test]
    fn settings_modal_card_fits_narrow_viewport() {
        let shapes = paint(480.0, 640.0, ThemeSetting::Light, |ui| {
            let mut open = true;
            let mut prefs = WizardPreferences::default();
            let mut tint = false;
            let mut folders = Vec::new();
            let _ = show_modal(
                ui.ctx(),
                &mut open,
                &mut prefs,
                &mut tint,
                &mut folders,
                false,
            );
        });
        let cards = rects_with_radius(&shapes, 8);
        assert!(!cards.is_empty());
        assert!(cards.iter().all(|rect| rect.width() <= 480.0));
    }

    #[test]
    fn clicking_quiet_mode_flips_the_saved_default_and_marks_dirty() {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx);
        let mut applied_theme = None;
        let mut applied_dark = None;
        crate::theme::apply(
            &ctx,
            ThemeSetting::Light,
            &mut applied_theme,
            &mut applied_dark,
        );
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 720.0));
        let mut open = true;
        let mut prefs = WizardPreferences::default();
        let mut tint = false;
        let mut folders = Vec::new();
        let mut output = SettingsModalOutput::default();
        let mut full = None;
        for _ in 0..4 {
            full = Some(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| {
                    output = show_modal(
                        ui.ctx(),
                        &mut open,
                        &mut prefs,
                        &mut tint,
                        &mut folders,
                        false,
                    );
                },
            ));
        }
        let full = full.expect("two warm-up frames");
        let mut boxes: Vec<egui::Rect> = rects_with_radius(&full.shapes, 4)
            .into_iter()
            .filter(|rect| rect.width() == 16.0 && rect.height() == 16.0)
            .collect();
        boxes.sort_by(|a, b| a.top().total_cmp(&b.top()));
        boxes.dedup_by(|a, b| (a.top() - b.top()).abs() < 0.5);
        let pos = boxes
            .first()
            .map(|rect| rect.center())
            .expect("the Quiet mode checkbox paints");
        let click = |pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut dirty_any = false;
        for events in [
            vec![egui::Event::PointerMoved(pos)],
            vec![click(true)],
            vec![click(false)],
            vec![],
        ] {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ui| {
                    output = show_modal(
                        ui.ctx(),
                        &mut open,
                        &mut prefs,
                        &mut tint,
                        &mut folders,
                        false,
                    );
                },
            );
            dirty_any |= output.dirty;
        }
        assert!(dirty_any);
        assert!(!prefs.quiet);
        assert!(!output.preferences.quiet);
        assert!(open);
    }

    #[test]
    fn escape_closes_the_settings_modal() {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx);
        let mut applied_theme = None;
        let mut applied_dark = None;
        crate::theme::apply(
            &ctx,
            ThemeSetting::Light,
            &mut applied_theme,
            &mut applied_dark,
        );
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 720.0));
        let mut open = true;
        let mut prefs = WizardPreferences::default();
        let mut tint = false;
        let mut folders = Vec::new();
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                let _ = show_modal(
                    ui.ctx(),
                    &mut open,
                    &mut prefs,
                    &mut tint,
                    &mut folders,
                    false,
                );
            },
        );
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                events: vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: Some(egui::Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                let _ = show_modal(
                    ui.ctx(),
                    &mut open,
                    &mut prefs,
                    &mut tint,
                    &mut folders,
                    false,
                );
            },
        );
        assert!(!open);
    }

    #[test]
    fn phase4_controls_and_hook_validation_render_in_both_themes() {
        for theme in THEMES {
            let shapes = paint(960.0, 720.0, theme, |ui| {
                let mut open = true;
                let mut prefs = WizardPreferences::default();
                let mut tint = false;
                let mut engine = SearchEngine::default();
                let mut folders = Vec::new();
                let mut parallel = 3usize;
                let mut pre = "powershell.exe\ncalc.exe".to_string();
                let mut post = "powershell.exe -File after.ps1".to_string();
                let mut flash = true;
                let mut chime = true;
                let _ = show(
                    ui.ctx(),
                    &mut open,
                    &mut prefs,
                    &mut tint,
                    &mut engine,
                    &mut folders,
                    false,
                    &mut parallel,
                    &mut pre,
                    &mut post,
                    &mut flash,
                    &mut chime,
                    theme,
                );
            });
            let labels: Vec<String> = texts(&shapes).into_iter().map(|(text, _)| text).collect();
            for expected in [
                "Uninstall execution",
                "Parallel non-MSI uninstallers",
                "MSI installers always run one at a time.",
                "Uninstall hooks",
                "Pre-uninstall command",
                "Post-uninstall command",
                "Completion alerts",
                "Flash taskbar when finished",
                "Play completion chime",
            ] {
                assert!(
                    labels.iter().any(|label| label == expected),
                    "{theme:?}: missing {expected:?}"
                );
            }
            assert!(
                labels
                    .iter()
                    .any(|label| label.contains("Pre-uninstall command:")),
                "{theme:?}: invalid pre-hook must show inline warning"
            );
            assert!(clipped_text(&shapes).is_empty());
        }
    }

    #[test]
    fn web_search_engine_dropdown_renders_in_both_themes_and_modal_fits_640x400() {
        for theme in THEMES {
            let shapes = paint(960.0, 720.0, theme, |ui| {
                let mut open = true;
                let mut prefs = WizardPreferences::default();
                let mut tint = false;
                let mut folders = Vec::new();
                let _ = show_modal(
                    ui.ctx(),
                    &mut open,
                    &mut prefs,
                    &mut tint,
                    &mut folders,
                    false,
                );
            });
            let labels: Vec<String> = texts(&shapes).into_iter().map(|(text, _)| text).collect();
            assert!(
                labels.iter().any(|label| label == "Web search engine"),
                "{theme:?}: missing Web search engine label"
            );
            assert!(
                labels.iter().any(|label| label == "Default browser (auto)"),
                "{theme:?}: missing default engine selection: {labels:?}"
            );
            assert!(clipped_text(&shapes).is_empty());
        }

        let shapes = paint(640.0, 400.0, ThemeSetting::Light, |ui| {
            let mut open = true;
            let mut prefs = WizardPreferences::default();
            let mut tint = false;
            let mut folders = Vec::new();
            let _ = show_modal(
                ui.ctx(),
                &mut open,
                &mut prefs,
                &mut tint,
                &mut folders,
                false,
            );
        });
        let cards = rects_with_radius(&shapes, 8);
        assert!(!cards.is_empty());
        assert!(cards.iter().all(|rect| rect.width() <= 640.0));
        let bounds = shapes
            .iter()
            .map(|clipped| clipped.shape.visual_bounding_rect())
            .fold(egui::Rect::NOTHING, |acc, rect| acc.union(rect));
        assert!(
            bounds.right() <= 640.5,
            "settings modal overflowed 640x400: {bounds:?}"
        );
    }

    #[test]
    fn invalid_hook_draft_is_never_committed_or_persisted_on_close() {
        use crate::test_support::texts;
        use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect};

        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 720.0));
        let invalid = r"C:\rbu-missing-hook-program\tool.exe";
        let initial_pre = "powershell.exe -File before.ps1".to_string();
        let initial_post = "powershell.exe -File after.ps1".to_string();

        for target in ["pre", "post"] {
            let ctx = Context::default();
            crate::theme::install_fonts(&ctx);
            let mut applied_theme = None;
            let mut applied_dark = None;
            crate::theme::apply(
                &ctx,
                ThemeSetting::Light,
                &mut applied_theme,
                &mut applied_dark,
            );
            ctx.all_styles_mut(|style| style.animation_time = 0.0);

            let mut open = true;
            let mut prefs = WizardPreferences::default();
            let mut tint = false;
            let mut engine = SearchEngine::default();
            let mut folders = Vec::new();
            let mut parallel = 1usize;
            let mut pre = initial_pre.clone();
            let mut post = initial_post.clone();
            let mut flash = true;
            let mut chime = false;

            let mut run = |ctx: &Context,
                           events: Vec<Event>|
             -> (egui::FullOutput, SettingsModalOutput, bool) {
                let mut output = SettingsModalOutput::default();
                let full = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(rect),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        output = show(
                            ui.ctx(),
                            &mut open,
                            &mut prefs,
                            &mut tint,
                            &mut engine,
                            &mut folders,
                            false,
                            &mut parallel,
                            &mut pre,
                            &mut post,
                            &mut flash,
                            &mut chime,
                            ThemeSetting::Light,
                        );
                    },
                );
                (full, output, open)
            };
            let pointer = |pressed: bool, pos: Pos2| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            let key = |key: Key, modifiers: Modifiers| Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            };

            for _ in 0..4 {
                let _ = run(&ctx, vec![]);
            }
            let (first, _, _) = run(&ctx, vec![]);
            let target_text = if target == "pre" {
                &initial_pre
            } else {
                &initial_post
            };
            let painted_texts = texts(&first.shapes);
            let field_pos = painted_texts
                .iter()
                .find(|(text, _)| text == target_text)
                .map(|(_, rect)| rect.center())
                .unwrap_or_else(|| {
                    panic!(
                        "{target}: hook text field was not painted: {:?}",
                        painted_texts
                            .iter()
                            .map(|(text, _)| text.as_str())
                            .collect::<Vec<_>>()
                    )
                });

            let _ = run(&ctx, vec![Event::PointerMoved(field_pos)]);
            let _ = run(&ctx, vec![pointer(true, field_pos)]);
            let _ = run(&ctx, vec![pointer(false, field_pos)]);
            let _ = run(&ctx, vec![]);
            let _ = run(&ctx, vec![key(Key::A, Modifiers::COMMAND)]);
            let _ = run(&ctx, vec![]);
            let _ = run(&ctx, vec![Event::Paste(invalid.to_string())]);
            let _ = run(&ctx, vec![]);
            let (invalid_frame, invalid_output, still_open) = run(&ctx, vec![]);
            let labels: Vec<String> = texts(&invalid_frame.shapes)
                .into_iter()
                .map(|(text, _)| text)
                .collect();
            let prefix = if target == "pre" {
                "Pre-uninstall command:"
            } else {
                "Post-uninstall command:"
            };
            assert!(
                labels.iter().any(|label| label.starts_with(prefix)),
                "{target}: invalid hook must show inline validation feedback: {labels:?}"
            );
            assert!(
                !invalid_output.dirty,
                "{target}: an invalid hook draft must not mark settings dirty"
            );
            assert!(
                still_open,
                "{target}: invalid draft must keep Settings open"
            );
            assert_eq!(invalid_output.pre_uninstall_command, initial_pre);
            assert_eq!(invalid_output.post_uninstall_command, initial_post);

            // Done is disabled while invalid: clicking it must leave the modal open.
            let done_pos = texts(&invalid_frame.shapes)
                .into_iter()
                .find(|(text, _)| text == "Done")
                .map(|(_, rect)| rect.center())
                .expect("Done button painted");
            let _ = run(&ctx, vec![Event::PointerMoved(done_pos)]);
            let _ = run(&ctx, vec![pointer(true, done_pos)]);
            let _ = run(&ctx, vec![pointer(false, done_pos)]);
            let (_, _, open_after_done) = run(&ctx, vec![]);
            assert!(
                open_after_done,
                "{target}: Done must be disabled while the hook draft is invalid"
            );

            // Escape still dismisses, reverting the invalid draft to the saved hook.
            let (_, _, open_after_escape) = run(&ctx, vec![key(Key::Escape, Modifiers::NONE)]);
            assert!(
                !open_after_escape,
                "{target}: Escape must close Settings with an invalid draft"
            );
            let _ = run(&ctx, vec![]);
            drop(run);

            assert_eq!(pre, initial_pre, "{target}: invalid pre hook leaked");
            assert_eq!(post, initial_post, "{target}: invalid post hook leaked");
            assert!(rbu_core::validate_hook(Some(&pre), &rbu_core::RealFileSystem).is_ok());
            assert!(rbu_core::validate_hook(Some(&post), &rbu_core::RealFileSystem).is_ok());
        }
    }

    #[test]
    fn unclosed_hook_quote_drafts_show_inline_error_disable_done_and_never_persist() {
        use crate::test_support::texts;
        use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect};

        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 720.0));
        let initial_pre = "powershell.exe -File before.ps1".to_string();
        let initial_post = "powershell.exe -File after.ps1".to_string();
        let pointer = |pressed: bool, pos: Pos2| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };

        for invalid in [r#""foo"#, r#"'foo"#, r#"""#, r#"C:\tools\hook.exe "arg"#] {
            let ctx = Context::default();
            crate::theme::install_fonts(&ctx);
            let mut applied_theme = None;
            let mut applied_dark = None;
            crate::theme::apply(
                &ctx,
                ThemeSetting::Light,
                &mut applied_theme,
                &mut applied_dark,
            );
            ctx.all_styles_mut(|style| style.animation_time = 0.0);
            ctx.data_mut(|data| {
                data.insert_temp(
                    Id::new(SETTINGS_MODAL_ID).with("pre-hook-draft"),
                    invalid.to_string(),
                );
            });

            let mut open = true;
            let mut prefs = WizardPreferences::default();
            let mut tint = false;
            let mut engine = SearchEngine::default();
            let mut folders = Vec::new();
            let mut parallel = 1usize;
            let mut pre = initial_pre.clone();
            let mut post = initial_post.clone();
            let mut flash = true;
            let mut chime = false;
            let mut run = |ctx: &Context,
                           events: Vec<Event>|
             -> (egui::FullOutput, SettingsModalOutput, bool) {
                let mut output = SettingsModalOutput::default();
                let full = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(rect),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        output = show(
                            ui.ctx(),
                            &mut open,
                            &mut prefs,
                            &mut tint,
                            &mut engine,
                            &mut folders,
                            false,
                            &mut parallel,
                            &mut pre,
                            &mut post,
                            &mut flash,
                            &mut chime,
                            ThemeSetting::Light,
                        );
                    },
                );
                (full, output, open)
            };
            for _ in 0..4 {
                let _ = run(&ctx, vec![]);
            }
            let (invalid_frame, invalid_output, still_open) = run(&ctx, vec![]);
            let labels: Vec<String> = texts(&invalid_frame.shapes)
                .into_iter()
                .map(|(text, _)| text)
                .collect();
            assert!(
                labels.iter().any(|label| {
                    label.starts_with("Pre-uninstall command:")
                        && label.contains("unclosed quote in hook command")
                }),
                "{invalid:?}: missing explicit unclosed-quote inline error: {labels:?}"
            );
            assert!(
                still_open,
                "{invalid:?}: invalid draft must keep Settings open"
            );
            assert!(
                !invalid_output.dirty,
                "{invalid:?}: invalid draft must not mark settings dirty"
            );
            assert_eq!(invalid_output.pre_uninstall_command, initial_pre);
            assert_eq!(invalid_output.post_uninstall_command, initial_post);

            let done_pos = texts(&invalid_frame.shapes)
                .into_iter()
                .find(|(text, _)| text == "Done")
                .map(|(_, rect)| rect.center())
                .expect("Done button painted");
            let _ = run(&ctx, vec![Event::PointerMoved(done_pos)]);
            let _ = run(&ctx, vec![pointer(true, done_pos)]);
            let _ = run(&ctx, vec![pointer(false, done_pos)]);
            let (_, _, open_after_done) = run(&ctx, vec![]);
            assert!(
                open_after_done,
                "{invalid:?}: Done must stay disabled for an unclosed quote"
            );

            let (_, _, open_after_escape) = run(
                &ctx,
                vec![Event::Key {
                    key: Key::Escape,
                    physical_key: Some(Key::Escape),
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            assert!(
                !open_after_escape,
                "{invalid:?}: Escape must close Settings"
            );
            let _ = run(&ctx, vec![]);
            drop(run);
            assert_eq!(pre, initial_pre, "{invalid:?}: invalid pre hook leaked");
            assert_eq!(post, initial_post, "{invalid:?}: invalid post hook leaked");
            assert!(rbu_core::validate_hook(Some(&pre), &rbu_core::RealFileSystem).is_ok());
            assert!(rbu_core::validate_hook(Some(&post), &rbu_core::RealFileSystem).is_ok());
        }
    }

    #[test]
    fn quoted_hook_path_with_spaces_is_valid_and_commits_on_done() {
        use crate::test_support::texts;
        use egui::{Event, PointerButton, Pos2, RawInput, Rect};

        let dir = tempfile::tempdir().unwrap();
        let program_dir = dir.path().join("Program Files");
        std::fs::create_dir_all(&program_dir).unwrap();
        let program = program_dir.join("tool.exe");
        std::fs::write(&program, b"MZ").unwrap();
        let command = format!("\"{}\" --flag", program.display());
        assert!(rbu_core::validate_hook(Some(&command), &rbu_core::RealFileSystem).is_ok());

        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(960.0, 720.0));
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx);
        let mut applied_theme = None;
        let mut applied_dark = None;
        crate::theme::apply(
            &ctx,
            ThemeSetting::Light,
            &mut applied_theme,
            &mut applied_dark,
        );
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        ctx.data_mut(|data| {
            data.insert_temp(
                Id::new(SETTINGS_MODAL_ID).with("pre-hook-draft"),
                command.clone(),
            );
        });

        let mut open = true;
        let mut prefs = WizardPreferences::default();
        let mut tint = false;
        let mut engine = SearchEngine::default();
        let mut folders = Vec::new();
        let mut parallel = 1usize;
        let mut pre = "powershell.exe -File before.ps1".to_string();
        let mut post = String::new();
        let mut flash = true;
        let mut chime = false;
        let mut run =
            |ctx: &Context, events: Vec<Event>| -> (egui::FullOutput, SettingsModalOutput, bool) {
                let mut output = SettingsModalOutput::default();
                let full = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(rect),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        output = show(
                            ui.ctx(),
                            &mut open,
                            &mut prefs,
                            &mut tint,
                            &mut engine,
                            &mut folders,
                            false,
                            &mut parallel,
                            &mut pre,
                            &mut post,
                            &mut flash,
                            &mut chime,
                            ThemeSetting::Light,
                        );
                    },
                );
                (full, output, open)
            };
        for _ in 0..4 {
            let _ = run(&ctx, vec![]);
        }
        let (frame, _, still_open) = run(&ctx, vec![]);
        assert!(still_open);
        let labels: Vec<String> = texts(&frame.shapes)
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert!(
            !labels
                .iter()
                .any(|label| label.contains("unclosed quote in hook command")),
            "valid quoted path must not report an unclosed quote: {labels:?}"
        );
        let done_pos = texts(&frame.shapes)
            .into_iter()
            .find(|(text, _)| text == "Done")
            .map(|(_, rect)| rect.center())
            .expect("Done button painted");
        let pointer = |pressed: bool, pos: Pos2| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let _ = run(&ctx, vec![Event::PointerMoved(done_pos)]);
        let _ = run(&ctx, vec![pointer(true, done_pos)]);
        let (_, release_output, open_after_release) = run(&ctx, vec![pointer(false, done_pos)]);
        let (_, _, open_after_followup) = run(&ctx, vec![]);
        drop(run);
        assert!(
            !open_after_release || !open_after_followup,
            "Done must close Settings for a valid quoted hook path"
        );
        assert!(release_output.dirty || pre == command);
        assert_eq!(pre, command);
        assert_eq!(post, String::new());
        assert!(rbu_core::validate_hook(Some(&pre), &rbu_core::RealFileSystem).is_ok());
    }
}
