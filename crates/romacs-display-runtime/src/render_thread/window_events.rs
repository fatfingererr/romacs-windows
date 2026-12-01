use super::RenderApp;
use super::modifier_sides::{TrackedModifier, TrackedSide};
use crate::thread_comm::InputEvent;
use crate::host_types::FrontendKey;
use romacs_display_protocol::{ModifierEventKind, TransportModifierBit, TransportModifierBits};
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::PhysicalKey;
use winit::window::WindowId;

impl RenderApp {
    pub(super) fn send_native_key(
        &mut self,
        window: WindowId,
        key: PhysicalKey,
        event: InputEvent,
        ingress: Option<romacs_display_protocol::frame_time::EventTime>,
    ) {
        let pressed = matches!(&event, InputEvent::Key { pressed: true, .. });
        let read = self.comms.send_key_input_with_receipt(event, ingress);
        if pressed {
            self.key_repeats.queued(window, key, read);
            // The key may start a long command: look at the evaluator later.
            if self.comms.input_interrupt.is_some() {
                self.busy_toast.arm(romacs_display_protocol::frame_time::observe_platform_now());
            }
        }
    }

    /// A key press the platform delivers now: its repeat timing told, and
    /// the instant returned, the key's ingress (`InputDelivery::ingress`).
    fn key_press(&mut self, window: WindowId, key: PhysicalKey, repeat: bool) -> romacs_display_protocol::frame_time::EventTime {
        let at = romacs_display_protocol::frame_time::observe_platform_now();
        if let Some(after) = self.key_repeats.pressed(window, key, repeat, at) {
            self.comms.tell(crate::thread_comm::Fact::KeyRepeatTiming(crate::input_bridge::RepeatTiming::Repeat(after)));
        }
        at
    }

    /// Record the physical modifier keys' own press and release.
    ///
    /// winit's `ModifiersState` aggregates the sides away, and GNU's
    /// `ev_modifiers_helper` cooks left/right keys differently
    /// (`src/nsterm.m:371-395`).  The modifier keys themselves always emit
    /// key events with a distinguishable `physical_key`, so those events
    /// are the side facts; everything else keeps the aggregate answer.
    ///
    /// Note the physical codes are winit/xkb codes: `MetaLeft`/`MetaRight`
    /// is the Command key on macOS and the Super key elsewhere, which is
    /// exactly how this transport already overloads `meta` (`super`)
    /// today.
    pub(super) fn track_modifier_key(&mut self, physical_key: PhysicalKey, pressed: bool) {
        use winit::keyboard::KeyCode;
        let (modifier, side) = match physical_key {
            PhysicalKey::Code(KeyCode::MetaLeft) => (TrackedModifier::Command, TrackedSide::Left),
            PhysicalKey::Code(KeyCode::MetaRight) => (TrackedModifier::Command, TrackedSide::Right),
            PhysicalKey::Code(KeyCode::AltLeft) => (TrackedModifier::Option, TrackedSide::Left),
            PhysicalKey::Code(KeyCode::AltRight) => (TrackedModifier::Option, TrackedSide::Right),
            PhysicalKey::Code(KeyCode::ControlLeft) => {
                (TrackedModifier::Control, TrackedSide::Left)
            }
            PhysicalKey::Code(KeyCode::ControlRight) => {
                (TrackedModifier::Control, TrackedSide::Right)
            }
            _ => return,
        };
        self.modifier_sides.observe_key(modifier, side, pressed);
    }

    /// Cook the current raw modifier facts for one GNU event kind
    /// (`EV_MODIFIERS2`, `src/nsterm.m:397-425`).
    pub(super) fn cook_modifiers(&self, kind: ModifierEventKind) -> TransportModifierBits {
        let raw = self.modifier_sides.to_raw(
            self.modifier_state.shift_key(),
            self.modifier_state.control_key(),
            self.modifier_state.meta_key(),
            self.modifier_state.alt_key(),
        );
        self.modifier_policy.cook(raw, kind)
    }

    /// The modifiers an Emacs key event travels with, cooked with the
    /// event's GNU kind: function keys (arrows, F-keys, TAB, RET, the
    /// keypad — GNU's `ns_convert_key` coverage) consult the :function
    /// slots, every other key the :ordinary slots (`src/nsterm.m:7322`).
    pub(super) fn cooked_key_modifiers(&self, keysym: u32) -> u32 {
        let kind = if Self::keysym_is_function_key(keysym) {
            ModifierEventKind::Function
        } else {
            ModifierEventKind::Ordinary
        };
        self.cook_modifiers(kind).bits()
    }

    /// Whether a keysym lands in GNU's `ns_convert_key` coverage
    /// (`src/nsterm.m:217-292`): the navigation band, the undo/redo/menu
    /// band, the F1-F24 block, the keypad, TAB, RET, BS, ESC and the
    /// delete keys.  GNU's `keyDown:` picks the :function slot exactly for
    /// these (`fnKeysym != 0`, `:7322`).
    pub(super) fn keysym_is_function_key(keysym: u32) -> bool {
        matches!(
            keysym,
            0xff08
                | 0xff09
                | 0xff0b
                | 0xff0d
                | 0xff1b
                | 0xff50..=0xff58
                | 0xff60..=0xff6b
                | 0xff8d
                | 0xff9f
                | 0xffaa..=0xffb9
                | 0xffbd
                | 0xffbe..=0xffd5
                | 0xffff
        )
    }
    fn emacs_frame_for_window_event(&self, window_id: WindowId) -> u64 {
        self.frame_windows
            .event_frame_for_winit(window_id)
            .unwrap_or(0)
    }

    fn record_typing_speed_keypress(&mut self, window_id: WindowId) {
        if !self.effects.typing_speed.enabled {
            return;
        }
        let now = romacs_display_protocol::frame_time::observe_platform_now();
        if let Some(window_state) = self.frame_windows.get_by_winit_mut(window_id) {
            window_state.render.record_typing_keypress(now);
        }
    }

    pub(super) fn record_idle_dim_activity(&mut self, window_id: WindowId) {
        if !self.effects.idle_dim.enabled {
            return;
        }
        let now = romacs_display_protocol::frame_time::observe_platform_now();
        if let Some(window_state) = self.frame_windows.get_by_winit_mut(window_id) {
            window_state.render.record_idle_activity(now);
        }
    }

    /// `WindowEvent::Occluded` for native frame `emacs_frame_id`.
    ///
    /// Occlusion is scheduling input: an occluded window presents nothing;
    /// exposure issues exactly one recovery frame. winit sends it on X11,
    /// macOS, iOS and the web; on Wayland it is never sent (a hidden or
    /// minimized Wayland window just stops receiving frame callbacks), so
    /// there the models learn of hiding only from Lisp's visibility
    /// requests, which leave until the next presentation
    /// ([`Self::note_models_visibility`]). A window the compositor alone
    /// hides there (another workspace, fully covered) is unobservable: it
    /// stays in the showing sets as long as its frames are accepted, and a
    /// successfully submitted Wayland frame is no proof that the compositor
    /// displayed it (SOL-REVIEW-3 NIT 2).
    ///
    /// An occluded window shows no model: it leaves the showing sets and
    /// its capture ends at once (both reported before any later input),
    /// and it rejoins only by presenting after exposure (design §6.2).
    pub(super) fn handle_window_occluded(&mut self, emacs_frame_id: u64, occluded: bool) {
        if let Some(window) = self.frame_windows.get_mut(emacs_frame_id) {
            window.render.compositor.occlude_animations(occluded);
        }
        if occluded {
            self.note_models_window_hidden(emacs_frame_id);
        } else {
            self.note_models_window_shown(emacs_frame_id);
        }
        let id = super::frame_sched::NativeWindowId(emacs_frame_id);
        let action = self.frame_coordinator.set_occluded(id, occluded);
        if action == super::frame_sched::PacingAction::RequestRedraw
            && let Some(window_state) = self.frame_windows.get(emacs_frame_id)
        {
            window_state.request_redraw();
        }
    }

    /// `WindowEvent::Focused` for native frame `emacs_frame_id`, as far as
    /// the models are concerned.
    pub(super) fn handle_window_focus_models(&mut self, emacs_frame_id: u64, focused: bool) {
        if focused {
            // A focused window is shown, whether or not the window
            // system reported its exposure (Wayland reports none).
            self.note_models_window_shown(emacs_frame_id);
        } else {
            // A model orbit held in this window ends with its focus
            // (design §4.6); one held in another window does not.
            self.models.cancel_capture_in(emacs_frame_id);
            // Wheel input after focus returns starts a new gesture.
            self.model_wheel.reset();
            self.flush_model_events();
        }
    }

    /// PLAN, a tick of window EMACS_FID that nothing we scheduled explains,
    /// replaced by what it draws; whether it draws. This is the one place
    /// that knows why the tick came: from the window system (expose, resize,
    /// first map) or from a recovery path that requests a redraw on the
    /// window directly. Both need the surface repainted, so the frame is
    /// granted under a reason of its own rather than rendered unattributed,
    /// unless a scene drawn ahead of this tick already did its work.
    fn grant_unexplained_tick(&mut self, emacs_fid: u64, plan: &mut super::frame_sched::FramePlan) -> bool {
        let dirty = self.frame_windows.get(emacs_fid).is_some_and(|window_state| {
            window_state.has_presentable_dirty_content() || window_state.has_presentable_cursor_change()
        });
        let id = super::frame_sched::NativeWindowId(emacs_fid);
        *plan = self.frame_coordinator.platform_redraw_plan(id, plan.tick, dirty);
        if !plan.should_present {
            super::frame_stats::count_plan(plan);
        }
        plan.should_present
    }

    /// Draw WINDOW_ID's next frame: what the platform's redraw asks for, and
    /// what a scene that just arrived does without waiting for it
    /// (`draw_fresh_scene').
    pub(super) fn draw_window(&mut self, window_id: WindowId) {
        self.complete_pending_scale_change(window_id);
        super::frame_stats::count(&super::frame_stats::REDRAW_EVENTS);
        if let Some(emacs_fid) = self.frame_windows.event_frame_for_winit(window_id) {
            use super::frame_sched::{
                ClockSource, FrameTick, NativeWindowId, PacingAction,
            };
            let sched_id = NativeWindowId(emacs_fid);
            let now = romacs_display_protocol::frame_time::observe_platform_now();
            let estimated_interval = self
                .frame_windows
                .get(emacs_fid)
                .map(|window_state| {
                    std::time::Duration::from_secs_f64(
                        1.0 / f64::from(Self::window_max_rate(window_state).get()),
                    )
                })
                .unwrap_or(std::time::Duration::from_millis(16));
            let tick = FrameTick {
                frame_time: now,
                target_presentation_time: now.plus(estimated_interval),
                estimated_interval,
                source: ClockSource::Synthetic,
            };
            let mut plan = self.frame_coordinator.begin_frame(sched_id, tick);
            // Occluded/hidden windows present nothing. begin_frame
            // already returns no work while ineligible; skipping the
            // render here makes that concrete and avoids servicing an
            // OS-delivered RedrawRequested for a surface the
            // compositor is not showing.
            if !self.frame_coordinator.is_eligible(sched_id) {
                super::frame_stats::count_plan(&plan);
                return;
            }
            if !plan.should_present && !self.grant_unexplained_tick(emacs_fid, &mut plan) {
                return;
            }
            super::frame_stats::count_plan(&plan);
            if plan.reasons.is_empty() {
                super::frame_stats::count(
                    &super::frame_stats::UNATTRIBUTED_SUBMISSION_ATTEMPTS,
                );
                debug_assert!(
                    false,
                    "every presented frame must name a demand reason (invariant 12)"
                );
            }
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.set_frame_sample(plan.tick.sample());
            }
            if let Some(window_state) = self.frame_windows.get_mut(emacs_fid) {
                window_state.render.set_dirty(false);
            }
            // Stage 4: any compositor-only plan can use the retained
            // static scene and sample just its dynamic layers (cursor,
            // frame post, and later compositor effects). Any stronger
            // work class renders fully.
            let result = self.render_frame_window_hinted(emacs_fid, &plan);
            let finished = romacs_display_protocol::frame_time::observe_platform_now();
            super::frame_stats::count_drawn(&plan, result);
            if emacs_fid == self.frame_windows.primary_event_frame_id()
                && self.scene != super::state::SceneDraw::Drawn
            {
                // A failed draw is the coordinator's to retry, at its pace.
                self.scene = if result == super::frame_sched::SubmissionResult::Submitted {
                    self.frame_coordinator.scene_drawn(sched_id, finished, estimated_interval);
                    super::state::SceneDraw::Drawn
                } else {
                    super::state::SceneDraw::Waiting
                };
            }
            let action = self.frame_coordinator.finish_frame(sched_id, &plan, result, finished);
            if action == PacingAction::RequestRedraw
                && let Some(window_state) = self.frame_windows.get(emacs_fid)
            {
                window_state.request_redraw();
            }
        }
    }

    pub(super) fn handle_window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        // On X11 and Windows, winit replays keys already held when a window
        // gains focus. That is state synchronization, not another editor or
        // menu command (GNU xterm.c handles focus separately from KeyPress).
        // Keep synthetic releases flowing to consumers such as webviews so
        // they can clear held-key state on focus loss. ModifiersChanged also
        // remains independent of this text/command admission boundary.
        if matches!(
            &event,
            WindowEvent::KeyboardInput {
                is_synthetic: true,
                event: KeyEvent {
                    state: ElementState::Pressed,
                    ..
                },
                ..
            }
        ) {
            return;
        }
        // Retirement precedes menu-bar and IME interception: a
        // release/focus loss cannot leave repeat authority behind there.
        match &event {
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
                if let Some(held) = self.key_repeats.release(window_id, event.physical_key, romacs_display_protocol::frame_time::observe_platform_now()) {
                    self.comms.tell(crate::thread_comm::Fact::KeyRepeatTiming(crate::input_bridge::RepeatTiming::Held(held)));
                }
            }
            WindowEvent::Focused(false) | WindowEvent::Destroyed => {
                self.key_repeats.retire_window(window_id);
            }
            _ => {}
        }
        if self.handle_native_menu_bar_event(window_id, &event)
            || self.handle_native_menu_bar_key(window_id, &event)
        {
            return;
        }
        if self.gpu.is_some()
            && self.renderer.is_some()
            && self.menu_bar.event(window_id, &event)
        {
            self.sync_menu_heading();
            return;
        }
        // Ignore late events from destroyed native popups or frame windows.
        if self.frame_windows.get_by_winit(window_id).is_none() {
            return;
        }
        if self.lifecycle_flags.is_shutting_down() {
            tracing::debug!(
                "Dropping window event after shutdown requested: {:?}",
                event
            );
            return;
        }

        match event {
            WindowEvent::CloseRequested => {
                tracing::info!("Window close requested");
                let emacs_fid = self.emacs_frame_for_window_event(window_id);
                // Like GNU's DELETE_WINDOW_EVENT, this asks Lisp to decide.
                // Saving, confirmation dialogs, and delete-frame hooks still
                // need this window and the live render command receiver.
                self.comms.send_input(InputEvent::WindowClose {
                    emacs_frame_id: emacs_fid,
                });
            }

            WindowEvent::Destroyed => {
                let is_primary = self.frame_windows.is_primary_winit(window_id);
                let emacs_fid = self.emacs_frame_for_window_event(window_id);
                tracing::info!(
                    "Window destroyed: winit={:?} emacs_frame_id=0x{:x} primary={}",
                    window_id,
                    emacs_fid,
                    is_primary
                );
                if self.comms.keep_alive_without_frames {
                    if is_primary {
                        self.take_primary_window();
                        self.frame_windows.clear_primary_mapping();
                    } else if emacs_fid != 0 {
                        self.frame_windows.request_destroy(emacs_fid);
                    }
                    // A window already retired (DestroyWindow) is no frame's
                    // any more: its late Destroyed closes nothing.
                    if emacs_fid != 0 {
                        self.comms.send_input(InputEvent::WindowClose {
                            emacs_frame_id: emacs_fid,
                        });
                    }
                } else if is_primary {
                    self.lifecycle_flags.request_shutdown(
                        super::state::RenderShutdownReason::NativeWindowDestroyed,
                    );
                    self.handle_exiting();
                    event_loop.exit();
                } else {
                    self.frame_windows.request_destroy(emacs_fid);
                }
            }

            WindowEvent::SurfaceResized(size) => {
                tracing::info!(
                    "WindowEvent::SurfaceResized: {}x{}",
                    size.width,
                    size.height
                );

                self.apply_native_surface_resize(window_id, size);
            }

            WindowEvent::Focused(focused) => {
                let emacs_fid = self.emacs_frame_for_window_event(window_id);
                if let Some(sched_id) = self.frame_windows.event_frame_for_winit(window_id) {
                    self.frame_coordinator
                        .set_focused(super::frame_sched::NativeWindowId(sched_id), focused);
                }
                self.handle_window_focus_models(emacs_fid, focused);
                if let Some(window) = self.frame_windows.get_by_winit_mut(window_id) {
                    window.render.compositor.focus_animations(focused);
                    window.render.cursor.set_focused(focused, romacs_display_protocol::frame_time::observe_platform_now());
                }
                if !focused {
                    // Focus left: any modifier-side observation is stale
                    // (the keys are tracked on this window's own key
                    // events), so the next ModifiersChanged must fall back
                    // to GNU's "use the left value" rule.
                    self.modifier_sides.reset();
                }
                let retirements = if focused {
                    Vec::new()
                } else {
                    let menu_owns_focus = self.menu_bar.owns_parent(window_id);
                    self.frame_windows
                        .get_by_winit_mut(window_id)
                        .map(|window| {
                            let active = window.render.chrome.interaction.menu_bar_active;
                            let compact = window.render.chrome.interaction.compact_bar_menu_active;
                            let retirements = window.render.cancel_pointer_interaction().1;
                            if menu_owns_focus {
                                // A native menu's keyboard grab must not erase
                                // the heading used for hover/click switching.
                                window.render.chrome.interaction.menu_bar_active = active;
                                window.render.chrome.interaction.compact_bar_menu_active = compact;
                            }
                            retirements
                        })
                        .unwrap_or_default()
                };
                // GNU whole-frame active/inactive alpha follows native focus,
                // including a loss with no evaluator content change.
                self.frame_opacity.focus(emacs_fid, focused);
                self.refresh_frame_opacity();
                self.comms.send_input(InputEvent::WindowFocus {
                    focused,
                    emacs_frame_id: emacs_fid,
                });
                for presentation in retirements {
                    self.comms
                        .send_input(InputEvent::PresentationRetired { presentation });
                }
            }

            WindowEvent::Occluded(occluded) => {
                tracing::info!("WindowEvent::Occluded: {occluded}");
                if let Some(sched_id) = self.frame_windows.event_frame_for_winit(window_id) {
                    self.handle_window_occluded(sched_id, occluded);
                }
            }

            WindowEvent::KeyboardInput { event, .. } => {
                let KeyEvent {
                    logical_key,
                    state,
                    text,
                    physical_key,
                    repeat,
                    ..
                } = event;
                // Side facts first: the modifier keys' own events are the
                // only place winit distinguishes left from right, and they
                // must be recorded before anything consumes the aggregate.
                self.track_modifier_key(physical_key, state == ElementState::Pressed);
                // Input never waits for a layer: a key ends every layer
                // animation where Lisp already put the layer.
                if state == ElementState::Pressed {
                    self.frame_windows.finish_top_level_child_frame_animations();
                }
                if state == ElementState::Pressed
                    && !self.key_repeats.admit(window_id, physical_key, repeat)
                {
                    return;
                }
                let ingress = (state == ElementState::Pressed).then(|| self.key_press(window_id, physical_key, repeat));
                if state == ElementState::Pressed {
                    tracing::debug!(
                        "KeyboardInput: logical_key={:?} physical_key={:?} text={:?} mods={} ime={}",
                        logical_key,
                        physical_key,
                        text,
                        self.modifiers,
                        self.frame_windows
                            .primary_window()
                            .is_some_and(|ws| ws.render.has_ime_preedit())
                    );
                }
                let is_primary = self.frame_windows.is_primary_winit(window_id);
                let ime_preedit_active = self.frame_windows.get_by_winit(window_id).map_or_else(
                    || {
                        is_primary
                            && self
                                .frame_windows
                                .primary_window()
                                .is_some_and(|ws| ws.render.has_ime_preedit())
                    },
                    |ws| ws.render.has_ime_preedit(),
                );
                if ime_preedit_active {
                    tracing::debug!(
                        "IME preedit active, suppressing KeyboardInput: {:?}",
                        logical_key
                    );
                } else {
                    let mut handled_via_text = false;
                    if state == ElementState::Pressed
                        && Self::should_use_committed_text(&logical_key)
                        && let Some(ref txt) = text
                    {
                        let s = txt.as_str();
                        // The committed-text vs chord decision is GNU's
                        // shift-like vs control-like split, so it cooks the
                        // :ordinary slots for a printable key
                        // (`src/nsterm.m:7318-7339`).
                        let ordinary_modifiers =
                            self.cook_modifiers(ModifierEventKind::Ordinary).bits();
                        if let Some(control_key) = Self::translate_control_text(s, &logical_key) {
                            let modifiers = ordinary_modifiers | TransportModifierBit::Ctrl.mask();
                            tracing::debug!(
                                "KeyboardInput control text path: text={:?} key={:?} mods=0x{:x}",
                                s,
                                control_key,
                                modifiers
                            );
                            self.send_native_key(
                                window_id,
                                physical_key,
                                InputEvent::Key {
                                    key: control_key,
                                    modifiers,
                                    pressed: true,
                                    emacs_frame_id: self.emacs_frame_for_window_event(window_id),
                                },
                                ingress,
                            );
                            self.record_idle_dim_activity(window_id);
                            self.record_typing_speed_keypress(window_id);
                            handled_via_text = true;
                        } else if let Some(keys) =
                            Self::translate_committed_text(s, ordinary_modifiers)
                        {
                            tracing::debug!(
                                "KeyboardInput committed text path: text={:?} keys={:?} mods=0x{:x}",
                                s,
                                keys,
                                ordinary_modifiers
                            );
                            // One platform event: its ingress goes with the first key.
                            let mut ingress = ingress;
                            for key in keys {
                                tracing::debug!(
                                    "Queueing text key event: key={:?} mods=0x{:x}",
                                    key,
                                    ordinary_modifiers
                                );
                                self.send_native_key(
                                    window_id,
                                    physical_key,
                                    InputEvent::Key {
                                        key,
                                        modifiers: ordinary_modifiers,
                                        pressed: true,
                                        emacs_frame_id: self
                                            .emacs_frame_for_window_event(window_id),
                                    },
                                    ingress.take(),
                                );
                                self.record_idle_dim_activity(window_id);
                                self.record_typing_speed_keypress(window_id);
                            }
                            handled_via_text = true;
                        }
                    }
                    if !handled_via_text {
                        // `logical_key` is the layout's key with Shift applied
                        // and no command modifier folded in, which is what GNU
                        // reads for a command chord, so no per-event
                        // substitution is needed here.
                        let key = Self::translate_key_input(&logical_key);
                        if let Some(key) = key {
                            let key_modifiers = match key {
                                FrontendKey::Character(_) => {
                                    self.cook_modifiers(ModifierEventKind::Ordinary).bits()
                                }
                                FrontendKey::Keysym(keysym) => self.cooked_key_modifiers(keysym),
                            };
                            tracing::debug!(
                                "KeyboardInput translated path: logical_key={:?} physical_key={:?} key={:?} mods=0x{:x} pressed={}",
                                logical_key,
                                physical_key,
                                key,
                                key_modifiers,
                                state == ElementState::Pressed
                            );
                            if state == ElementState::Pressed
                                && let Some(window_state) =
                                    self.frame_windows.get_by_winit_mut(window_id)
                            {
                                window_state.set_mouse_hidden_for_typing(true);
                            }
                            if state == ElementState::Pressed {
                                self.record_typing_speed_keypress(window_id);
                            }
                            if self.effects.idle_dim.enabled {
                                self.record_idle_dim_activity(window_id);
                            }
                            self.send_native_key(
                                window_id,
                                physical_key,
                                InputEvent::Key {
                                    key,
                                    modifiers: key_modifiers,
                                    pressed: state == ElementState::Pressed,
                                    emacs_frame_id: self.emacs_frame_for_window_event(window_id),
                                },
                                ingress,
                            );
                        } else if state == ElementState::Pressed {
                            tracing::debug!(
                                "KeyboardInput dropped after translation: logical_key={:?} physical_key={:?} text={:?} mods=0x{:x}",
                                logical_key,
                                physical_key,
                                text,
                                self.modifiers
                            );
                        }
                    }
                }
            }

            WindowEvent::PointerButton {
                state,
                button,
                position,
                primary,
                ..
            } => {
                if primary {
                    self.handle_cursor_moved(window_id, position);
                    if let Some(button) = button.mouse_button() {
                        self.handle_mouse_input(window_id, state, button);
                    }
                }
            }

            // A pointer that enters and stays sends no motion.
            WindowEvent::PointerMoved { position, .. } | WindowEvent::PointerEntered { position, .. } => {
                self.handle_cursor_moved(window_id, position);
            }

            WindowEvent::PointerLeft { .. } => {
                self.handle_cursor_left(window_id);
            }

            WindowEvent::MouseWheel {
                device_id,
                delta,
                phase,
            } => {
                self.handle_mouse_wheel(window_id, device_id, delta, phase);
            }

            WindowEvent::RedrawRequested => self.draw_window(window_id),

            WindowEvent::ModifiersChanged(mods) => {
                let old_modifiers = self.modifiers;
                let state = mods.state();
                self.modifier_state = state;
                // Cook through the NS modifier policy: the raw per-side
                // facts (which side of command/option/control was tracked
                // down) go through `EV_MODIFIERS2` with the mouse kind,
                // which is the kind pointer and WebView consumers
                // correspond to (`src/nsterm.m:425`).
                self.modifiers = self.cook_modifiers(ModifierEventKind::Mouse).bits();
                tracing::debug!(
                    "ModifiersChanged: old=0x{:x} new=0x{:x} shift={} ctrl={} alt={} super={}",
                    old_modifiers,
                    self.modifiers,
                    state.shift_key(),
                    state.control_key(),
                    state.alt_key(),
                    state.meta_key()
                );
                if self.modifiers != old_modifiers {
                    self.record_idle_dim_activity(window_id);
                }
            }

            WindowEvent::Ime(ime_event) => match ime_event {
                // Surrounding-text support is not advertised by our IME policy.
                winit::event::Ime::DeleteSurrounding { .. } => {}
                winit::event::Ime::Enabled => {
                    if let Some(window_state) = self.frame_windows.get_by_winit_mut(window_id) {
                        window_state.set_ime_enabled(true);
                        window_state.reset_ime_cursor_area();
                        if let Some(target) = window_state.render.cursor.target_cloned() {
                            Self::update_frame_window_ime_cursor_area_if_needed(
                                window_state,
                                &target,
                            );
                        }
                    } else if self.frame_windows.is_primary_winit(window_id) {
                        if let Some(window_state) = self.frame_windows.primary_window_mut() {
                            window_state.set_ime_enabled(true)
                        };
                        if let Some(window_state) = self.frame_windows.primary_window_mut() {
                            window_state.reset_ime_cursor_area()
                        };
                        if let Some(target) = self
                            .frame_windows
                            .primary_window()
                            .map_or(&self.cursor_defaults, |ws| &ws.render.cursor)
                            .target_cloned()
                        {
                            self.update_ime_cursor_area_if_needed(&target);
                        }
                    }
                    tracing::info!("IME enabled");
                }
                winit::event::Ime::Disabled => {
                    if let Some(window_state) = self.frame_windows.get_by_winit_mut(window_id) {
                        window_state.set_ime_enabled(false);
                        window_state.clear_ime_preedit();
                    } else if self.frame_windows.is_primary_winit(window_id) {
                        if let Some(window_state) = self.frame_windows.primary_window_mut() {
                            window_state.set_ime_enabled(false)
                        };
                        if let Some(ws) = self.frame_windows.primary_window_mut() {
                            ws.render.clear_ime_preedit()
                        };
                        if let Some(window_state) = self.frame_windows.primary_window_mut() {
                            window_state.reset_ime_cursor_area()
                        };
                    }
                    tracing::info!("IME disabled");
                }
                winit::event::Ime::Commit(text) => {
                    tracing::debug!("IME Commit: '{}'", text);
                    if let Some(window_state) = self.frame_windows.get_by_winit_mut(window_id) {
                        window_state.render.clear_ime_preedit();
                    } else if self.frame_windows.is_primary_winit(window_id)
                        && let Some(ws) = self.frame_windows.primary_window_mut()
                    {
                        ws.render.clear_ime_preedit()
                    };
                    for ch in text.chars() {
                        if ch != '\0' {
                            self.comms.send_input(InputEvent::Key {
                                key: FrontendKey::Character(ch),
                                modifiers: 0,
                                pressed: true,
                                emacs_frame_id: self.emacs_frame_for_window_event(window_id),
                            });
                            self.record_idle_dim_activity(window_id);
                            self.record_typing_speed_keypress(window_id);
                        }
                    }
                }
                winit::event::Ime::Preedit(text, cursor_range) => {
                    tracing::debug!("IME Preedit: '{}' cursor: {:?}", text, cursor_range);
                    if let Some(window_state) = self.frame_windows.get_by_winit_mut(window_id) {
                        window_state
                            .render
                            .set_ime_preedit(text.clone(), cursor_range);
                        if let Some(target) = window_state.render.cursor.target_cloned() {
                            Self::update_frame_window_ime_cursor_area_if_needed(
                                window_state,
                                &target,
                            );
                        }
                    } else if self.frame_windows.is_primary_winit(window_id) {
                        if let Some(ws) = self.frame_windows.primary_window_mut() {
                            ws.render.set_ime_preedit(text.clone(), cursor_range)
                        };
                        if let Some(target) = self
                            .frame_windows
                            .primary_window()
                            .map_or(&self.cursor_defaults, |ws| &ws.render.cursor)
                            .target_cloned()
                        {
                            self.update_ime_cursor_area_if_needed(&target);
                        }
                    }
                }
            },

            WindowEvent::DragEntered { id, .. } => {
                use winit::data_transfer::TypeHint;
                use winit::event_loop::DndAction;
                if event_loop
                    .data_transfer(id)
                    .is_ok_and(|data| data.has_type(&TypeHint::UriList))
                {
                    let _ = event_loop.set_valid_dnd_actions(id, &[DndAction::Copy]);
                }
            }
            WindowEvent::DragDropped { id, .. } => {
                if let Ok(serial) =
                    event_loop.fetch_data_transfer(id, &winit::data_transfer::TypeHint::UriList)
                {
                    self.pending_file_drops.insert(serial);
                }
            }
            WindowEvent::DataTransferReceived { serial, value, .. } => {
                if self.pending_file_drops.remove(&serial)
                    && let Ok(paths) = value.try_as_file_paths()
                {
                    let paths = paths
                        .into_iter()
                        .filter_map(|path| path.to_str().map(str::to_owned))
                        .collect::<Vec<_>>();
                    if !paths.is_empty() {
                        self.comms.send_input(InputEvent::FileDrop { paths });
                    }
                }
            }

            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let effective_scale = self.comms.pixel_policy.effective_scale(scale_factor);
                if let Some(ws) = self.frame_windows.get_by_winit_mut(window_id) {
                    tracing::info!(
                        "Scale factor changed for frame 0x{:x}: previous_effective={} raw={} effective={}",
                        ws.render.emacs_frame_id,
                        ws.scale_factor(),
                        scale_factor,
                        effective_scale
                    );
                    ws.pending_scale_factor = Some(effective_scale);
                    ws.forget_applied_geometry_hints();
                }
            }

            _ => {}
        }
    }
}
