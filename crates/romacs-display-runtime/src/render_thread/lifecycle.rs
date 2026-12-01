use super::RenderApp;
use super::frame_windows::{FrameLifecycle, NativeTextInputPolicy};
use super::state::{
    RenderGpuContext,
};
use crate::thread_comm::InputEvent;
use romacs_display_protocol::frame_time::EventTime;
use std::sync::Arc;
use winit::event_loop::{ActiveEventLoop, ControlFlow};

impl RenderApp {
    fn collect_monitor_snapshot(
        event_loop: &dyn ActiveEventLoop,
    ) -> Vec<crate::thread_comm::MonitorInfo> {
        let mut monitors = Vec::new();
        for monitor in event_loop.available_monitors() {
            let pos = monitor.position().unwrap_or_default();
            let Some(mode) = monitor.current_video_mode() else {
                continue;
            };
            let size = mode.size();
            let scale = monitor.scale_factor();
            let name = monitor.name().map(|name| name.into_owned());
            let width_mm = if scale > 0.0 {
                (size.width as f64 * 25.4 / (96.0 * scale)) as i32
            } else {
                0
            };
            let height_mm = if scale > 0.0 {
                (size.height as f64 * 25.4 / (96.0 * scale)) as i32
            } else {
                0
            };
            monitors.push(crate::thread_comm::MonitorInfo {
                x: pos.x,
                y: pos.y,
                width: size.width as i32,
                height: size.height as i32,
                scale,
                width_mm,
                height_mm,
                name,
            });
        }
        monitors
    }

    fn refresh_monitor_snapshot(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        emit_change_event: bool,
    ) {
        let snapshot = Self::collect_monitor_snapshot(event_loop);
        let had_snapshot = self.monitors_populated;
        let changed = !had_snapshot || self.last_monitor_snapshot != snapshot;

        if !changed {
            return;
        }

        self.last_monitor_snapshot = snapshot.clone();
        self.monitors_populated = true;

        for monitor in &snapshot {
            tracing::info!(
                "Monitor: {:?} pos=({},{}) size={}x{} scale={} mm={}x{}",
                monitor.name,
                monitor.x,
                monitor.y,
                monitor.width,
                monitor.height,
                monitor.scale,
                monitor.width_mm,
                monitor.height_mm
            );
        }

        if let Some(ref shared) = self.shared_monitors {
            let (ref lock, ref cvar) = **shared;
            if let Ok(mut shared) = lock.lock() {
                *shared = snapshot.clone();
                cvar.notify_all();
            }
        }

        if !had_snapshot || emit_change_event {
            self.comms
                .send_input(InputEvent::MonitorsChanged { monitors: snapshot });
        }
    }

    pub(super) fn handle_resumed(&mut self, event_loop: &dyn ActiveEventLoop) {
        if !self.lifecycle_flags.resumed_seen {
            tracing::info!(
                "Render thread resumed: primary_window_exists={} size={}x{} title={:?}",
                self.frame_windows
                    .primary_window()
                    .and_then(|ws| ws.window())
                    .is_some(),
                self.frame_windows
                    .primary_window()
                    .map_or((0, 0), |ws| ws.native_size())
                    .0,
                self.frame_windows
                    .primary_window()
                    .map_or((0, 0), |ws| ws.native_size())
                    .1,
                self.frame_windows
                    .primary_window()
                    .map(|primary| &primary.chrome().title)
            );
            self.lifecycle_flags.resumed_seen = true;
        }
        let needs_native = self
            .frame_windows
            .primary_window()
            .is_some_and(|ws| !ws.lifecycle.is_active());
        if needs_native && self.gpu_startup.is_none() {
            let (width, height, title, decorations_enabled) = {
                let primary = self.frame_windows.primary_window().unwrap();
                let (w, h) = primary.lifecycle.native_size();
                let chrome = primary.lifecycle.chrome();
                (w, h, chrome.title.clone(), chrome.decorations_enabled)
            };
            let attrs = winit::window::WindowAttributes::default()
                .with_title(&title)
                .with_surface_size(self.comms.pixel_policy.window_size(width, height))
                .with_maximized(self.comms.maximize_primary)
                .with_decorations(decorations_enabled)
                .with_transparent(true);
            let attrs =
                crate::window_chrome::WindowChromeController::prepare(attrs, decorations_enabled);
            let attrs = crate::window_identity::apply_platform_window_identity(attrs, event_loop);

            tracing::info!(
                "Render thread creating primary window: emacs_pixels={}x{} title={:?}",
                width,
                height,
                title
            );
            match event_loop.create_window(attrs).map_err(|error| error.to_string()) {
                Ok(window) => {
                    let window: Arc<dyn winit::window::Window> = Arc::from(window);
                    NativeTextInputPolicy::for_gui_frame().apply_to_window(window.as_ref());

                    if self.clipboard.is_err() {
                        self.clipboard = crate::clipboard::ClipboardService::for_display(
                            event_loop.owned_display_handle(),
                            self.comms.facts_tx.clone(),
                        );
                        if let Err(err) = &self.clipboard {
                            tracing::error!("Failed to initialize clipboard service: {err}");
                        }
                    }

                    let raw_scale_factor = window.scale_factor();
                    let effective_scale = self.comms.pixel_policy.effective_scale(raw_scale_factor);
                    {
                        let primary = self.frame_windows.primary_window_mut().unwrap();
                        if let FrameLifecycle::Pending { scale_factor, .. } = &mut primary.lifecycle
                        {
                            *scale_factor = effective_scale;
                        }
                    }
                    tracing::info!(
                        "Display scale factor: raw={} effective={}",
                        raw_scale_factor,
                        effective_scale
                    );

                    let phys =
                        crate::window_chrome::WindowChromeController::request_initial_content_size(
                            window.as_ref(),
                            decorations_enabled,
                            self.comms.pixel_policy.window_size(width, height)
                                .to_physical(raw_scale_factor),
                        );
                    {
                        let primary = self.frame_windows.primary_window_mut().unwrap();
                        if let FrameLifecycle::Pending {
                            width: pw,
                            height: ph,
                            ..
                        } = &mut primary.lifecycle
                        {
                            *pw = phys.width;
                            *ph = phys.height;
                        }
                    }
                    tracing::info!(
                        "Render thread: window created (physical {}x{})",
                        phys.width,
                        phys.height
                    );

                    let descriptor = crate::wgpu_instance_descriptor_with_display(
                        event_loop.owned_display_handle(),
                    );
                    let proxy = event_loop.create_proxy();
                    match super::gpu_startup::PendingGpu::start(window.clone(), descriptor, proxy, &mut self.gpu_workers) {
                        Ok(pending) => {
                            self.gpu_startup = Some(pending);
                            self.observe_pending_content(phys);
                        }
                        Err(error) => self.startup_error = Some(error),
                    }

                    self.frame_windows
                        .primary_window()
                        .unwrap()
                        .replay_pending_native_state(self.comms.pixel_policy, window.as_ref());
                    self.window_icon.apply(window.as_ref(), &event_loop.owned_display_handle());
                }
                Err(e) => {
                    tracing::error!("Failed to create window: {:?}", e);
                    self.startup_error = Some(e.to_string());
                }
            }
        }

        self.refresh_monitor_snapshot(event_loop, false);
    }

    pub(super) fn handle_about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        // One observation for the whole pass. Everything this pass ages,
        // schedules or services is dated to the same instant, so two windows
        // cannot disagree about what time it is and a deadline cannot be
        // serviced against a clock read taken after the work it gates.
        let now = romacs_display_protocol::frame_time::observe_platform_now();
        super::frame_stats::count(&super::frame_stats::EVENT_LOOP_WAKEUPS);
        if !self.lifecycle_flags.about_to_wait_seen {
            tracing::info!(
                "Render thread entered about_to_wait: primary_window_exists={} frame_windows={}",
                self.frame_windows
                    .primary_window()
                    .and_then(|ws| ws.window())
                    .is_some(),
                self.frame_windows.count()
            );
            self.lifecycle_flags.about_to_wait_seen = true;
        }
        if self.lifecycle_flags.is_shutting_down() {
            self.handle_exiting();
            event_loop.exit();
            return;
        }
        if self.gpu.is_none()
            && self.process_startup_commands() {
                self.handle_exiting();
                event_loop.exit();
                return;
            }
        if let Some(pending) = self.gpu_startup.take() {
            match pending.poll(&event_loop.create_proxy(), &mut self.gpu_workers) {
                Ok(super::gpu_startup::GpuPoll::Pending(pending)) => {
                    self.gpu_startup = Some(pending)
                }
                Ok(super::gpu_startup::GpuPoll::Ready(prepared)) => self.install_wgpu(prepared),
                Err(error) => {
                    self.startup_error = Some(error);
                    if !self.comms.keep_alive_without_frames {
                        event_loop.exit();
                    }
                    return;
                }
            }
        }
        // Device-loss recovery (SHADER_SURFACES.md: user shader hang → TDR):
        // latched by the wgpu device-lost callback, by a streak of
        // consecutive surface-Lost acquisitions, or by the debug simulation
        // command. Rebuild the whole GPU stack before doing anything else
        // with it.
        if let Some(at) = self.device_lost.retry_wait(now) {
            event_loop.set_control_flow(ControlFlow::WaitUntil(at.into_instant()));
            return;
        }
        if self.device_lost.take() {
            if self.process_startup_commands() {
                self.handle_exiting();
                event_loop.exit();
                return;
            }
            self.menu_bar.close();
            let recovered = self.recover_from_device_loss(event_loop);
            // A rebuild can take a while: observe again.
            let now = romacs_display_protocol::frame_time::observe_platform_now();
            if self.device_lost.record_recovery(recovered, now) {
                tracing::error!(
                    "GPU device unrecoverable: {} rebuilds in a row failed",
                    super::device_loss::MAX_FAILED_RECOVERIES
                );
                self.lifecycle_flags
                    .request_shutdown(super::state::RenderShutdownReason::GpuLost);
                self.handle_exiting();
                event_loop.exit();
                return;
            }
            if !recovered {
                // Retry in a second even if nothing else wakes the loop;
                // retry_wait holds earlier wakes off.
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    now.plus(std::time::Duration::from_secs(1)).into_instant(),
                ));
                return;
            }
        }
        // A newly seen validation error may have spoiled a frame: draw
        // every window again from its kept CPU frame.
        if self.device_lost.take_repaint() {
            self.frame_windows.mark_top_level_dirty();
            self.frame_windows
                .for_each_top_level_window(|window_state| window_state.request_redraw());
        }
        if self.gpu.is_none() {
            if self.process_startup_commands() {
                self.handle_exiting();
                event_loop.exit();
                return;
            }
            event_loop.set_control_flow(self.startup_control_flow());
            return;
        }
        self.service_models(now);
        self.refresh_monitor_snapshot(event_loop, true);
        self.complete_pending_scale_changes();
        self.presentation_observer.dispatch_pending();
        if self.process_commands_with_waker(Some(event_loop.create_proxy())) {
            self.handle_exiting();
            event_loop.exit();
            return;
        }

        if self
            .menu_bar
            .owner()
            .is_some_and(|id| self.frame_windows.destroy_pending(id))
        {
            self.menu_bar.close();
        }

        if let Some(gpu) = &self.gpu {
            self.frame_windows.process_creates(
                event_loop,
                &self.comms,
                &mut self.window_icon,
                &gpu.instance,
                &gpu.device,
                &gpu.adapter,
            );
        }
        let destroyed = self.frame_windows.process_destroys();
        for frame_id in &destroyed {
            self.note_models_window_destroyed(*frame_id);
        }
        if self
            .menu_bar
            .owner()
            .is_some_and(|owner| destroyed.contains(&owner))
        {
            self.menu_bar.close();
        }
        if let Some(renderer) = self.renderer.as_mut() {
            for frame_id in destroyed {
                renderer.forget_gpu_budget_frame_window(frame_id);
            }
        }

        self.refresh_frame_state();
        self.synchronize_toolbar_resources();

        // Frame ingestion is the ownership edge for image textures. Publish
        // the newest accepted/queued presentation fence before decode uploads,
        // explicit retirements, or LRU pressure may physically release them.
        self.synchronize_image_residency();

        // Decoder workers cannot wake winit directly. Poll their result channel
        // while work is pending so decoded image metadata and pixels become visible.
        self.process_pending_images();

        // Decoder workers wake this loop only after publishing a control
        // event or replacing their bounded latest-frame slot. Service after
        // frame ingestion so visibility routing sees the newest accepted
        // root/child presentation.
        self.process_video_frames(now);

        self.frame_windows.tick_top_level_cursor_animations(now);

        self.frame_windows
            .tick_top_level_cursor_size_animations(now);

        if self.effects.idle_dim.enabled {
            let idle_dim_config = self.effects.idle_dim.clone();
            self.frame_windows
                .tick_top_level_idle_dim(&idle_dim_config, now);
        } else {
            self.frame_windows.clear_top_level_idle_dim();
        }

        if self.effects.cursor_pulse.enabled && self.effects.cursor_glow.enabled {
            self.frame_windows.mark_top_level_dirty();
        }

        // The busy indicator appears or goes on the last frame, which the
        // evaluator does not repaint while it runs.
        if self.busy_toast.update(now, || self.comms.evaluator_busy_for()) {
            let shown = self.busy_toast.shown();
            self.frame_windows.for_each_top_level_window_mut(|window_state| {
                window_state.render.overlays.busy = shown;
                window_state.render.compositor.dirty = true;
            });
        }
        self.frame_windows.mark_active_top_level_visuals_dirty();

        // Stage 2 of the frame scheduling plan: legacy activity latches are
        // reconciled into the persistent frame coordinator, which owns
        // one-shot redraw requests (coalesced per window) and the loop's
        // wake deadline. Continuous activity is paced at the estimated
        // display cadence instead of a 4 ms poll; new-content demand fires
        // immediately on its first frame after idle.
        self.draw_fresh_scene(now);
        self.declare_frame_demands(now);
        // Service the schedule before arming the wait. A deadline that has
        // come due is work, not a timeout: GNU's timer_check runs every ripe
        // timer and only then yields the pselect wait
        // (keyboard.c:4911-4945 -> process.c:5490). Demands whose producer
        // does not re-declare them every pass -- the bounded Expose retry
        // finish_frame arms after a present produces nothing -- have no other
        // path from deadline to frame, and arming an elapsed WaitUntil returns
        // immediately, so the loop would spin at zero wait forever.
        let mut service = self.frame_coordinator.service_deadlines(now);
        if service.video_service_due {
            // A media deadline may become ripe after the unconditional video
            // service pass near the start of this event-loop iteration. Run
            // the producer again before sleeping so the deadline cannot be
            // consumed without selecting its newly due frame. Servicing at
            // the same scheduler timestamp guarantees that the replacement
            // deadline is either absent or in the future.
            self.process_video_frames(now);
            let reconciled = self.frame_coordinator.service_deadlines(now);
            debug_assert!(
                !reconciled.video_service_due,
                "video service must return no deadline at or before its service time"
            );
            service.redraw.extend(reconciled.redraw);
            service.video_service_due = reconciled.video_service_due;
            service.wake = reconciled.wake;
        }
        for id in &service.redraw {
            super::frame_stats::count(&super::frame_stats::DEADLINE_SERVICED_REDRAWS);
            if let Some(window_state) = self.frame_windows.get(id.0) {
                window_state.request_redraw();
            }
        }
        let mut deadline = match service.wake {
            super::frame_sched::LoopWake::At(at) => Some(at.instant()),
            super::frame_sched::LoopWake::Idle => None,
        };
        // Foreign Wayland feedback can be queued without another winit
        // application event. Drain it on a bounded diagnostics-only wake;
        // do not manufacture a redraw to obtain a presentation receipt.
        if let Some(receipt_poll) = self.presentation_observer.dispatch_deadline(now) {
            let receipt_poll = receipt_poll.into_instant();
            deadline = Some(deadline.map_or(receipt_poll, |d| d.min(receipt_poll)));
        }
        // Model loads, picks and wheel quiet deadlines complete with no
        // further input (design §4.2, §5).
        if let Some(model_wake) = self.model_deadline(now.into_instant()) {
            deadline = Some(deadline.map_or(model_wake, |d| d.min(model_wake)));
        }
        if self.has_pending_images() {
            const IMAGE_DECODE_POLL_INTERVAL: std::time::Duration =
                std::time::Duration::from_millis(16);
            let image_poll = now.plus(IMAGE_DECODE_POLL_INTERVAL).into_instant();
            deadline = Some(deadline.map_or(image_poll, |d| d.min(image_poll)));
        }

        if let Some(animation) = self.service_text_animations(now.into_instant()) {
            deadline = Some(deadline.map_or(animation, |d| d.min(animation)));
        }
        if let Some(busy) = self.busy_toast.deadline() {
            let busy = busy.into_instant();
            deadline = Some(deadline.map_or(busy, |d| d.min(busy)));
        }
        // Last, so the line counts this pass's requests.
        if let Some(stats) = self.stats_lines.service(now) {
            let stats = stats.into_instant();
            deadline = Some(deadline.map_or(stats, |d| d.min(stats)));
        }
        match deadline {
            Some(deadline) => event_loop.set_control_flow(ControlFlow::WaitUntil(deadline)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    /// Draw a scene the evaluator just sent, now. The platform holds a redraw
    /// until the last frame's callback, which a running animation keeps
    /// pending, so a typed character behind a gliding cursor would wait out
    /// the frame for nothing: a commit before the compositor's next frame
    /// replaces the one it has. A key's scene draws whenever the surface
    /// replaces queued images; any other, with the display's slot spent,
    /// takes the platform's pace (`FrameCoordinator::scene_slot_open`). A
    /// redraw already asked for still brings its tick, which this draw has
    /// served (`FrameCoordinator::tick_served_ahead`).
    fn draw_fresh_scene(&mut self, now: EventTime) {
        use super::frame_sched::{Cadence, Damage, DemandReason, FrameDemand, Invalidation, LayerMask, NativeWindowId, SceneArrival};
        use super::state::SceneDraw;
        let SceneDraw::Arrived { input } = self.scene else {
            return;
        };
        let Some(window_state) = self.frame_windows.primary_window() else {
            return;
        };
        let Some(window_id) = window_state.window().map(|window| window.id()) else {
            return;
        };
        let replaces_queued = window_state.lifecycle.native()
            .is_some_and(super::frame_windows::GuiFrameNativeWindowState::replaces_queued_images);
        let id = NativeWindowId(self.frame_windows.primary_event_frame_id());
        if !self.frame_coordinator.scene_slot_open(id, now, SceneArrival { input, replaces_queued }) {
            self.scene = SceneDraw::Waiting;
            window_state.request_redraw();
            return;
        }
        let requested = self.frame_coordinator.request_pending(id);
        self.frame_coordinator.submit_demand(
            id,
            FrameDemand {
                invalidation: Invalidation::RepaintLayers {
                    layers: LayerMask::all(),
                    damage: Damage::FullLayer,
                },
                cadence: Cadence::NextPresentation,
                reason: DemandReason::Redisplay,
            },
            now,
        );
        self.draw_window(window_id);
        if requested && self.scene == SceneDraw::Drawn {
            self.frame_coordinator.tick_served_ahead(id);
        }
    }

    /// Reconcile the legacy activity latches into the persistent frame
    /// coordinator: declare demand for active signals, retract reasons whose
    /// signals ceased, and execute the coordinator's one-shot redraw
    /// requests. Continuous demand is paced at the estimated display cadence
    /// (the plan's bounded synthetic clock); this replaced the legacy 4 ms
    /// active poll.
    fn declare_frame_demands(&mut self, now: EventTime) {
        use super::frame_sched::{
            Cadence, Damage, DemandReason, FrameDemand, Invalidation, LayerMask, NativeWindowId,
            PacingAction,
        };
        const LEGACY_IDLE_POLL: std::time::Duration = std::time::Duration::from_millis(16);
        /// Loop-global demands (idle poll) with no specific frame window.
        /// Compat-only; deleted when poll_when_idle's owners migrate.
        const LOOP_WINDOW: NativeWindowId = NativeWindowId(u64::MAX);

        // The coordinator is keyed by the event frame id: 0 for the primary
        // window before Emacs adopts it, the Emacs frame id afterwards
        // (matching RedrawRequested dispatch).
        let native_window_id = |key: &super::frame_windows::FrameKey| match key {
            super::frame_windows::FrameKey::Pending => NativeWindowId(0),
            super::frame_windows::FrameKey::Adopted(id) => NativeWindowId(*id),
        };
        let legacy_repaint = Invalidation::RepaintLayers {
            layers: LayerMask::all(),
            damage: Damage::FullLayer,
        };

        // Shader-surface signals remain process-wide. Video is
        // presentation-indexed below and never wakes unrelated windows.
        let surfaces_active = self.has_active_shader_surfaces();
        let frame_shader_installed = self
            .renderer
            .as_ref()
            .is_some_and(|renderer| renderer.has_frame_post());
        // Destroyed windows must not keep waking the loop.
        let live: std::collections::HashSet<NativeWindowId> = self
            .frame_windows
            .windows
            .keys()
            .map(&native_window_id)
            .collect();
        self.frame_coordinator
            .prune_windows(|id| id == LOOP_WINDOW || live.contains(&id));

        for (key, window_state) in &self.frame_windows.windows {
            let id = native_window_id(key);
            if window_state.window().is_none() {
                // A window with no native surface cannot render; drop any
                // scheduling state so a stale outstanding-request token or
                // deadline cannot survive to its activation.
                self.frame_coordinator.remove_window(id);
                continue;
            }
            let max_rate = Self::window_max_rate(window_state);
            let dynamic_animation_rate = self.render_policy.dynamic_animation_rate(max_rate);
            let dynamic_effects_allowed = dynamic_animation_rate.is_some();
            let dynamic_animation_rate = dynamic_animation_rate.unwrap_or(max_rate);
            let frame_shader_active = self.render_policy.frame_post_scheduler_active(
                frame_shader_installed,
                window_state.render.compositor.current_frame.is_some()
                    && window_state.render.present_mapping().is_some(),
            );

            // Stage 6: each active render-effect family (and dirty content,
            // cursor animation, and transitions) submits its own typed demand
            // so diagnostics can attribute the demand, rather than one opaque
            // catch-all. All use the same repaint invalidation and cadence, so
            // aggregate behavior is unchanged; only the reason differs.
            let fx = &window_state.render.compositor.renderer_effects;
            let effect_demands = [
                (
                    window_state.has_presentable_dirty_content(),
                    DemandReason::Redisplay,
                    max_rate,
                ),
                (
                    dynamic_effects_allowed && fx.cursor_effects_active(),
                    DemandReason::CursorEffect,
                    dynamic_animation_rate,
                ),
                (
                    dynamic_effects_allowed && fx.window_effects_active(),
                    DemandReason::WindowEffect,
                    dynamic_animation_rate,
                ),
                (
                    dynamic_effects_allowed && fx.text_effects_active(),
                    DemandReason::TextEffect,
                    dynamic_animation_rate,
                ),
                (
                    dynamic_effects_allowed && fx.scroll_effects_active(),
                    DemandReason::ScrollEffect,
                    dynamic_animation_rate,
                ),
                (
                    dynamic_effects_allowed && fx.decorative_effects_active(),
                    DemandReason::DecorativeEffect,
                    dynamic_animation_rate,
                ),
                (
                    dynamic_effects_allowed && fx.transient_effects_active(),
                    DemandReason::TransientEffect,
                    dynamic_animation_rate,
                ),
                (
                    dynamic_effects_allowed && window_state.render.cursor.is_animating(),
                    DemandReason::CursorAnimation,
                    dynamic_animation_rate,
                ),
                (
                    dynamic_effects_allowed
                        && window_state.render.compositor.transitions.has_active(),
                    DemandReason::Transition,
                    dynamic_animation_rate,
                ),
                // A morph is the one animation whose state lives entirely in
                // the compositor rather than in a renderer effect list, so it
                // is invisible to every demand above. Without a standing demand
                // of its own the panes advance only on frames some *other*
                // activity happened to schedule — a cursor blink, an incoming
                // commit — so a `split-window` on an idle frame simply arrives,
                // with a burst of motion in the middle if the cursor happened
                // to blink during it.
                (
                    dynamic_effects_allowed && window_state.render.compositor.layout.wants_frames(),
                    DemandReason::PaneMotion,
                    dynamic_animation_rate,
                ),
                // Child-frame lifecycle animation is the same shape: its state
                // lives in the child-frame manager, invisible to every demand
                // above. Unlike the ambient families it is not gated on
                // dynamic quality -- a fade is a finite burst the user asked
                // for, not standing ambient demand, and it draws the popup's
                // own pixels onto the retained root scene. Sampled at the
                // observed now rather than a presentation tick: a demand check
                // only answers "is it still running", and sampling is
                // monotonic in `now`, so an early sample can at worst retract
                // one poll early -- never report a dead animation alive or
                // extend one that finished.
                (
                    window_state
                        .render
                        .compositor
                        .child_frames
                        .has_active_animation(
                            romacs_display_protocol::frame_time::FrameSample::new(
                                now,
                                std::time::Duration::ZERO,
                            ),
                        ),
                    DemandReason::ChildFrameMotion,
                    max_rate,
                ),
            ];
            let mut action = PacingAction::Sleep;
            for (active, reason, rate) in effect_demands {
                if active {
                    let a = self.frame_coordinator.submit_demand(
                        id,
                        FrameDemand {
                            invalidation: legacy_repaint,
                            cadence: Cadence::MaxRate(rate),
                            reason,
                        },
                        now,
                    );
                    if a == PacingAction::RequestRedraw {
                        action = PacingAction::RequestRedraw;
                    }
                } else {
                    self.frame_coordinator.retract(id, reason);
                }
            }

            // Shader surfaces may cap their animation rate (`:fps`): when they
            // are the demand, throttle the compositor cadence to the max of
            // their caps so an ambient background shader lets the frame idle
            // instead of pinning it at display refresh (battery).
            let surface_rate = if surfaces_active {
                let capped = self.shader_surface_demand_rate(u32::from(max_rate.get()));
                std::num::NonZeroU16::new(capped.min(u32::from(max_rate.get())) as u16)
                    .unwrap_or(max_rate)
            } else {
                max_rate
            };

            for (active, reason, rate) in [
                (surfaces_active, DemandReason::ShaderSurface, surface_rate),
            ] {
                if active {
                    let media_action = self.frame_coordinator.submit_demand(
                        id,
                        FrameDemand {
                            invalidation: legacy_repaint,
                            cadence: Cadence::MaxRate(rate),
                            reason,
                        },
                        now,
                    );
                    if media_action == PacingAction::RequestRedraw {
                        action = PacingAction::RequestRedraw;
                    }
                } else {
                    self.frame_coordinator.retract(id, reason);
                }
            }

            // A full-frame shader samples the retained scene at a new
            // presentation time; editor content and glyph geometry have not
            // changed. Keep that demand compositor-only so animated post
            // processing never rebuilds the scene at display cadence.
            if frame_shader_active {
                let shader_action = self.frame_coordinator.submit_demand(
                    id,
                    FrameDemand {
                        invalidation: Invalidation::CompositeOnly {
                            layers: LayerMask::FRAME_POST,
                        },
                        cadence: Cadence::MaxRate(max_rate),
                        reason: DemandReason::FrameShader,
                    },
                    now,
                );
                if shader_action == PacingAction::RequestRedraw {
                    action = PacingAction::RequestRedraw;
                }
            } else {
                self.frame_coordinator
                    .retract(id, DemandReason::FrameShader);
            }

            // Infinite ambient effect: cursor color cycle animates whenever a
            // cursor exists in a committed frame. Its configured cadence is
            // non-zero in the control-plane type and capped to the display rate
            // at this scheduling boundary; the draw path no longer latches
            // continuation. Policy (Stage 7): unfocused windows pause ambient
            // demand, while hollow cursor visuals do not
            // contribute to the aggregate rate because the cycle cannot change
            // their pixels. Color remains a function of elapsed presentation
            // time, not the number of ticks.
            let cycle_frame = if dynamic_effects_allowed {
                window_state.render.compositor.current_frame.as_deref()
            } else {
                None
            };
            let cycle_action = Self::reconcile_cursor_color_cycle_demand(
                &mut self.frame_coordinator,
                id,
                cycle_frame,
                &self.effects,
                dynamic_animation_rate,
                now,
            );
            if cycle_action == PacingAction::RequestRedraw {
                action = PacingAction::RequestRedraw;
            }

            // A cursor-layer change (a motion step) needs its frame now. It
            // changes only the cursor layer, so it asks for a composite of the
            // retained scene; a content repaint owed on the same pass has
            // already submitted the stronger Redisplay demand above and wins
            // the strongest-invalidation merge.
            if window_state.has_presentable_cursor_change() {
                let cursor_action = self.frame_coordinator.submit_demand(
                    id,
                    FrameDemand {
                        invalidation: Invalidation::CompositeOnly {
                            layers: LayerMask::CURSOR_EFFECTS,
                        },
                        cadence: Cadence::NextPresentation,
                        reason: DemandReason::CursorAnimation,
                    },
                    now,
                );
                if cursor_action == PacingAction::RequestRedraw {
                    action = PacingAction::RequestRedraw;
                }
            }

            if action == PacingAction::RequestRedraw {
                window_state.request_redraw();
            }
        }

        if self.lifecycle_flags.poll_when_idle {
            self.frame_coordinator.submit_demand(
                LOOP_WINDOW,
                FrameDemand {
                    invalidation: legacy_repaint,
                    cadence: Cadence::At(now.plus(LEGACY_IDLE_POLL)),
                    reason: DemandReason::Redisplay,
                },
                now,
            );
        }
    }

    /// Convert a monitor-reported refresh rate into the scheduler's display
    /// limit. A real, low refresh rate is preserved: the limit must never make
    /// an effect run faster than the display can present. Missing or zero
    /// reports fall back to 60 Hz, and implausibly high reports are bounded.
    pub(super) fn display_rate_limit(refresh_rate_millihertz: Option<u32>) -> std::num::NonZeroU16 {
        let hz = refresh_rate_millihertz
            .filter(|millihertz| *millihertz != 0)
            .map(|millihertz| {
                (u64::from(millihertz) / 1_000)
                    .clamp(1, 240)
                    .try_into()
                    .expect("the display-rate bound fits u16")
            })
            .unwrap_or(60);
        std::num::NonZeroU16::new(hz).expect("the display-rate limit is non-zero")
    }

    /// Estimated maximum presentation cadence for a window, derived from the
    /// current monitor and defaulting to 60 Hz when it is unavailable.
    pub(super) fn window_max_rate(
        window_state: &super::frame_windows::GuiFrameWindowState,
    ) -> std::num::NonZeroU16 {
        let reported_millihertz = window_state
            .window()
            .and_then(|window| window.current_monitor())
            .and_then(|monitor| monitor.current_video_mode())
            .and_then(|mode| mode.refresh_rate_millihertz().map(|rate| rate.get()));
        Self::display_rate_limit(reported_millihertz)
    }

    /// Convert the user-facing integer rate into the scheduler's valid rate
    /// domain, never scheduling faster than the target display can present.
    pub(super) fn cursor_color_cycle_rate(
        configured_fps: romacs_display_protocol::FrameRate,
        display_max_rate: std::num::NonZeroU16,
    ) -> std::num::NonZeroU16 {
        let display_hz = u32::from(display_max_rate.get());
        let effective_hz = configured_fps.get().min(display_hz);
        std::num::NonZeroU16::new(effective_hz as u16)
            .expect("a non-zero frame rate capped to a non-zero display rate stays non-zero")
    }

    /// Derive standing cursor-cycle demand from every cursor visual the
    /// renderer will color-cycle. `None` represents no visible cycle work;
    /// otherwise the fastest enabled profile wins and is display-capped.
    pub(super) fn cursor_color_cycle_cadence(
        frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
        global_effects: &romacs_display_protocol::EffectsConfig,
        display_max_rate: std::num::NonZeroU16,
    ) -> Option<std::num::NonZeroU16> {
        frame
            .window_cursors
            .iter()
            .filter(|cursor| !cursor.style.is_hollow())
            .filter_map(|cursor| {
                let cycle = &frame
                    .effective_window_cursor_effects(cursor.window_id, global_effects)
                    .cursor_color_cycle;
                cycle
                    .enabled
                    .then(|| Self::cursor_color_cycle_rate(cycle.fps, display_max_rate))
            })
            .max_by_key(|rate| rate.get())
    }

    /// Translate renderer-visible cursor state into one typed standing demand.
    /// This is the policy seam between visual configuration and the generic
    /// frame coordinator: lifecycle code does not reconstruct the cadence,
    /// invalidation, or diagnostic reason independently.
    pub(super) fn cursor_color_cycle_demand(
        frame: &romacs_display_protocol::frame_glyphs::FrameGlyphBuffer,
        global_effects: &romacs_display_protocol::EffectsConfig,
        display_max_rate: std::num::NonZeroU16,
        window_focused: bool,
    ) -> Option<super::frame_sched::FrameDemand> {
        use super::frame_sched::{Cadence, DemandReason, FrameDemand, Invalidation, LayerMask};

        if !window_focused {
            return None;
        }
        let rate = Self::cursor_color_cycle_cadence(
            frame,
            global_effects,
            display_max_rate,
        )?;
        Some(FrameDemand {
            invalidation: Invalidation::CompositeOnly {
                layers: LayerMask::CURSOR_EFFECTS,
            },
            cadence: Cadence::MaxRate(rate),
            reason: DemandReason::CursorColorCycle,
        })
    }

    /// Atomically reconcile the cursor-cycle producer's standing demand with
    /// the generic coordinator. This is the runtime integration seam: absent,
    /// hollow, disabled, or unfocused cursor state withdraws the
    /// producer; visible cycling state submits its exact typed demand.
    pub(super) fn reconcile_cursor_color_cycle_demand(
        coordinator: &mut super::frame_sched::FrameCoordinator,
        id: super::frame_sched::NativeWindowId,
        frame: Option<&romacs_display_protocol::frame_glyphs::FrameGlyphBuffer>,
        global_effects: &romacs_display_protocol::EffectsConfig,
        display_max_rate: std::num::NonZeroU16,
        now: EventTime,
    ) -> super::frame_sched::PacingAction {
        use super::frame_sched::{DemandReason, PacingAction};

        let demand = frame.and_then(|frame| {
            Self::cursor_color_cycle_demand(
                frame,
                global_effects,
                display_max_rate,
                coordinator.is_focused(id),
            )
        });
        match demand {
            Some(demand) => coordinator.submit_demand(id, demand, now),
            None => {
                coordinator.retract(id, DemandReason::CursorColorCycle);
                PacingAction::Sleep
            }
        }
    }

    pub(super) fn observe_pending_content(&mut self, surface: winit::dpi::PhysicalSize<u32>) {
        if let Some(pending) = &self.gpu_startup {
            let window = pending.window();
            let decorated = self
                .frame_windows
                .primary_window()
                .unwrap()
                .chrome()
                .decorations_enabled;
            let insets = crate::window_chrome::WindowChromeController::insets(window, decorated);
            let content = insets.content_size(surface.width, surface.height);
            let (width, height) = super::state::emacs_pixels_from_window_size(
                content.0,
                content.1,
                self.comms.pixel_policy.effective_scale(window.scale_factor()),
            );
            self.pending_content_size.observe_content(width, height);
        }
    }

    pub(super) fn cancel_gpu_startup(&mut self) {
        if let Some(pending) = self.gpu_startup.take() {
            // While a native window exists these fields track its observed
            // surface. A new creation consumes editor dimensions instead;
            // restore the last usable observation before dropping the window
            // so retries add the next safe area only once. The native window
            // may already be destroyed; do not query its size during teardown.
            if let Some(primary) = self.frame_windows.primary_window_mut()
                && let FrameLifecycle::Pending { width, height, .. } = &mut primary.lifecycle
            {
                *width = self.pending_content_size.width;
                *height = self.pending_content_size.height;
            }
            // The run reports its GPU startup as cancelled.  Only the reply
            // is dropped: the worker's thread stays in `gpu_workers`, joined
            // when the app ends, never left inside a driver at exit.
            self.gpu_startup_cancelled
                .store(true, std::sync::atomic::Ordering::Relaxed);
            drop(pending);
        }
    }

    pub(super) fn handle_exiting(&mut self) {
        // Release pending native surfaces before any display teardown. Workers
        // retain only GPU objects; wgpu-core owns the descriptor's independent
        // OwnedDisplayHandle until its backend instances have been destroyed.
        self.cancel_gpu_startup();
        self.gpu_workers.join_all();
        self.startup_commands.clear();
        // Explicitly drop wgpu resources while the Wayland connection is still alive.
        // Without this, RenderApp's implicit drop happens AFTER the event loop's
        // Wayland display is torn down, causing SEGV in eglTerminate → dri2_teardown_wayland.
        //
        // wgpu uses internal Arc reference counting: the Adapter holds Arc<Instance>,
        // and Device/Surface/Texture objects hold indirect Arc references back to it.
        // Even after .take()'ing all Option fields, other RenderApp fields (transition
        // textures, child frames, etc.) may still hold transitive Arc references that
        // keep the EGL Instance alive until the final implicit drop of RenderApp —
        // at which point the Wayland connection is already torn down.
        //
        // Solution: leak the adapter to prevent eglTerminate from ever running.
        // The OS reclaims all GPU resources on process exit anyway.
        tracing::info!("Event loop exiting, cleaning up GPU resources");

        // Every pane picture settled and every pane scene freed, while the
        // renderer lives.
        self.close_panes();
        self.window_icon.shutdown();
        self.presentation_observer.shutdown();

        // The Wayland clipboard borrows Winit's wl_display. Stop its worker
        // before dropping any native windows or the event-loop connection.
        drop(std::mem::replace(
            &mut self.clipboard,
            Err("display is shutting down".to_owned()),
        ));

        drop(self.renderer.take());
        self.note_models_renderer_lost();
        // Drop adopted primary state (surface holds wl_surface proxy if on Wayland)
        drop(self.frame_windows.take_primary_window());
        // Drop multi-window state (secondary surfaces)
        self.frame_windows.destroy_all();
        // Leak the adapter to prevent eglTerminate crash on Wayland.
        // The adapter's Drop triggers eglTerminate → dri2_teardown_wayland which
        // SEGVs if the Wayland connection is already gone. Since we're exiting,
        // the OS will reclaim all GPU/EGL resources.
        if let Some(gpu) = self.gpu.take() {
            let RenderGpuContext {
                instance,
                adapter,
                device,
                queue,
            } = gpu;
            drop(device);
            drop(queue);
            drop(instance);
            std::mem::forget(adapter);
        }

        tracing::info!("GPU resources cleaned up");
    }
}
