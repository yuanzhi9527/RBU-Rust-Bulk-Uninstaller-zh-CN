//! Row focus and range math shared by the Applications, Hidden, and Startup
//! tables.
//!
//! Everything here is pure index arithmetic over the *visible* row order, so the
//! keyboard and Shift+Click rules can be tested without an `egui` context.

use std::ops::RangeInclusive;

use egui::Context;

/// Which rule a `Shift+Click` used, so the caller can report or log it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeSelection {
    /// The anchor was missing or filtered out; a single row was toggled instead.
    Single,
    /// A contiguous visible slice was selected.
    Range,
    /// The clicked row is not visible, so nothing changed.
    Ignored,
}

/// Whether the table may act on keys this frame.
///
/// Three gates: no modal/wizard/popup, and no widget owns the keyboard. A focused
/// search field or note editor must keep typing normally, so the text-edit check
/// comes first; `egui_wants_keyboard_input()` covers the rest (Tab-focused
/// controls). egui 0.35 renamed the older `wants_keyboard_input()` to this name.
pub fn table_keys_available(ctx: &Context, modal_open: bool) -> bool {
    !modal_open
        && !ctx.egui_wants_keyboard_input()
        && !ctx.text_edit_focused()
        && !ctx.any_popup_open()
}

/// Step the focused row by `delta` rows through `len` visible rows.
///
/// Stepping clamps at both ends instead of wrapping: `Down` on the last row keeps
/// the focus there so a repeated key never jumps to the top of a long list. With
/// no current row, `Down` starts at the first row and `Up` at the last.
pub fn step_row(current: Option<usize>, len: usize, delta: i32) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let Some(current) = current.filter(|index| *index < len) else {
        return Some(if delta < 0 { len - 1 } else { 0 });
    };
    if delta == 0 {
        return Some(current);
    }
    let target = (current as i64 + i64::from(delta)).clamp(0, len as i64 - 1);
    Some(target as usize)
}

/// The contiguous visible span between two rows, inclusive and never inverted.
///
/// Returns `None` when either row is outside the visible set, which is exactly
/// the case a filtered-out anchor produces.
pub fn range_bounds(
    anchor: Option<usize>,
    target: usize,
    len: usize,
) -> Option<RangeInclusive<usize>> {
    let anchor = anchor?;
    if anchor >= len || target >= len {
        return None;
    }
    Some(if anchor <= target {
        anchor..=target
    } else {
        target..=anchor
    })
}

/// Every visible row index between the anchor and the clicked row.
///
/// `None` means "无范围": the caller must fall back to a single-row toggle.
pub fn range_rows(
    anchor: Option<usize>,
    target: usize,
    len: usize,
) -> Option<RangeInclusive<usize>> {
    range_bounds(anchor, target, len)
}

#[cfg(test)]
mod tests {
    use super::{range_bounds, range_rows, step_row, table_keys_available};

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        ctx
    }

    fn run(ctx: &egui::Context, build: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640.0, 480.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, build)
    }

    #[test]
    fn table_shortcuts_are_available_on_a_quiet_context() {
        let ctx = context();
        run(&ctx, |ui| {
            let _ = ui.button("Rescan");
        });
        assert!(
            table_keys_available(&ctx, false),
            "nothing owns the keyboard, so the table may act"
        );
    }

    #[test]
    fn a_modal_always_blocks_table_shortcuts() {
        let ctx = context();
        run(&ctx, |ui| {
            let _ = ui.button("Rescan");
        });
        assert!(!table_keys_available(&ctx, true));
    }

    #[test]
    fn a_focused_text_field_owns_the_keyboard() {
        let ctx = context();
        let mut text = String::new();
        // Two passes: the first requests focus, the second paints it focused.
        for _ in 0..2 {
            run(&ctx, |ui| {
                let response = ui.add(egui::TextEdit::singleline(&mut text));
                if !ctx.text_edit_focused() {
                    response.request_focus();
                }
            });
        }
        assert!(ctx.text_edit_focused(), "the search field has focus");
        assert!(
            !table_keys_available(&ctx, false),
            "typing in a text field must never fire table shortcuts"
        );
    }

    #[test]
    fn arrow_steps_move_one_row_and_clamp() {
        // Middle: both directions move by exactly one.
        assert_eq!(step_row(Some(2), 5, 1), Some(3));
        assert_eq!(step_row(Some(2), 5, -1), Some(1));
        // Bounds: never leaves [0, len).
        assert_eq!(step_row(Some(0), 5, -1), Some(0));
        assert_eq!(step_row(Some(4), 5, 1), Some(4));
        // A multi-row jump still clamps.
        assert_eq!(step_row(Some(1), 5, 10), Some(4));
        assert_eq!(step_row(Some(3), 5, -10), Some(0));
    }

    #[test]
    fn arrow_steps_start_from_an_edge_when_nothing_is_focused() {
        assert_eq!(step_row(None, 5, 1), Some(0));
        assert_eq!(step_row(None, 5, -1), Some(4));
        // A stale index beyond the visible set behaves like no focus.
        assert_eq!(step_row(Some(9), 5, 1), Some(0));
        assert_eq!(step_row(Some(9), 5, -1), Some(4));
    }

    #[test]
    fn arrow_steps_are_no_ops_on_an_empty_table() {
        assert_eq!(step_row(None, 0, 1), None);
        assert_eq!(step_row(Some(0), 0, -1), None);
    }

    #[test]
    fn range_bounds_are_inclusive_and_ordered() {
        assert_eq!(range_bounds(Some(1), 4, 6), Some(1..=4));
        // Clicking above the anchor yields the same rows, not an inverted range.
        assert_eq!(range_bounds(Some(4), 1, 6), Some(1..=4));
        // A single row is a one-element range.
        assert_eq!(range_bounds(Some(2), 2, 6), Some(2..=2));
    }

    #[test]
    fn range_bounds_require_both_rows_to_be_visible() {
        // No anchor: Shift+Click must fall back to a single-row toggle.
        assert_eq!(range_bounds(None, 3, 6), None);
        // Anchor filtered out (stale index) or target past the end.
        assert_eq!(range_bounds(Some(7), 2, 6), None);
        assert_eq!(range_bounds(Some(2), 7, 6), None);
        assert_eq!(range_bounds(Some(0), 0, 0), None);
    }

    #[test]
    fn range_rows_covers_every_row_between_the_ends() {
        let rows: Vec<usize> = range_rows(Some(2), 5, 8).expect("visible range").collect();
        assert_eq!(rows, vec![2, 3, 4, 5]);
        let reversed: Vec<usize> = range_rows(Some(5), 2, 8).expect("visible range").collect();
        assert_eq!(reversed, rows);
    }
}
