//! Shared column-resize model for the Applications, Hidden, and Startup tables.
//!
//! Fixed columns keep an optional user override in egui temp state; the one
//! flexible column is recomputed from the viewport every frame. A drag changes
//! only the dragged column and borrows or returns slack from that flexible
//! column, so unrelated metadata columns never move or shrink.

use std::collections::{BTreeMap, BTreeSet};

use egui::{pos2, CursorIcon, Rect, Sense, Ui};

use crate::theme;

const GRAB_ZONE: f32 = 8.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ColumnSpec {
    pub id: &'static str,
    pub min: f32,
    pub default: f32,
    pub max: f32,
    pub resizable: bool,
    pub flexible: bool,
}

impl ColumnSpec {
    pub(crate) fn fixed(id: &'static str, width: f32) -> Self {
        Self {
            id,
            min: width,
            default: width,
            max: width,
            resizable: false,
            flexible: false,
        }
    }

    pub(crate) fn resizable(id: &'static str, min: f32, default: f32, max: f32) -> Self {
        Self {
            id,
            min,
            default,
            max: max.max(min),
            resizable: true,
            flexible: false,
        }
    }

    pub(crate) fn flexible(id: &'static str, min: f32) -> Self {
        Self {
            id,
            min,
            default: min,
            max: f32::INFINITY,
            resizable: false,
            flexible: true,
        }
    }

    /// Flexible column the user can also drag (Excel-style): without an
    /// override it absorbs all slack; once dragged it keeps the chosen
    /// width until double-clicked back to automatic.
    pub(crate) fn flexible_resizable(id: &'static str, min: f32, max: f32) -> Self {
        Self {
            id,
            min,
            default: min,
            max: max.max(min),
            resizable: true,
            flexible: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct ResizeState {
    widths: BTreeMap<&'static str, f32>,
    /// Columns reset by double-click this session: their persisted width
    /// must not come back until the app saves the cleared map.
    removed: BTreeSet<&'static str>,
    drag: Option<DragState>,
}

#[derive(Clone, Debug)]
struct DragState {
    id: &'static str,
    start_width: f32,
    start_pointer_x: f32,
    ceiling: f32,
}

fn state_id(key: &'static str) -> egui::Id {
    egui::Id::new(("rbu-table-column-resize", key))
}

fn read_state(ui: &Ui, key: &'static str) -> ResizeState {
    ui.data(|data| data.get_temp::<ResizeState>(state_id(key)))
        .unwrap_or_default()
}

/// Resolve this frame's widths. User overrides survive viewport changes; the
/// flexible column absorbs all remaining width (or sits at its minimum while
/// the caller auto-hides optional columns that no longer fit).
pub(crate) fn layout(
    ui: &Ui,
    key: &'static str,
    specs: &[ColumnSpec],
    available: f32,
    gap: f32,
    persisted: &BTreeMap<String, f32>,
) -> Vec<f32> {
    let state = read_state(ui, key);
    let override_for = |spec: &ColumnSpec| -> Option<f32> {
        if state.removed.contains(spec.id) {
            return None;
        }
        state
            .widths
            .get(spec.id)
            .copied()
            .or_else(|| persisted.get(spec.id).copied())
    };
    let mut widths: Vec<f32> = specs
        .iter()
        .map(|spec| {
            if spec.flexible {
                // A dragged flexible column keeps its chosen width; the
                // caller auto-hides optional columns if the total overflows.
                override_for(spec)
                    .map(|width| width.clamp(spec.min, spec.max.max(spec.min)))
                    .unwrap_or(spec.min)
            } else {
                override_for(spec)
                    .unwrap_or(spec.default)
                    .clamp(spec.min, spec.max.max(spec.min))
            }
        })
        .collect();
    let gaps = gap * specs.len().saturating_sub(1) as f32;
    let Some(flex_index) = specs.iter().position(|spec| spec.flexible) else {
        return widths;
    };
    if override_for(&specs[flex_index]).is_none() {
        let fixed_sum: f32 = widths
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != flex_index)
            .map(|(_, width)| *width)
            .sum();
        widths[flex_index] = (available - gaps - fixed_sum).max(specs[flex_index].min);
    }
    widths
}

/// Merge persisted widths with this session's drags/resets into the map the
/// app should save.
fn merged_widths(
    state: &ResizeState,
    persisted: &BTreeMap<String, f32>,
) -> BTreeMap<String, f32> {
    let mut merged = persisted.clone();
    for id in &state.removed {
        merged.remove(*id);
    }
    for (id, width) in &state.widths {
        merged.insert((*id).to_string(), *width);
    }
    merged
}

/// Register the 8px grab zones on every resizable column boundary, update the
/// dragged width, and paint the hover/drag guide. Call after the table body has
/// been laid out so the guide sits on top of the rows.
/// Returns the full width map to persist when a drag ends or a divider is
/// double-clicked back to automatic; `None` while nothing changed.
pub(crate) fn dividers(
    ui: &mut Ui,
    key: &'static str,
    table_rect: Rect,
    specs: &[ColumnSpec],
    widths: &[f32],
    gap: f32,
    persisted: &BTreeMap<String, f32>,
) -> Option<BTreeMap<String, f32>> {
    let tokens = *theme::tokens(ui);
    let id = state_id(key);
    let mut state = read_state(ui, key);
    let primary_down = ui.input(|input| input.pointer.primary_down());
    let flex_index = specs.iter().position(|spec| spec.flexible);
    let flex_slack = flex_index
        .and_then(|index| {
            specs
                .get(index)
                .zip(widths.get(index))
                .map(|(spec, width)| (width - spec.min).max(0.0))
        })
        .unwrap_or(0.0);

    let mut prefix = 0.0;
    let mut hover_guide = None;
    let mut active_guide = None;
    let mut changed = false;
    // A manually sized flexible column no longer absorbs slack, so other
    // columns may grow to their own max and let auto-hide make room.
    let flex_is_manual = flex_index.is_some_and(|index| {
        let spec = &specs[index];
        !state.removed.contains(spec.id)
            && (state.widths.contains_key(spec.id) || persisted.contains_key(spec.id))
    });

    for (index, spec) in specs.iter().enumerate() {
        prefix += widths.get(index).copied().unwrap_or(0.0);
        if !spec.resizable {
            continue;
        }
        let x = if index + 1 == specs.len() {
            table_rect.left() + prefix + gap * index as f32
        } else {
            table_rect.left() + prefix + gap * (index as f32 + 0.5)
        };
        let x = x.clamp(table_rect.left() + 4.0, table_rect.right() - 4.0);
        let grab = Rect::from_min_max(
            pos2(x - GRAB_ZONE * 0.5, table_rect.top()),
            pos2(x + GRAB_ZONE * 0.5, table_rect.bottom()),
        );
        let response = ui.interact(grab, id.with(("divider", spec.id)), Sense::click_and_drag());
        let is_active = state.drag.as_ref().is_some_and(|drag| drag.id == spec.id);

        if response.double_clicked() {
            state.widths.remove(spec.id);
            state.removed.insert(spec.id);
            state.drag = None;
            changed = true;
            ui.ctx().request_repaint();
        }

        if response.drag_started() {
            let pointer_x = ui
                .input(|input| input.pointer.press_origin().map(|p| p.x))
                .or_else(|| response.interact_pointer_pos().map(|position| position.x))
                .unwrap_or(x);
            let current = widths
                .get(index)
                .copied()
                .unwrap_or(spec.default)
                .clamp(spec.min, spec.max.max(spec.min));
            let ceiling = if spec.flexible || flex_is_manual {
                spec.max
            } else {
                spec.max.min(current + flex_slack)
            };
            state.drag = Some(DragState {
                id: spec.id,
                start_width: current,
                start_pointer_x: pointer_x,
                ceiling: ceiling.max(spec.min),
            });
        }

        if response.dragged() {
            if let Some(drag) = state.drag.as_ref().filter(|drag| drag.id == spec.id) {
                let pointer_x = response
                    .interact_pointer_pos()
                    .map(|position| position.x)
                    .or_else(|| ui.input(|input| input.pointer.latest_pos().map(|p| p.x)))
                    .unwrap_or(drag.start_pointer_x);
                let previous_width = widths.get(index).copied().unwrap_or(spec.default);
                let width = (drag.start_width + pointer_x - drag.start_pointer_x)
                    .clamp(spec.min, drag.ceiling);
                state.widths.insert(spec.id, width);
                state.removed.remove(spec.id);
                // Keep the guide on the real column boundary after the width is
                // clamped, even while the pointer keeps moving past a limit.
                let boundary_x = x + (width - previous_width);
                active_guide =
                    Some(boundary_x.clamp(table_rect.left() + 4.0, table_rect.right() - 4.0));
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                ui.ctx().request_repaint();
            }
        }

        if response.drag_stopped() && is_active {
            state.drag = None;
            changed = true;
        }
        if response.hovered() && state.drag.is_none() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            hover_guide = Some(x);
        }
    }

    if state.drag.is_some() && primary_down {
        ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
    } else if state.drag.is_some() {
        state.drag = None;
    }

    if let Some(guide_x) = active_guide.or(hover_guide) {
        ui.painter().rect_filled(
            Rect::from_min_max(
                pos2(guide_x - 1.0, table_rect.top()),
                pos2(guide_x + 1.0, table_rect.bottom()),
            ),
            0.0,
            tokens.accent,
        );
    }

    let result = changed.then(|| merged_widths(&state, persisted));
    ui.data_mut(|data| data.insert_temp(id, state));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_widths_apply_drags_and_resets_over_persisted() {
        let persisted = BTreeMap::from([
            ("name".to_string(), 320.0),
            ("publisher".to_string(), 180.0),
        ]);
        let mut state = ResizeState::default();
        state.widths.insert("publisher", 240.0);
        state.removed.insert("name");
        let merged = merged_widths(&state, &persisted);
        assert_eq!(merged.get("publisher"), Some(&240.0));
        assert!(!merged.contains_key("name"));
    }

    #[test]
    fn flexible_resizable_spec_keeps_bounds() {
        let spec = ColumnSpec::flexible_resizable("name", 160.0, 720.0);
        assert!(spec.flexible && spec.resizable);
        assert_eq!((spec.min, spec.max), (160.0, 720.0));
    }
}
