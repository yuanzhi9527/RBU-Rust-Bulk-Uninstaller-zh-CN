//! Target Window crosshair overlay and drag-and-drop hint.
//!
//! The overlay is non-interactable: it never steals clicks or keyboard focus
//! from the workspace. Capture itself happens on the worker via
//! `GuiCommand::ResolveWindowTarget`; this module only paints state.

use egui::{
    Align2, Area, Color32, Context, CornerRadius, Frame, Id, Margin, Order, RichText, Stroke,
};

use crate::theme;

/// Animation ID for the optional 100 ms overlay fade.
pub const TARGET_OVERLAY_ANIM_ID: &str = "rbu.target.overlay";
const TARGET_FADE_SECONDS: f32 = 0.10;

fn alpha(color: Color32, factor: f32) -> Color32 {
    color.gamma_multiply(factor.clamp(0.0, 1.0))
}

fn hint(ui: &mut egui::Ui, text: &str, accent: bool, opacity: f32) {
    let tokens = *theme::tokens(ui);
    let fill = alpha(tokens.raised, opacity);
    let stroke = alpha(
        if accent {
            tokens.accent
        } else {
            tokens.border_strong
        },
        opacity,
    );
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.5).color(alpha(
                if accent {
                    tokens.accent_text
                } else {
                    tokens.text
                },
                opacity,
            )));
        });
}

/// Paints the crosshair/drop hints above the workspace. `drop_hover` is true
/// while files are dragged over the RBU window.
pub fn show(ctx: &Context, target_armed: bool, drop_hover: bool) {
    if target_armed {
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let opacity = ctx.animate_bool_with_time(
        Id::new(TARGET_OVERLAY_ANIM_ID),
        target_armed || drop_hover,
        TARGET_FADE_SECONDS,
    );
    if opacity > 0.001 && opacity < 0.999 {
        ctx.request_repaint();
    }
    if opacity <= 0.001 {
        return;
    }
    let text = if target_armed {
        "将鼠标移到窗口上并按空格键捕获 · 按 Esc 取消"
    } else {
        "拖放 .lnk 快捷方式或应用文件夹以查找其应用"
    };
    Area::new(Id::new("rbu-target-picker-overlay"))
        .order(Order::Foreground)
        .interactable(false)
        .anchor(Align2::CENTER_TOP, [0.0, 68.0])
        .show(ctx, |ui| {
            hint(ui, text, target_armed, opacity);
        });
}

#[cfg(test)]
mod tests {
    use super::show;
    use egui::{Context, RawInput};
    use std::time::Duration;

    #[test]
    fn overlay_stops_requesting_repaints_once_disarmed_and_faded_out() {
        let ctx = Context::default();
        let mut time = 0.0_f64;
        let mut run = |armed: bool| {
            let input = RawInput {
                time: Some(time),
                ..Default::default()
            };
            time += 0.05;
            ctx.run_ui(input, |_| show(&ctx, armed, false))
        };
        let _ = run(true);
        let _ = run(true);
        let mut last = run(false);
        for _ in 0..10 {
            last = run(false);
        }
        let repaint_delay = last
            .viewport_output
            .values()
            .map(|viewport| viewport.repaint_delay)
            .min()
            .unwrap_or(Duration::MAX);
        assert_eq!(
            repaint_delay,
            Duration::MAX,
            "a disarmed, fully faded overlay must not keep waking the UI"
        );
    }
}
