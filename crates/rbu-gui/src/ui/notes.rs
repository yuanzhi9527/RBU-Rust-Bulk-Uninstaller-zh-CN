use std::collections::BTreeSet;

use egui::{Align, Context, Key, Layout, TextEdit};

use crate::state::filters::AppTag;
use crate::theme;
use crate::ui::{chip_toned, ghost_button, modal, primary_button, section_title, tag_tone};

pub struct NoteEditor {
    pub app_id: String,
    pub app_name: String,
    pub text: String,
    pub tags: BTreeSet<AppTag>,
    pub focus_pending: bool,
}

/// Returns `(app_id, note, tags)` when the user saves.
pub fn show(
    ctx: &Context,
    editor: &mut Option<NoteEditor>,
) -> Option<(String, String, BTreeSet<AppTag>)> {
    let edit = editor.as_mut()?;
    let dark = ctx.style_of(ctx.theme()).visuals.dark_mode;
    let tokens = *theme::tokens_for(dark);

    let mut save = None;
    let mut cancel = false;
    let keys = modal::show_with_keys(
        ctx,
        egui::Id::new("rbu-note-modal"),
        "自定义备注",
        460.0,
        true,
        false,
        |_| {},
        |ui| {
            ui.label(
                egui::RichText::new(&edit.app_name)
                    .size(12.0)
                    .color(tokens.text_muted),
            );
            ui.add_space(10.0);
            section_title(ui, "备注");
            ui.add_space(4.0);
            let response = ui.add(
                TextEdit::multiline(&mut edit.text)
                    .desired_rows(6)
                    .desired_width(ui.available_width())
                    .hint_text("备注按稳定的应用 ID 存储，重新扫描后仍保留"),
            );
            if edit.focus_pending {
                response.request_focus();
                edit.focus_pending = false;
            }
            ui.add_space(10.0);
            section_title(ui, "安全性 / 臃肿软件标签");
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "仅本地的标签，随此应用存储；供侧边栏筛选使用。",
                )
                .size(11.0)
                .color(tokens.text_muted),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for tag in AppTag::ALL {
                    let active = edit.tags.contains(&tag);
                    let chip = chip_toned(
                        ui,
                        active,
                        tag_tone(tag),
                        tag.label(),
                        "本地标签随此应用的备注一起保存",
                    );
                    if chip.clicked() {
                        if active {
                            edit.tags.remove(&tag);
                        } else {
                            edit.tags.insert(tag);
                        }
                    }
                }
            });
            if ui.input(|input| input.modifiers.command && input.key_pressed(Key::Enter)) {
                save = Some((edit.app_id.clone(), edit.text.clone(), edit.tags.clone()));
            }
            modal::footer(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, "保存").clicked() {
                        save = Some((edit.app_id.clone(), edit.text.clone(), edit.tags.clone()));
                    }
                    if ghost_button(ui, "取消").clicked() {
                        cancel = true;
                    }
                });
            });
        },
    );

    if keys.close_requested {
        cancel = true;
    }
    if keys.confirm {
        save = Some((edit.app_id.clone(), edit.text.clone(), edit.tags.clone()));
    }
    if save.is_some() || cancel {
        *editor = None;
    }
    save
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::settings::ThemeSetting;
    use crate::test_support::{
        clipped_text, hairline_rects, is_opaque, paint, rects_with_radius, texts, THEMES,
    };
    use crate::theme;

    #[test]
    fn note_modal_paints_chrome_in_both_themes() {
        for theme in THEMES {
            let mut editor = Some(NoteEditor {
                app_id: "app-1".to_string(),
                app_name: "Example App".to_string(),
                text: "hello".to_string(),
                tags: BTreeSet::new(),
                focus_pending: false,
            });
            let shapes = paint(700.0, 700.0, theme, |ui| {
                let _ = show(ui.ctx(), &mut editor);
            });
            let tokens = theme::tokens_for(theme == ThemeSetting::Dark);
            assert!(editor.is_some(), "painting must not dismiss the editor");
            assert!(
                shapes.iter().any(|shape| matches!(
                    &shape.shape,
                    egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_black_alpha(128)
                )),
                "note modal must paint the dim backdrop"
            );
            let cards = rects_with_radius(&shapes, 8);
            assert_eq!(cards.len(), 1, "expected one radius-8 note card: {cards:?}");
            assert!(
                (cards[0].width() - 492.0).abs() <= 2.0,
                "460px content + 32px padding = 492, got {}",
                cards[0].width()
            );
            let painted = texts(&shapes);
            for expected in [
                "Custom note",
                "Example App",
                "Note",
                "Safety / bloatware tags",
                "Safe",
                "Bloatware",
                "Caution",
                "Save",
                "Cancel",
            ] {
                assert!(
                    painted.iter().any(|(text, _)| text == expected),
                    "missing {expected:?} in {painted:?}"
                );
            }
            assert!(
                hairline_rects(&shapes)
                    .iter()
                    .any(|(_, fill)| *fill == tokens.divider && is_opaque(*fill)),
                "note footer must sit above an opaque divider hairline"
            );
            assert!(
                clipped_text(&shapes).is_empty(),
                "note modal text must not clip"
            );
        }
    }

    fn key_context() -> Context {
        let ctx = Context::default();
        theme::install_fonts(&ctx);
        let mut applied_theme = None;
        let mut applied_dark = None;
        theme::apply(
            &ctx,
            ThemeSetting::Light,
            &mut applied_theme,
            &mut applied_dark,
        );
        ctx
    }

    fn key_frame(
        ctx: &Context,
        editor: &mut Option<NoteEditor>,
        events: Vec<egui::Event>,
    ) -> Option<(String, String, BTreeSet<AppTag>)> {
        let mut result = None;
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 700.0),
            )),
            events,
            modifiers,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            result = show(ui.ctx(), editor);
        });
        result
    }

    fn key_event(key: Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }]
    }

    fn editor(focus_pending: bool) -> Option<NoteEditor> {
        Some(NoteEditor {
            app_id: "app-1".to_string(),
            app_name: "Example App".to_string(),
            text: "hello".to_string(),
            tags: BTreeSet::new(),
            focus_pending,
        })
    }

    #[test]
    fn plain_enter_saves_only_when_the_editor_does_not_hold_the_keyboard() {
        let ctx = key_context();
        let mut idle = editor(false);
        let _ = key_frame(&ctx, &mut idle, Vec::new());
        let saved = key_frame(
            &ctx,
            &mut idle,
            key_event(Key::Enter, egui::Modifiers::NONE),
        );
        assert_eq!(
            saved,
            Some(("app-1".to_string(), "hello".to_string(), BTreeSet::new()))
        );
        assert!(idle.is_none());

        let ctx = key_context();
        let mut editing = editor(true);
        let _ = key_frame(&ctx, &mut editing, Vec::new());
        let saved = key_frame(
            &ctx,
            &mut editing,
            key_event(Key::Enter, egui::Modifiers::NONE),
        );
        assert!(saved.is_none(), "Enter must stay a newline while editing");
        assert!(editing.is_some());
    }

    #[test]
    fn ctrl_enter_still_saves_while_editing_and_escape_cancels() {
        let ctx = key_context();
        let mut editing = editor(true);
        let _ = key_frame(&ctx, &mut editing, Vec::new());
        let saved = key_frame(
            &ctx,
            &mut editing,
            key_event(Key::Enter, egui::Modifiers::COMMAND),
        );
        assert!(saved.is_some());
        assert!(editing.is_none());

        let ctx = key_context();
        let mut editing = editor(true);
        let _ = key_frame(&ctx, &mut editing, Vec::new());
        let saved = key_frame(
            &ctx,
            &mut editing,
            key_event(Key::Escape, egui::Modifiers::NONE),
        );
        assert!(saved.is_none());
        assert!(
            editing.is_none(),
            "Escape must cancel and discard the editor"
        );
    }
}
