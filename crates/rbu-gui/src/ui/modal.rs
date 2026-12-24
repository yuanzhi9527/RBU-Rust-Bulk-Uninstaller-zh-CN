//! Shared modal chrome: surface frame, black scrim, viewport-clamped width,
//! 16px semibold title row, and a pinned footer above an opaque hairline.

use egui::{
    Align, Color32, Context, CornerRadius, Frame, Id, Key, Layout, Margin, Modifiers, Stroke, Ui,
};

use crate::theme;
use crate::ui::hairline;

/// Smallest content width a modal keeps on wide-enough viewports. Below this
/// the viewport budget (`width - 96`) wins instead, so a narrow window never
/// overflows just to honour the floor.
const MIN_MODAL_WIDTH: f32 = 280.0;
/// Breathing room taken off the viewport width before clamping (48px/side).
const VIEWPORT_MARGIN: f32 = 96.0;

/// Clamp `desired_width` so the modal plus its scrim margins fit the viewport.
fn clamped_width(ctx: &Context, desired_width: f32) -> f32 {
    let available = (ctx.content_rect().width() - VIEWPORT_MARGIN).max(0.0);
    let floor = MIN_MODAL_WIDTH.min(available);
    desired_width.clamp(floor, available)
}

/// Show a modal with the shared chrome. `header_extra` paints right-aligned in
/// the title row (e.g. a spinner); `body` paints below the title. Returns
/// `true` when egui asks to close (Esc / backdrop), leaving the caller's own
/// busy guards to decide whether closing is actually allowed this frame.
pub fn show(
    ctx: &Context,
    id: Id,
    title: &str,
    desired_width: f32,
    header_extra: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui),
) -> bool {
    show_response(ctx, id, title, desired_width, header_extra, body).should_close()
}

/// Keyboard result from a modal frame. `confirm` is true for a plain Enter
/// that should trigger the primary non-destructive action; `close_requested`
/// carries egui's Esc/backdrop signal for the caller's busy guard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModalKeys {
    pub confirm: bool,
    pub close_requested: bool,
}

/// Like [`show`], but also applies the shared Enter policy. Callers own the
/// busy guard for `close_requested` and any action-specific precondition for
/// `confirm`.
#[allow(clippy::too_many_arguments)]
pub fn show_with_keys(
    ctx: &Context,
    id: Id,
    title: &str,
    desired_width: f32,
    allow_enter: bool,
    destructive: bool,
    header_extra: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui),
) -> ModalKeys {
    let enter = primary_enter(ctx, id, allow_enter, destructive);
    let modal = show_response(ctx, id, title, desired_width, header_extra, body);
    ModalKeys {
        confirm: enter && modal.is_top_modal,
        close_requested: modal.should_close(),
    }
}

/// Consume plain Enter before a modal body paints. For destructive modals
/// this deliberately returns `false` even though it consumes the key, so a
/// focused danger button cannot be activated by Enter.
pub fn primary_enter(ctx: &Context, id: Id, allow_enter: bool, destructive: bool) -> bool {
    let expected = egui::Modal::default_area(id).layer();
    let top_candidate = ctx.memory(|memory| {
        memory
            .top_modal_layer()
            .is_none_or(|layer| layer == expected)
    });
    if !top_candidate || ctx.text_edit_focused() || egui::Popup::is_any_open(ctx) {
        return false;
    }
    let pressed = ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
    pressed && allow_enter && !destructive
}

fn show_response(
    ctx: &Context,
    id: Id,
    title: &str,
    desired_width: f32,
    header_extra: impl FnOnce(&mut Ui),
    body: impl FnOnce(&mut Ui),
) -> egui::ModalResponse<()> {
    let tokens = *theme::tokens_for(ctx.style_of(ctx.theme()).visuals.dark_mode);
    let frame = Frame::new()
        .fill(tokens.surface)
        .stroke(Stroke::new(1.0, tokens.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(16));
    let width = clamped_width(ctx, desired_width);

    egui::Modal::new(id)
        .frame(frame)
        .backdrop_color(Color32::from_black_alpha(128))
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.label(theme::semibold(title, 16.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    header_extra(ui);
                });
            });
            body(ui);
        })
}

/// Pinned footer: opaque `tokens.divider` hairline, then `buttons`.
/// Never `ui.separator()` — that stroke is translucent in both themes.
pub fn footer(ui: &mut Ui, buttons: impl FnOnce(&mut Ui)) {
    let tokens = *theme::tokens(ui);
    ui.add_space(10.0);
    hairline(ui, tokens.divider);
    ui.add_space(8.0);
    buttons(ui);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::settings::ThemeSetting;
    use crate::test_support::{
        clipped_text, hairline_rects, is_opaque, paint, rects_with_radius, texts, THEMES,
    };

    fn paint_modal(
        theme_setting: ThemeSetting,
        viewport_width: f32,
    ) -> Vec<egui::epaint::ClippedShape> {
        paint(viewport_width, 700.0, theme_setting, |ui| {
            let _ = show(
                ui.ctx(),
                Id::new("rbu-test-modal"),
                "Modal title",
                640.0,
                |ui| {
                    ui.spinner();
                },
                |ui| {
                    ui.label("Body copy");
                    footer(ui, |ui| {
                        ui.label("Footer action");
                    });
                },
            );
        })
    }

    fn has_backdrop(shapes: &[egui::epaint::ClippedShape]) -> bool {
        shapes.iter().any(|clipped| {
            matches!(
                &clipped.shape,
                egui::Shape::Rect(rect)
                    if rect.fill == Color32::from_black_alpha(128)
            )
        })
    }

    /// Scrim, 16px title, opaque divider footer hairline, and body/footer
    /// content all paint in both themes.
    #[test]
    fn modal_chrome_paints_in_both_themes() {
        for theme_setting in THEMES {
            let dark = theme_setting == ThemeSetting::Dark;
            let tokens = theme::tokens_for(dark);
            let shapes = paint_modal(theme_setting, 900.0);

            assert!(
                has_backdrop(&shapes),
                "{theme_setting:?}: no black-alpha-128 backdrop"
            );

            let cards = rects_with_radius(&shapes, 8);
            assert!(
                cards.iter().any(|rect| (rect.width() - 672.0).abs() <= 2.0),
                "{theme_setting:?}: no 640px radius-8 modal card, got {cards:?}"
            );

            let title = texts(&shapes)
                .into_iter()
                .find(|(text, _)| text == "Modal title")
                .expect("modal title painted");
            assert!(
                title.1.height() > 16.0,
                "{theme_setting:?}: the title is not 16px, {:.1}px tall",
                title.1.height()
            );

            for label in ["Body copy", "Footer action"] {
                assert!(
                    texts(&shapes).iter().any(|(text, _)| text == label),
                    "{theme_setting:?}: {label:?} is not painted"
                );
            }

            let hairlines = hairline_rects(&shapes);
            assert!(
                hairlines
                    .iter()
                    .any(|(_, color)| *color == tokens.divider && is_opaque(*color)),
                "{theme_setting:?}: no opaque tokens.divider footer hairline, got {hairlines:?}"
            );

            assert!(
                clipped_text(&shapes).is_empty(),
                "{theme_setting:?}: clipped text in the modal: {:?}",
                clipped_text(&shapes)
            );
        }
    }

    /// On a 500px viewport the 640px desired width clamps to the 404px budget
    /// (card = 404 + 32 frame margin), instead of overflowing.
    #[test]
    fn modal_width_clamps_to_a_narrow_viewport() {
        for theme_setting in THEMES {
            let shapes = paint_modal(theme_setting, 500.0);
            let cards = rects_with_radius(&shapes, 8);
            assert!(
                cards.iter().any(|rect| (rect.width() - 436.0).abs() <= 2.0),
                "{theme_setting:?}: no viewport-clamped modal card, got {cards:?}"
            );
            assert!(
                cards.iter().all(|rect| rect.width() <= 500.0),
                "{theme_setting:?}: modal card overflows the viewport: {cards:?}"
            );
            assert!(
                clipped_text(&shapes).is_empty(),
                "{theme_setting:?}: clipped text at narrow width: {:?}",
                clipped_text(&shapes)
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
        events: Vec<egui::Event>,
        allow_enter: bool,
        destructive: bool,
        focus_button: bool,
    ) -> (ModalKeys, bool) {
        let mut keys = ModalKeys::default();
        let mut clicked = false;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 700.0),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            keys = show_with_keys(
                ui.ctx(),
                Id::new("rbu-test-key-modal"),
                "Keyboard modal",
                400.0,
                allow_enter,
                destructive,
                |_| {},
                |ui| {
                    let response = ui.add(egui::Button::new("Confirm"));
                    if focus_button {
                        response.request_focus();
                    }
                    clicked = response.clicked();
                    footer(ui, |ui| {
                        ui.label("Footer");
                    });
                },
            );
        });
        (keys, clicked)
    }

    fn enter_event() -> Vec<egui::Event> {
        vec![egui::Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]
    }

    #[test]
    fn plain_enter_confirms_once_without_clicking_a_focused_button() {
        let ctx = key_context();
        let _ = key_frame(&ctx, Vec::new(), true, false, true);
        let (keys, clicked) = key_frame(&ctx, enter_event(), true, false, true);
        assert!(
            keys.confirm,
            "plain Enter must confirm a non-destructive modal"
        );
        assert!(!clicked, "the focused button must not fire a second time");
    }

    #[test]
    fn destructive_modal_consumes_enter_before_a_focused_danger_button() {
        let ctx = key_context();
        let _ = key_frame(&ctx, Vec::new(), true, true, true);
        let (keys, clicked) = key_frame(&ctx, enter_event(), true, true, true);
        assert!(!keys.confirm, "destructive modals never confirm on Enter");
        assert!(
            !clicked,
            "a focused danger button must not activate on Enter"
        );
    }

    #[test]
    fn escape_requests_close_through_the_shared_helper() {
        let ctx = key_context();
        let _ = key_frame(&ctx, Vec::new(), false, false, false);
        let (keys, clicked) = key_frame(
            &ctx,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            false,
            false,
            false,
        );
        assert!(keys.close_requested, "Escape must request dismissal");
        assert!(!clicked);
    }
}
