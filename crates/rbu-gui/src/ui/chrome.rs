use egui::viewport::ResizeDirection;
use egui::{
    Color32, CursorIcon, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2,
    ViewportCommand, WidgetInfo, WidgetType,
};

use crate::theme;

pub const BAR_HEIGHT: f32 = 42.0;
pub const BUTTON_WIDTH: f32 = 46.0;
const RESIZE_EDGE: f32 = 5.0;
const CLOSE_HOVER: Color32 = Color32::from_rgb(196, 43, 28);
const CLOSE_PRESSED: Color32 = Color32::from_rgb(172, 30, 18);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Minimize,
    ToggleMaximize,
    Close,
}

#[derive(Clone, Copy)]
enum Glyph {
    Minimize,
    Maximize,
    Restore,
    Close,
}

pub fn window_controls(ui: &mut Ui, maximized: bool) -> Option<WindowAction> {
    let mut action = None;
    let spacing = ui.spacing().item_spacing;
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    // Added right-to-left: close ends up at the far right, then maximize, then minimize.
    if window_button(ui, Glyph::Close, "关闭窗口", true).clicked() {
        action = Some(WindowAction::Close);
    }
    let (glyph, label) = if maximized {
        (Glyph::Restore, "还原窗口")
    } else {
        (Glyph::Maximize, "最大化窗口")
    };
    if window_button(ui, glyph, label, false).clicked() {
        action = Some(WindowAction::ToggleMaximize);
    }
    if window_button(ui, Glyph::Minimize, "最小化窗口", false).clicked() {
        action = Some(WindowAction::Minimize);
    }
    ui.spacing_mut().item_spacing = spacing;
    action
}

fn window_button(ui: &mut Ui, glyph: Glyph, label: &str, close: bool) -> Response {
    let tokens = *theme::tokens(ui);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(BUTTON_WIDTH, BAR_HEIGHT), Sense::click());
    let hovered = response.hovered();
    let pressed = response.is_pointer_button_down_on();
    let background = if close && hovered {
        if pressed {
            CLOSE_PRESSED
        } else {
            CLOSE_HOVER
        }
    } else if pressed {
        tokens.pressed
    } else if hovered {
        tokens.hover
    } else {
        Color32::TRANSPARENT
    };
    if background != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, 0.0, background);
    }

    let color = if close && hovered {
        Color32::WHITE
    } else {
        tokens.text
    };
    let stroke = Stroke::new(1.0, color);
    let center = rect.center();
    let painter = ui.painter();
    let square = Rect::from_center_size(center, Vec2::splat(10.0));
    match glyph {
        Glyph::Minimize => {
            let y = center.y + 4.0;
            painter.line_segment(
                [Pos2::new(center.x - 5.0, y), Pos2::new(center.x + 5.0, y)],
                stroke,
            );
        }
        Glyph::Maximize => {
            painter.rect_stroke(square, 0.0, stroke, StrokeKind::Inside);
        }
        Glyph::Restore => {
            let back =
                Rect::from_min_size(Pos2::new(square.left(), square.top()), Vec2::new(8.0, 8.0));
            let front = Rect::from_min_size(
                Pos2::new(square.left() + 3.0, square.top() + 3.0),
                Vec2::new(7.0, 7.0),
            );
            painter.rect_stroke(back, 0.0, stroke, StrokeKind::Inside);
            let fill = if background == Color32::TRANSPARENT {
                tokens.canvas
            } else {
                background
            };
            painter.rect_filled(front, 0.0, fill);
            painter.rect_stroke(front, 0.0, stroke, StrokeKind::Inside);
        }
        Glyph::Close => {
            let d = 4.0;
            painter.line_segment(
                [
                    Pos2::new(center.x - d, center.y - d),
                    Pos2::new(center.x + d, center.y + d),
                ],
                Stroke::new(1.1, color),
            );
            painter.line_segment(
                [
                    Pos2::new(center.x + d, center.y - d),
                    Pos2::new(center.x - d, center.y + d),
                ],
                Stroke::new(1.1, color),
            );
        }
    }

    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(2.0),
            0.0,
            Stroke::new(1.5, tokens.focus),
            StrokeKind::Inside,
        );
    }

    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    response.on_hover_text(label)
}

pub fn resize_edges(ctx: &egui::Context) {
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let rect = ctx.content_rect();
    // Keep the titlebar controls clickable instead of turning them into a resize zone.
    if pos.y <= rect.top() + BAR_HEIGHT && pos.x >= rect.right() - BUTTON_WIDTH * 3.0 {
        return;
    }
    let Some(direction) = resize_direction(rect, pos, RESIZE_EDGE) else {
        return;
    };
    let cursor = match direction {
        ResizeDirection::West | ResizeDirection::East => CursorIcon::ResizeHorizontal,
        ResizeDirection::South => CursorIcon::ResizeVertical,
        ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
        ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
        _ => CursorIcon::Default,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

pub fn resize_direction(rect: Rect, pos: Pos2, edge: f32) -> Option<ResizeDirection> {
    if !rect.contains(pos) {
        return None;
    }
    let left = pos.x - rect.left() <= edge;
    let right = rect.right() - pos.x <= edge;
    let bottom = rect.bottom() - pos.y <= edge;
    if left && right {
        return None;
    }
    // The top edge is part of the titlebar, so it starts a drag instead of a resize.
    if bottom {
        return match (left, right) {
            (true, false) => Some(ResizeDirection::SouthWest),
            (false, true) => Some(ResizeDirection::SouthEast),
            _ => Some(ResizeDirection::South),
        };
    }
    if left {
        Some(ResizeDirection::West)
    } else if right {
        Some(ResizeDirection::East)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))
    }

    #[test]
    fn maps_side_and_bottom_edges() {
        assert_eq!(
            resize_direction(rect(), Pos2::new(2.0, 300.0), RESIZE_EDGE),
            Some(ResizeDirection::West)
        );
        assert_eq!(
            resize_direction(rect(), Pos2::new(798.0, 300.0), RESIZE_EDGE),
            Some(ResizeDirection::East)
        );
        assert_eq!(
            resize_direction(rect(), Pos2::new(400.0, 598.0), RESIZE_EDGE),
            Some(ResizeDirection::South)
        );
    }

    #[test]
    fn maps_bottom_corners() {
        assert_eq!(
            resize_direction(rect(), Pos2::new(2.0, 598.0), RESIZE_EDGE),
            Some(ResizeDirection::SouthWest)
        );
        assert_eq!(
            resize_direction(rect(), Pos2::new(798.0, 598.0), RESIZE_EDGE),
            Some(ResizeDirection::SouthEast)
        );
    }

    #[test]
    fn excludes_center_and_top_edge() {
        assert_eq!(
            resize_direction(rect(), Pos2::new(400.0, 300.0), RESIZE_EDGE),
            None
        );
        assert_eq!(
            resize_direction(rect(), Pos2::new(400.0, 1.0), RESIZE_EDGE),
            None
        );
        assert_eq!(
            resize_direction(rect(), Pos2::new(901.0, 300.0), RESIZE_EDGE),
            None
        );
    }
}
