//! Cursor visuals owned by the compositor.
//!
//! Motion and size transitions are renderer-owned
//! visual state layered over the immutable editor scene; none of them changes
//! the cursor position the evaluator committed.
//!
//! Paths here are absolute on purpose: `super::cursor` inside this module
//! would resolve to this file, not to `render_thread::cursor`.

use std::collections::{HashMap, HashSet};

use crate::render_thread::cursor::{CursorState, CursorTarget};
use crate::render_thread::frame_windows::GuiFrameRenderState;

impl GuiFrameRenderState {
    pub(in crate::render_thread) fn tick_cursor_animation(
        &mut self,
        at: romacs_display_protocol::frame_time::EventTime,
    ) -> bool {
        let mut dirty = self.cursor.tick_animation(at);
        for cursor in self.compositor.visual_cursors.values_mut() {
            dirty |= cursor.tick_animation(at);
        }
        if dirty {
            self.compositor.dirty = true;
        }
        dirty
    }

    pub(in crate::render_thread) fn mark_active_visuals_dirty(&mut self) -> bool {
        if !self.compositor.renderer_effects.needs_redraw()
            && !self.compositor.transitions.has_active()
        {
            return false;
        }
        self.compositor.dirty = true;
        true
    }

    pub(in crate::render_thread) fn tick_cursor_size_animation(
        &mut self,
        at: romacs_display_protocol::frame_time::EventTime,
    ) -> bool {
        let mut dirty = self.cursor.tick_size_animation(at) | self.cursor.tick_light(at);
        for cursor in self.compositor.visual_cursors.values_mut() {
            dirty |= cursor.tick_size_animation(at);
        }
        if dirty {
            self.compositor.dirty = true;
        }
        dirty
    }

    pub(in crate::render_thread) fn sync_visual_cursors_from_current_frame(
        &mut self,
        cursor_config: impl Fn(&mut CursorState),
        at: romacs_display_protocol::frame_time::EventTime,
    ) {
        let Some(current_frame) = self.compositor.current_frame.as_ref() else {
            self.compositor.visual_cursors.clear();
            return;
        };
        let mut live_visual_cursor_ids = HashSet::new();
        for cursor in &current_frame.window_cursors {
            if cursor.window_id.get() >= 0 {
                continue;
            }
            live_visual_cursor_ids.insert(cursor.window_id.get());
            let state = self
                .compositor
                .visual_cursors
                .entry(cursor.window_id.get())
                .or_insert_with(|| CursorState::new(at));
            cursor_config(state);
            let (_, target_moved) = state.set_target(
                CursorTarget::new(
                    cursor.window_id.get(),
                    (cursor.x, cursor.y, cursor.width, cursor.height),
                    cursor.style,
                    self.emacs_frame_id,
                ),
                at,
            );
            if target_moved {
                self.compositor.dirty = true;
            }
        }
        self.compositor
            .visual_cursors
            .retain(|id, _| live_visual_cursor_ids.contains(id));
    }

    pub(in crate::render_thread) fn sync_cursor_config(
        &mut self,
        defaults: &CursorState,
        dirty: bool,
    ) {
        let config = defaults.config_snapshot();
        self.cursor.apply_config(config);
        for cursor in self.compositor.visual_cursors.values_mut() {
            cursor.apply_config(config);
        }
        if dirty {
            self.compositor.dirty = true;
        }
    }

    pub(in crate::render_thread) fn apply_visual_cursor_animations(&mut self) {
        if self.compositor.visual_cursors.is_empty() {
            return;
        }
        let visual_cursor_rects: HashMap<i64, (f32, f32, f32, f32)> = self
            .compositor
            .visual_cursors
            .iter()
            .map(|(id, state)| {
                (
                    *id,
                    (
                        state.current_x,
                        state.current_y,
                        state.current_w,
                        state.current_h,
                    ),
                )
            })
            .collect();
        let Some(frame) = self.compositor.current_frame.as_mut().map(std::sync::Arc::make_mut) else {
            return;
        };
        for cursor in &mut frame.window_cursors {
            let Some((x, y, width, height)) = visual_cursor_rects.get(&cursor.window_id.get())
            else {
                continue;
            };
            cursor.x = *x;
            cursor.y = *y;
            cursor.width = *width;
            cursor.height = *height;
        }
    }
}
