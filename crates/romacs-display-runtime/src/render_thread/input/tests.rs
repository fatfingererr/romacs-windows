use super::*;
use romacs_display_protocol::TransportModifierBit;
use romacs_display_protocol::frame_glyphs::FrameGlyphBuffer;
use romacs_display_protocol::types::Color;
use crate::render_thread::frame_windows::{FrameLifecycle, GuiFrameRenderState};
use crate::render_thread::pointer_events::PointerOwner;
use crate::render_thread::state::PointerCursorIntent;
use romacs_display_protocol::frame_chrome::PresentationId;
use romacs_display_protocol::{FrameRect, PresentedHitIndex, PresentedHitRegion, PresentedRegionKind};
use winit::keyboard::{Key, NamedKey, NativeKey, SmolStr};
use winit::window::ResizeDirection;

#[test]
fn presented_window_resize_cursor_intent_maps_both_axes_and_has_typed_precedence() {
    use romacs_display_protocol::{PresentedRegionKind, PresentedResizeAxis};
    use winit::cursor::CursorIcon;

    assert_eq!(
        PresentedRegionKind::TextBody.resize_axis(),
        None,
        "ordinary presentation regions must not select a resize cursor"
    );
    assert_eq!(
        PointerCursorIntent::resolve(None, PresentedRegionKind::RightDivider.resize_axis(), false,)
            .icon(),
        CursorIcon::EwResize
    );
    assert_eq!(
        PointerCursorIntent::resolve(
            None,
            PresentedRegionKind::BottomDivider.resize_axis(),
            false,
        )
        .icon(),
        CursorIcon::NsResize
    );
    assert_eq!(
        PointerCursorIntent::resolve(
            Some(ResizeDirection::NorthWest),
            Some(PresentedResizeAxis::Horizontal),
            true,
        )
        .icon(),
        CursorIcon::NwResize,
        "native frame-edge resize must take precedence at the outer boundary"
    );
}

/// Build a minimal `RenderApp` suitable for testing `detect_resize_edge`
/// and `titlebar_hit_test`.  Only the fields those methods read are
/// meaningful; everything else is set to harmless defaults.
fn make_test_app(width: u32, height: u32, scale_factor: f64) -> RenderApp {
    make_test_app_with_input(width, height, scale_factor).0
}

fn make_test_app_with_input(
    width: u32,
    height: u32,
    scale_factor: f64,
) -> (RenderApp, crate::thread_comm::EmacsComms) {
    use std::sync::{Arc, Mutex};

    use crate::thread_comm::ThreadComms;

    let comms = ThreadComms::new();
    let (emacs, render) = comms.split();
    let image_metadata = Arc::new(crate::render_thread::ImageRenderState::default());
    let shared_monitors = Arc::new((Mutex::new(Vec::new()), std::sync::Condvar::new()));

    let mut app = RenderApp::new(
        render,
        width,
        height,
        "test".to_string(),
        image_metadata,
        shared_monitors,
        true,
    );
    {
        let primary = app.frame_windows.primary_window_mut().unwrap();
        if let FrameLifecycle::Pending {
            scale_factor: sf, ..
        } = &mut primary.lifecycle
        {
            *sf = scale_factor;
        }
        primary.render.set_surface_state(
            romacs_display_protocol::SurfaceState::from_device_size(
                width,
                height,
                romacs_display_protocol::DeviceScale::new(scale_factor as f32).unwrap(),
            )
            .unwrap(),
        );
    }
    (app, emacs)
}

#[test]
fn stale_root_presentation_does_not_own_newly_exposed_surface_area() {
    let mut app = make_test_app(200, 100, 1.0);
    let window = app.frame_windows.primary_window_mut().unwrap();
    window.render.set_surface_state(
        romacs_display_protocol::SurfaceState::from_device_size(
            200,
            100,
            romacs_display_protocol::DeviceScale::new(1.0).unwrap(),
        )
        .unwrap(),
    );
    let mut stale = FrameGlyphBuffer::with_size(100.0, 50.0);
    stale.presentation_id = PresentationId::new(88);
    window
        .render
        .set_current_frame(Some(stale));

    assert_eq!(
        RenderApp::pointer_owner(window, 150.0, 25.0),
        PointerOwner::Expose {
            frame_id: 0,
            x: 150.0,
            y: 25.0,
        }
    );
    assert!(matches!(
        RenderApp::pointer_owner(window, 75.0, 25.0),
        PointerOwner::Root {
            frame_id: 0,
            x: 75.0,
            y: 25.0,
        }
    ));
}

fn make_test_device() -> Option<wgpu::Device> {
    romacs_renderer_wgpu::gpu_policy::test_gpu::device(&wgpu::DeviceDescriptor {
        label: Some("input test device"),
        ..Default::default()
    })
    .map(|(device, _queue)| device)
}

fn set_test_frame_placement(
    frame: &mut FrameGlyphBuffer,
    frame_id: u64,
    parent_id: u64,
    x: f32,
    y: f32,
    z_order: i32,
) {
    frame.frame_placement = romacs_display_protocol::PresentedFramePlacement::new(
        romacs_display_protocol::DisplayFrameId::new(frame_id),
        frame.presentation_id,
        (parent_id != 0).then(|| romacs_display_protocol::DisplayFrameId::new(parent_id)),
        romacs_display_protocol::ParentFrameRect::new(x, y, frame.width, frame.height).unwrap(),
        z_order,
    );
}

#[test]
fn wheel_input_atomically_carries_its_presented_region() {
    let (mut app, emacs) = make_test_app_with_input(200, 100, 1.0);
    let window_id = winit::window::WindowId::from_raw(1);
    app.frame_windows.primary_winit_id = Some(window_id);

    let window = app.frame_windows.primary_window_mut().unwrap();
    window.render.set_emacs_frame_id(0x42);
    window.render.set_mouse_pos((50.0, 40.0));
    let mut frame = FrameGlyphBuffer::with_size(200.0, 100.0);
    frame.presentation_id = PresentationId::new(91);
    frame
        .install_presented_hit_index(
            PresentedHitIndex::from_parts(
                frame.presentation_id,
                vec![PresentedHitRegion::new(
                    Some(romacs_display_protocol::DisplayWindowId::new(1)),
                    PresentedRegionKind::TextBody,
                    FrameRect::new(0.0, 0.0, 200.0, 100.0).unwrap(),
                    0,
                )],
                vec![],
            )
            .unwrap(),
        )
        .unwrap();
    window
        .render
        .set_current_frame(Some(frame));

    app.handle_mouse_wheel(
        window_id,
        None,
        winit::event::MouseScrollDelta::LineDelta(0.0, -1.0),
        winit::event::TouchPhase::Moved,
    );

    let crate::thread_comm::InputEvent::Tracked { event, .. } = emacs.input_rx.try_recv().unwrap() else {
        panic!("a wheel event carries its arrival");
    };
    assert!(matches!(
        *event,
        crate::thread_comm::InputEvent::PositionedPointer(
            crate::thread_comm::PositionedPointerInput {
                position: crate::thread_comm::PointerPosition {
                    x: 50.0,
                    y: 40.0,
                    target_frame_id: 0x42,
                },
                target: crate::thread_comm::PointerTarget::Presented {
                    presentation: 91,
                    hit: Some(hit),
                },
                action: crate::thread_comm::PointerAction::Scroll {
                    delta: crate::thread_comm::ScrollDelta::Lines { x: 0.0, y: -1.0 },
                    ..
                },
            }
        ) if hit.region().window()
            == Some(romacs_display_protocol::DisplayWindowId::new(1))
    ));
    assert!(emacs.input_rx.try_recv().is_err());
}

#[test]
fn continuous_x11_scroll_reaches_pixel_delivery_at_fractional_and_whole_units() {
    let (mut app, emacs) = make_test_app_with_input(200, 128, 1.0);
    let window_id = winit::window::WindowId::from_raw(1);
    app.frame_windows.primary_winit_id = Some(window_id);
    let window = app.frame_windows.primary_window_mut().unwrap();
    window.render.set_emacs_frame_id(0x42);
    window.render.set_mouse_pos((20.0, 20.0));
    let mut frame = FrameGlyphBuffer::with_size(200.0, 128.0);
    frame.presentation_id = PresentationId::new(91);
    frame
        .install_presented_hit_index(
            PresentedHitIndex::from_parts(
                frame.presentation_id,
                vec![PresentedHitRegion::new(
                    Some(romacs_display_protocol::DisplayWindowId::new(1)),
                    PresentedRegionKind::TextBody,
                    FrameRect::new(0.0, 0.0, 200.0, 64.0).unwrap(),
                    0,
                )],
                vec![],
            )
            .unwrap(),
        )
        .unwrap();
    frame.add_window_info(
        romacs_display_protocol::DisplayWindowId::new(1),
        1,
        1,
        100,
        1000,
        0.0,
        0.0,
        200.0,
        64.0,
        0.0,
        0.0,
        0.0,
        true,
        false,
        16.0,
        String::new(),
    );
    window
        .render
        .set_current_frame(Some(frame));

    for (units, pixels) in [(0.125, 2.0), (1.5, 24.0), (2.75, 44.0)] {
        app.handle_mouse_wheel(
            window_id,
            None,
            winit::event::MouseScrollDelta::ContinuousLineDelta(0.0, -units),
            winit::event::TouchPhase::Moved,
        );
        let event = emacs
            .input_rx
            .try_recv()
            .expect("XI2 motion must reach the pixel command path");
        let crate::thread_comm::InputEvent::Tracked { event, .. } = event else { panic!("a wheel event carries its arrival: {event:?}") };
        assert!(
            matches!(*event, crate::thread_comm::InputEvent::PositionedPointer(crate::thread_comm::PositionedPointerInput { action: crate::thread_comm::PointerAction::Scroll { delta: crate::thread_comm::ScrollDelta::Pixels {x:0.0, y}, .. }, .. }) if y == -pixels)
        );
    }
}

#[test]
fn focus_cancellation_dirties_toolbar_and_compact_only_state() {
    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
    );
    render.pointer_inside = true;
    render.chrome.interaction.toolbar_hovered = Some(1);
    render.chrome.interaction.toolbar_pressed = Some(1);
    render.chrome.interaction.toolbar_press_captured = true;
    render.chrome.interaction.compact_bar_tool_hovered = Some(2);
    render.chrome.interaction.compact_bar_tool_pressed = Some(2);
    render.set_dirty(false);

    render.cancel_pointer_interaction();

    assert!(render.compositor.dirty);
    assert!(!render.pointer_inside);
    assert_eq!(render.chrome.interaction.toolbar_hovered, None);
    assert_eq!(render.chrome.interaction.toolbar_pressed, None);
    assert_eq!(render.chrome.interaction.compact_bar_tool_hovered, None);
    assert_eq!(render.chrome.interaction.compact_bar_tool_pressed, None);
}

#[test]
fn non_root_owner_clears_stale_root_chrome_hover() {
    let mut render = GuiFrameRenderState::new_without_device(
        0x42,
        false,
    );
    render.chrome.interaction.menu_bar_hovered = Some(1);
    render.chrome.interaction.compact_bar_menu_hovered = Some(2);
    render.chrome.interaction.compact_bar_tool_hovered = Some(3);
    render.chrome.interaction.toolbar_hovered = Some(4);

    assert!(RenderApp::suppress_root_chrome_hover(&mut render));
    assert_eq!(render.chrome.interaction.menu_bar_hovered, None);
    assert_eq!(render.chrome.interaction.compact_bar_menu_hovered, None);
    assert_eq!(render.chrome.interaction.compact_bar_tool_hovered, None);
    assert_eq!(render.chrome.interaction.toolbar_hovered, None);
}

#[test]
fn topmost_child_blocks_root_chrome_ownership() {
    let mut app = make_test_app(800, 600, 1.0);
    let render = ensure_primary_frame(&mut app).expect("primary render");
    render.set_emacs_frame_id(0x42);
    let mut root = FrameGlyphBuffer::with_size(800.0, 600.0);
    set_test_frame_placement(&mut root, 0x42, 0, 0.0, 0.0, 0);
    render.set_current_frame(Some(root));
    let mut child = FrameGlyphBuffer::with_size(100.0, 100.0);
    set_test_frame_placement(&mut child, 0x99, 0x42, 0.0, 40.0, 0);
    render.update_child_frame(child);
    let window = app.frame_windows.primary_window().unwrap();

    assert!(matches!(
        RenderApp::pointer_owner(window, 20.0, 56.0),
        PointerOwner::Child { frame_id: 0x99, .. }
    ));
}

#[test]
fn nested_child_ime_cursor_area_uses_presented_root_relative_placement() {
    let mut app = make_test_app(800, 600, 1.0);
    let render = ensure_primary_frame(&mut app).expect("primary render");
    render.set_emacs_frame_id(0x42);

    let mut root = FrameGlyphBuffer::with_size(800.0, 600.0);
    set_test_frame_placement(&mut root, 0x42, 0, 0.0, 0.0, 0);
    render.set_current_frame(Some(root));

    let mut parent = FrameGlyphBuffer::with_size(300.0, 200.0);
    set_test_frame_placement(&mut parent, 0x50, 0x42, 100.0, 80.0, 1);
    assert!(render.update_child_frame(parent));

    let mut nested = FrameGlyphBuffer::with_size(120.0, 80.0);
    set_test_frame_placement(&mut nested, 0x51, 0x50, 15.0, 12.0, 2);
    assert!(render.update_child_frame(nested));

    let area = app.ime_cursor_area_for_target(&crate::render_thread::cursor::CursorTarget::new(9, (7.0, 9.0, 8.0, 16.0), 0x51));

    assert_eq!(
        area,
        crate::render_thread::state::ImeCursorArea {
            x: 122,
            y: 117,
            width: 8,
            height: 16,
        }
    );
}

fn ensure_primary_frame(app: &mut RenderApp) -> Option<&mut GuiFrameRenderState> {
    if app
        .frame_windows
        .primary_window()
        .map(|ws| &ws.render)
        .is_none()
    {
        let device = make_test_device()?;
        let __render = GuiFrameRenderState::new(
            0,
            &device,
            app.frame_windows
                .primary_window()
                .map_or(1.0, |ws| ws.scale_factor()),
            false,
        );
        if let Some(window_state) = app.frame_windows.primary_window_mut() {
            window_state.render = __render;
        }
    }
    app.frame_windows
        .primary_window_mut()
        .map(|ws| &mut ws.render)
}

#[test]
fn frame_chrome_toolbar_origin_comes_from_authoritative_band_bounds() {
    use romacs_display_protocol::frame_chrome::{
        ChromeBandRequest, FrameChrome, FrameChromeContent, FrameChromeKind, FrameSize,
        MenuBarContent, ToolBarContent,
    };

    let mut frame = FrameGlyphBuffer::with_size(800.0, 600.0);
    frame.frame_chrome = FrameChrome::layout(
        FrameSize::new(800.0, 600.0).expect("frame size"),
        vec![
            ChromeBandRequest::new(
                FrameChromeKind::MenuBar,
                19.0,
                FrameChromeContent::MenuBar(MenuBarContent::empty()),
            ),
            ChromeBandRequest::new(
                FrameChromeKind::ToolBar,
                41.0,
                FrameChromeContent::ToolBar(ToolBarContent::empty()),
            ),
        ],
    )
    .expect("frame chrome");

    let bounds = crate::render_thread::render_pass::chrome::frame_chrome_toolbar_bounds(&frame)
        .expect("toolbar band");
    assert_eq!(bounds.y(), 19.0);
    assert_eq!(bounds.height(), 41.0);
}

#[test]
fn chrome_hit_uses_absolute_semantic_hit_regions() {
    use romacs_display_protocol::frame_chrome::{
        BandRect, ChromeAction, ChromeBandRequest, FrameChrome, FrameChromeContent, FrameChromeKind, FrameSize, MenuBarContent, PositionedChromeItem,
        ToolBarContent,
    };
    use romacs_display_protocol::{MenuBarItem, ToolBarItem, ToolBarItemType};

    let menu = MenuBarContent::new(
        vec![
            romacs_display_protocol::frame_chrome::PositionedMenuHeading::measure(
                MenuBarItem {
                    index: 0,
                    label: "File".into(),
                    key: "file".into(),
                },
                8.0,
                18.0,
                0.0,
                |_| romacs_display_protocol::frame_chrome::MenuHeadingText::Cells { width: 48.0 },
            ),
        ],
        Color::WHITE,
        Color::BLACK,
    );
    let tool = ToolBarContent::new(
        vec![PositionedChromeItem::new(
            BandRect::new(5.0, 0.0, 24.0, 34.0).expect("tool bounds"),
            ToolBarItem {
                index: 0,
                key: "open".into(),
                image: None,
                label: String::new(),
                help: String::new(),
                enabled: true,
                selected: false,
                item_type: ToolBarItemType::Button,
                wrap: false,
            },
            ChromeAction::InvokeToolBarItem { index: 0 },
        )],
        Color::WHITE,
        Color::BLACK,
        24,
        5,
    );
    let tab = ChromeBandRequest::new(FrameChromeKind::TabBar, 18.0, FrameChromeContent::TabBar);
    let mut frame = FrameGlyphBuffer::with_size(800.0, 600.0);
    frame.presentation_id = PresentationId::new(9);
    frame.frame_chrome = FrameChrome::layout(
        FrameSize::new(800.0, 600.0).expect("frame size"),
        vec![
            ChromeBandRequest::new(
                FrameChromeKind::MenuBar,
                18.0,
                FrameChromeContent::MenuBar(menu),
            ),
            ChromeBandRequest::new(
                FrameChromeKind::ToolBar,
                34.0,
                FrameChromeContent::ToolBar(tool),
            ),
            tab,
        ],
    )
    .expect("frame chrome");

    assert!(matches!(
        frame_chrome_hit(&frame, 20.0, 30.0),
        Some((ChromeAction::InvokeToolBarItem { index: 0 }, bounds))
            if bounds.y() == 18.0
    ));
    assert!(frame_chrome_hit(&frame, 20.0, 56.0).is_none());
    let mut app = make_test_app(800, 600, 1.0);
    let Some(primary_frame) = ensure_primary_frame(&mut app) else {
        return;
    };
    primary_frame.compositor.current_frame = Some(std::sync::Arc::new(frame));
    assert_eq!(app.toolbar_y_origin(), 18.0);
    assert_eq!(app.toolbar_hit_test(20.0, 30.0), Some(0));
    let hit = app.menu_bar_hit_test(20.0, 10.0).expect("menu hit");
    assert_eq!(hit.index, 0);
    assert_eq!(hit.key, "file");
    assert_eq!(hit.menu_x, 8.0);
    assert_eq!(hit.anchor.x, 8.0);
    assert_eq!(hit.anchor.y, 0.0);
    assert_eq!(hit.anchor.width, 48.0);
    assert_eq!(hit.anchor.height, 18.0);
}

#[test]
fn empty_and_trailing_frame_chrome_space_owns_pointer_input() {
    use romacs_display_protocol::frame_chrome::{
        ChromeBandRequest, CompactBarContent, FrameChrome, FrameChromeContent, FrameChromeKind,
        FrameSize, MenuBarContent,
    };

    let mut frame = FrameGlyphBuffer::with_size(200.0, 100.0);
    frame.frame_chrome = FrameChrome::layout(
        FrameSize::new(200.0, 100.0).expect("frame size"),
        vec![ChromeBandRequest::new(
            FrameChromeKind::CompactBar,
            20.0,
            FrameChromeContent::CompactBar(CompactBarContent::empty()),
        )],
    )
    .expect("empty compact band");

    assert!(frame_chrome_owns_pointer(&frame, 190.0, 10.0));
    assert!(!frame_chrome_owns_pointer(&frame, 190.0, 50.0));

    frame.frame_chrome = FrameChrome::layout(
        FrameSize::new(200.0, 100.0).expect("frame size"),
        vec![ChromeBandRequest::new(
            FrameChromeKind::MenuBar,
            18.0,
            FrameChromeContent::MenuBar(MenuBarContent::empty()),
        )],
    )
    .expect("empty menu band");

    assert!(frame_chrome_owns_pointer(&frame, 190.0, 10.0));
    assert!(!frame_chrome_owns_pointer(&frame, 190.0, 28.0));
}

// ===================================================================
// translate_key — Function keys
// ===================================================================

#[test]
fn translate_key_f1_through_f12() {
    let expected: Vec<(NamedKey, u32)> = vec![
        (NamedKey::F1, 0xffbe),
        (NamedKey::F2, 0xffbf),
        (NamedKey::F3, 0xffc0),
        (NamedKey::F4, 0xffc1),
        (NamedKey::F5, 0xffc2),
        (NamedKey::F6, 0xffc3),
        (NamedKey::F7, 0xffc4),
        (NamedKey::F8, 0xffc5),
        (NamedKey::F9, 0xffc6),
        (NamedKey::F10, 0xffc7),
        (NamedKey::F11, 0xffc8),
        (NamedKey::F12, 0xffc9),
    ];
    for (named, keysym) in expected {
        assert_eq!(
            RenderApp::translate_keysym(&Key::Named(named)),
            keysym,
            "F-key mismatch for {:?}",
            named
        );
    }
}

// ===================================================================
// translate_key — Navigation / editing keys
// ===================================================================

#[test]
fn translate_key_navigation_keys() {
    let cases: Vec<(NamedKey, u32)> = vec![
        (NamedKey::Escape, 0xff1b),
        (NamedKey::Enter, 0xff0d),
        (NamedKey::Tab, 0xff09),
        (NamedKey::Backspace, 0xff08),
        (NamedKey::Delete, 0xffff),
        (NamedKey::Insert, 0xff63),
        (NamedKey::Home, 0xff50),
        (NamedKey::End, 0xff57),
        (NamedKey::PageUp, 0xff55),
        (NamedKey::PageDown, 0xff56),
    ];
    for (named, keysym) in cases {
        assert_eq!(
            RenderApp::translate_keysym(&Key::Named(named)),
            keysym,
            "Navigation key mismatch for {:?}",
            named
        );
    }
}

// ===================================================================
// translate_key — Arrow keys
// ===================================================================

#[test]
fn translate_key_arrow_keys() {
    assert_eq!(
        RenderApp::translate_keysym(&Key::Named(NamedKey::ArrowLeft)),
        0xff51
    );
    assert_eq!(
        RenderApp::translate_keysym(&Key::Named(NamedKey::ArrowUp)),
        0xff52
    );
    assert_eq!(
        RenderApp::translate_keysym(&Key::Named(NamedKey::ArrowRight)),
        0xff53
    );
    assert_eq!(
        RenderApp::translate_keysym(&Key::Named(NamedKey::ArrowDown)),
        0xff54
    );
}

// ===================================================================
// translate_key — Space
// ===================================================================

#[test]
fn translate_key_space() {
    assert_eq!(
        RenderApp::translate_key_input(&Key::Character(" ".into())),
        Some(FrontendKey::Character(' '))
    );
}

// ===================================================================
// translate_key — Other named keys (PrintScreen, ScrollLock, Pause)
// ===================================================================

#[test]
fn translate_key_other_named() {
    assert_eq!(
        RenderApp::translate_keysym(&Key::Named(NamedKey::PrintScreen)),
        0xff61
    );
    assert_eq!(
        RenderApp::translate_keysym(&Key::Named(NamedKey::ScrollLock)),
        0xff14
    );
    assert_eq!(
        RenderApp::translate_keysym(&Key::Named(NamedKey::Pause)),
        0xff13
    );
}

// ===================================================================
// translate_key — Modifier keys should return 0 (suppressed)
// ===================================================================

#[test]
fn translate_key_modifier_keys_suppressed() {
    let modifiers = vec![
        NamedKey::Shift,
        NamedKey::Control,
        NamedKey::Alt,
        NamedKey::Meta,
        NamedKey::CapsLock,
        NamedKey::NumLock,
    ];
    for named in modifiers {
        assert_eq!(
            RenderApp::translate_keysym(&Key::Named(named)),
            0,
            "Modifier {:?} should be suppressed (return 0)",
            named
        );
    }
}

// ===================================================================
// translate_key — Character keys
// ===================================================================

#[test]
fn translate_key_ascii_characters() {
    for ch in 'a'..='z' {
        let key = Key::Character(SmolStr::new(ch.to_string()));
        assert_eq!(
            RenderApp::translate_key_input(&key),
            Some(FrontendKey::Character(ch)),
            "Character key mismatch for '{}'",
            ch
        );
    }
}

#[test]
fn translate_key_digit_characters() {
    for ch in '0'..='9' {
        let key = Key::Character(SmolStr::new(ch.to_string()));
        assert_eq!(
            RenderApp::translate_key_input(&key),
            Some(FrontendKey::Character(ch)),
            "Digit key mismatch for '{}'",
            ch
        );
    }
}

#[test]
fn translate_key_special_characters() {
    for ch in ['!', '@', '#', '/', '-', '=', '[', ']', ';', '\''] {
        let key = Key::Character(SmolStr::new(ch.to_string()));
        assert_eq!(
            RenderApp::translate_key_input(&key),
            Some(FrontendKey::Character(ch)),
            "Special char mismatch for '{}'",
            ch
        );
    }
}

#[test]
fn translate_key_unicode_character() {
    // The toolkit's Unicode scalar must retain character identity.
    let key = Key::Character(SmolStr::new("\u{00e9}")); // e-acute
    assert_eq!(
        RenderApp::translate_key_input(&key),
        Some(FrontendKey::Character('é'))
    );

    let key = Key::Character(SmolStr::new("\u{4e2d}")); // CJK character
    assert_eq!(
        RenderApp::translate_key_input(&key),
        Some(FrontendKey::Character('中'))
    );
}

#[test]
fn translate_key_empty_character_string() {
    let key = Key::Character(SmolStr::new(""));
    assert_eq!(RenderApp::translate_key_input(&key), None);
}

// ===================================================================
// translate_key — Unrecognized / dead keys
// ===================================================================

#[test]
fn translate_key_dead_returns_zero() {
    let key = Key::Dead(None);
    assert_eq!(RenderApp::translate_keysym(&key), 0);
}

#[test]
fn translate_key_unidentified_returns_zero() {
    let key = Key::Unidentified(winit::keyboard::NativeKey::Unidentified);
    assert_eq!(RenderApp::translate_keysym(&key), 0);
}

#[test]
fn translate_committed_text_prefers_uppercase_ascii_without_command_modifiers() {
    assert_eq!(
        RenderApp::translate_committed_text("A", 0),
        Some(vec![FrontendKey::Character('A')])
    );
}

#[test]
fn translate_committed_text_prefers_shifted_punctuation_without_command_modifiers() {
    assert_eq!(
        RenderApp::translate_committed_text("!", 0),
        Some(vec![FrontendKey::Character('!')])
    );
}

#[test]
fn translate_committed_text_ignores_control_only_text() {
    assert_eq!(RenderApp::translate_committed_text("\u{8}", 0), None);
    assert_eq!(RenderApp::translate_committed_text("\r", 0), None);
}

#[test]
fn named_backspace_does_not_use_control_text_path() {
    assert!(!RenderApp::should_use_committed_text(&Key::Named(
        NamedKey::Backspace
    )));
    assert!(!RenderApp::should_use_committed_text(&Key::Named(
        NamedKey::Delete
    )));
    assert!(RenderApp::should_use_committed_text(&Key::Character(
        "x".into()
    )));
}

#[test]
fn translate_committed_text_skips_command_modified_input() {
    assert_eq!(
        RenderApp::translate_committed_text("x", TransportModifierBit::Meta.mask()),
        None
    );
    assert_eq!(
        RenderApp::translate_committed_text("x", TransportModifierBit::Ctrl.mask()),
        None
    );
    assert_eq!(
        RenderApp::translate_committed_text("x", TransportModifierBit::Super.mask()),
        None
    );
}

/// A control-text press is the layout's character, so Ctrl+m is not the
/// RET its byte says; a logical key that is no printable character keeps
/// the byte.
#[test]
fn translate_control_text_is_the_layout_character() {
    let key = |text: &str| Key::Character(text.into());
    assert_eq!(RenderApp::translate_control_text("\u{0e}", &key("n")), Some(FrontendKey::Character('n'))); // C-n
    assert_eq!(RenderApp::translate_control_text("\r", &key("m")), Some(FrontendKey::Character('m')));
    assert_eq!(RenderApp::translate_control_text("\r", &key("M")), Some(FrontendKey::Character('M')));
    assert_eq!(RenderApp::translate_control_text("\u{1b}", &key("[")), Some(FrontendKey::Character('[')));
    assert_eq!(RenderApp::translate_control_text("\r", &key("\r")), Some(FrontendKey::Keysym(0x0d)));
    assert_eq!(RenderApp::translate_control_text("\u{10}", &Key::Named(NamedKey::Enter)), Some(FrontendKey::Keysym(0x10)));
}

#[test]
fn translate_control_text_ignores_printable_and_multi_char_text() {
    let key = Key::Character("n".into());
    assert_eq!(RenderApp::translate_control_text("n", &key), None);
    assert_eq!(RenderApp::translate_control_text("np", &key), None);
    assert_eq!(RenderApp::translate_control_text("", &key), None);
}

// ===================================================================
// detect_resize_edge — decorations enabled (always None)
// ===================================================================

#[test]
fn resize_edge_returns_none_when_decorations_enabled() {
    let app = make_test_app(800, 600, 1.0);
    // Default chrome has decorations_enabled = true
    assert!(
        app.frame_windows
            .primary_window()
            .expect("primary window state")
            .chrome()
            .decorations_enabled
    );
    assert_eq!(app.detect_resize_edge(0.0, 0.0), None);
    assert_eq!(app.detect_resize_edge(400.0, 300.0), None);
}

// ===================================================================
// detect_resize_edge — corners (5px border zone)
// ===================================================================

#[test]
fn resize_edge_top_left_corner() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    assert_eq!(
        app.detect_resize_edge(0.0, 0.0),
        Some(ResizeDirection::NorthWest)
    );
    assert_eq!(
        app.detect_resize_edge(4.9, 4.9),
        Some(ResizeDirection::NorthWest)
    );
}

#[test]
fn resize_edge_top_right_corner() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    // w=800, border=5 => on_right when x >= 795
    assert_eq!(
        app.detect_resize_edge(795.0, 0.0),
        Some(ResizeDirection::NorthEast)
    );
    assert_eq!(
        app.detect_resize_edge(799.0, 4.0),
        Some(ResizeDirection::NorthEast)
    );
}

#[test]
fn resize_edge_bottom_left_corner() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    // h=600, border=5 => on_bottom when y >= 595
    assert_eq!(
        app.detect_resize_edge(0.0, 595.0),
        Some(ResizeDirection::SouthWest)
    );
    assert_eq!(
        app.detect_resize_edge(4.0, 599.0),
        Some(ResizeDirection::SouthWest)
    );
}

#[test]
fn resize_edge_bottom_right_corner() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    assert_eq!(
        app.detect_resize_edge(795.0, 595.0),
        Some(ResizeDirection::SouthEast)
    );
    assert_eq!(
        app.detect_resize_edge(799.0, 599.0),
        Some(ResizeDirection::SouthEast)
    );
}

// ===================================================================
// detect_resize_edge — edges (not corners)
// ===================================================================

#[test]
fn resize_edge_left() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    // Left edge, but not in top or bottom border zone
    assert_eq!(
        app.detect_resize_edge(0.0, 300.0),
        Some(ResizeDirection::West)
    );
    assert_eq!(
        app.detect_resize_edge(4.9, 300.0),
        Some(ResizeDirection::West)
    );
}

#[test]
fn resize_edge_right() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    assert_eq!(
        app.detect_resize_edge(795.0, 300.0),
        Some(ResizeDirection::East)
    );
    assert_eq!(
        app.detect_resize_edge(799.0, 300.0),
        Some(ResizeDirection::East)
    );
}

#[test]
fn resize_edge_top() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    // Top edge, but not in left or right border zone
    assert_eq!(
        app.detect_resize_edge(400.0, 0.0),
        Some(ResizeDirection::North)
    );
    assert_eq!(
        app.detect_resize_edge(400.0, 4.9),
        Some(ResizeDirection::North)
    );
}

#[test]
fn resize_edge_bottom() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    assert_eq!(
        app.detect_resize_edge(400.0, 595.0),
        Some(ResizeDirection::South)
    );
    assert_eq!(
        app.detect_resize_edge(400.0, 599.0),
        Some(ResizeDirection::South)
    );
}

// ===================================================================
// detect_resize_edge — interior (no edge)
// ===================================================================

#[test]
fn resize_edge_interior_returns_none() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    // Center of the window — well inside border zone
    assert_eq!(app.detect_resize_edge(400.0, 300.0), None);
    // Just inside each border
    assert_eq!(app.detect_resize_edge(5.0, 5.0), None);
    assert_eq!(app.detect_resize_edge(794.9, 594.9), None);
}

// ===================================================================
// detect_resize_edge — boundary values at exactly the border threshold
// ===================================================================

#[test]
fn resize_edge_boundary_exact() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    // x=5.0 is NOT on_left (on_left requires x < 5.0)
    assert_eq!(app.detect_resize_edge(5.0, 300.0), None);
    // x=4.999... is still on_left
    assert_eq!(
        app.detect_resize_edge(4.999, 300.0),
        Some(ResizeDirection::West)
    );
    // y=5.0 is NOT on_top
    assert_eq!(app.detect_resize_edge(300.0, 5.0), None);
    // x=795.0 IS on_right (on_right requires x >= 795.0)
    assert_eq!(
        app.detect_resize_edge(795.0, 300.0),
        Some(ResizeDirection::East)
    );
    // x=794.9 is NOT on_right
    assert_eq!(app.detect_resize_edge(794.9, 300.0), None);
    // y=595.0 IS on_bottom
    assert_eq!(
        app.detect_resize_edge(300.0, 595.0),
        Some(ResizeDirection::South)
    );
    // y=594.9 is NOT on_bottom
    assert_eq!(app.detect_resize_edge(300.0, 594.9), None);
}

// ===================================================================
// detect_resize_edge — small window where border zones might overlap
// ===================================================================

#[test]
fn resize_edge_small_window() {
    let mut app = make_test_app(10, 10, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    // At (0,0) — top-left corner (left and top overlap)
    assert_eq!(
        app.detect_resize_edge(0.0, 0.0),
        Some(ResizeDirection::NorthWest)
    );
    // At (9,9) — bottom-right corner
    assert_eq!(
        app.detect_resize_edge(9.0, 9.0),
        Some(ResizeDirection::SouthEast)
    );
    // At (5,5) — the center, which is also exactly at the border threshold
    // on_left = 5 < 5 = false, on_right = 5 >= 5 = true
    // on_top = 5 < 5 = false, on_bottom = 5 >= 5 = true
    assert_eq!(
        app.detect_resize_edge(5.0, 5.0),
        Some(ResizeDirection::SouthEast)
    );
}

// ===================================================================
// titlebar_hit_test — decorations enabled (always 0)
// ===================================================================

#[test]
fn titlebar_returns_zero_when_decorations_enabled() {
    let app = make_test_app(800, 600, 1.0);
    assert!(
        app.frame_windows
            .primary_window()
            .expect("primary window state")
            .chrome()
            .decorations_enabled
    );
    assert_eq!(app.titlebar_hit_test(0.0, 0.0), 0);
    assert_eq!(app.titlebar_hit_test(400.0, 10.0), 0);
}

// ===================================================================
// titlebar_hit_test — zero titlebar height (always 0)
// ===================================================================

#[test]
fn titlebar_returns_zero_when_height_is_zero() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 0.0;
    assert_eq!(app.titlebar_hit_test(400.0, 10.0), 0);
}

#[test]
fn titlebar_returns_zero_when_height_is_negative() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = -5.0;
    assert_eq!(app.titlebar_hit_test(400.0, 0.0), 0);
}

// ===================================================================
// titlebar_hit_test — below title bar (always 0)
// ===================================================================

#[test]
fn titlebar_returns_zero_below_titlebar() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 30.0;
    // y >= titlebar_height means below
    assert_eq!(app.titlebar_hit_test(400.0, 30.0), 0);
    assert_eq!(app.titlebar_hit_test(400.0, 100.0), 0);
}

// ===================================================================
// titlebar_hit_test — button areas
// Window width (logical) = 800 / 1.0 = 800.  btn_w = 46.
//   close:    x >= 800-46  = 754
//   maximize: x >= 800-92  = 708  and x < 754
//   minimize: x >= 800-138 = 662  and x < 708
//   drag:     x < 662
// ===================================================================

#[test]
fn titlebar_close_button() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 30.0;
    assert_eq!(app.titlebar_hit_test(754.0, 15.0), 2);
    assert_eq!(app.titlebar_hit_test(799.0, 0.0), 2);
}

#[test]
fn titlebar_maximize_button() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 30.0;
    assert_eq!(app.titlebar_hit_test(708.0, 15.0), 3);
    assert_eq!(app.titlebar_hit_test(753.9, 15.0), 3);
}

#[test]
fn titlebar_minimize_button() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 30.0;
    assert_eq!(app.titlebar_hit_test(662.0, 15.0), 4);
    assert_eq!(app.titlebar_hit_test(707.9, 15.0), 4);
}

#[test]
fn titlebar_drag_area() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 30.0;
    assert_eq!(app.titlebar_hit_test(0.0, 15.0), 1);
    assert_eq!(app.titlebar_hit_test(300.0, 15.0), 1);
    assert_eq!(app.titlebar_hit_test(661.9, 15.0), 1);
}

// ===================================================================
// titlebar_hit_test — with scale_factor > 1
// Logical width = physical_width / scale_factor = 1600 / 2.0 = 800
// So button positions in logical pixels are the same as the 800px case.
// ===================================================================

#[test]
fn titlebar_with_scale_factor() {
    let mut app = make_test_app(1600, 1200, 2.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 30.0;
    // Logical width = 1600/2.0 = 800
    // close_x = 800-46 = 754, max_x = 708, min_x = 662
    assert_eq!(app.titlebar_hit_test(760.0, 10.0), 2); // close
    assert_eq!(app.titlebar_hit_test(720.0, 10.0), 3); // maximize
    assert_eq!(app.titlebar_hit_test(670.0, 10.0), 4); // minimize
    assert_eq!(app.titlebar_hit_test(100.0, 10.0), 1); // drag
}

// ===================================================================
// titlebar_hit_test — boundary between buttons
// ===================================================================

#[test]
fn titlebar_button_boundaries() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 30.0;
    // Exact boundary: close_x = 754
    assert_eq!(app.titlebar_hit_test(754.0, 15.0), 2); // close
    assert_eq!(app.titlebar_hit_test(753.9, 15.0), 3); // maximize (just left of close)
    // Exact boundary: max_x = 708
    assert_eq!(app.titlebar_hit_test(708.0, 15.0), 3); // maximize
    assert_eq!(app.titlebar_hit_test(707.9, 15.0), 4); // minimize (just left of maximize)
    // Exact boundary: min_x = 662
    assert_eq!(app.titlebar_hit_test(662.0, 15.0), 4); // minimize
    assert_eq!(app.titlebar_hit_test(661.9, 15.0), 1); // drag (just left of minimize)
}

// ===================================================================
// titlebar_hit_test — y boundary at titlebar_height
// ===================================================================

#[test]
fn titlebar_y_boundary() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 30.0;
    // Just inside (y=29.9 < 30.0)
    assert_eq!(app.titlebar_hit_test(100.0, 29.9), 1);
    // Exactly at boundary (y=30.0 >= 30.0)
    assert_eq!(app.titlebar_hit_test(100.0, 30.0), 0);
}

// ===================================================================
// titlebar_hit_test — custom titlebar height
// ===================================================================

#[test]
fn titlebar_custom_height() {
    let mut app = make_test_app(800, 600, 1.0);
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .decorations_enabled = false;
    app.frame_windows
        .primary_window_mut()
        .expect("primary window state")
        .chrome_mut()
        .titlebar_height = 50.0;
    // y=49 is in the titlebar
    assert_eq!(app.titlebar_hit_test(100.0, 49.0), 1);
    // y=50 is below
    assert_eq!(app.titlebar_hit_test(100.0, 50.0), 0);
}

// ===================================================================
// TITLEBAR_BUTTON_WIDTH constant
// ===================================================================

#[test]
fn titlebar_button_width_constant() {
    assert_eq!(RenderApp::TITLEBAR_BUTTON_WIDTH, 46.0);
}

// ===================================================================
// translate_key — keys outside the old F1-F12 / navigation table
//
// GNU names whatever the backend reports (keyboard.c `modify_event_symbol`:
// system-key-alist -> the toolkit's keysym name -> a synthesized `key-N`), so
// a key no table listed is still a bindable event rather than a silent gap.
// ===================================================================

/// F13-F35: winit's `NamedKey` carries them and the X11 keysym block is
/// contiguous from XK_F13 (0xffca) to XK_F35 (0xffe0).
#[test]
fn translate_key_f13_through_f35() {
    let expected: Vec<(NamedKey, u32)> = vec![
        (NamedKey::F13, 0xffca),
        (NamedKey::F14, 0xffcb),
        (NamedKey::F15, 0xffcc),
        (NamedKey::F16, 0xffcd),
        (NamedKey::F17, 0xffce),
        (NamedKey::F18, 0xffcf),
        (NamedKey::F19, 0xffd0),
        (NamedKey::F20, 0xffd1),
        (NamedKey::F21, 0xffd2),
        (NamedKey::F22, 0xffd3),
        (NamedKey::F23, 0xffd4),
        (NamedKey::F24, 0xffd5),
        (NamedKey::F25, 0xffd6),
        (NamedKey::F26, 0xffd7),
        (NamedKey::F27, 0xffd8),
        (NamedKey::F28, 0xffd9),
        (NamedKey::F29, 0xffda),
        (NamedKey::F30, 0xffdb),
        (NamedKey::F31, 0xffdc),
        (NamedKey::F32, 0xffdd),
        (NamedKey::F33, 0xffde),
        (NamedKey::F34, 0xffdf),
        (NamedKey::F35, 0xffe0),
    ];
    for (named, keysym) in expected {
        assert_eq!(
            RenderApp::translate_keysym(&Key::Named(named)),
            keysym,
            "{named:?}"
        );
    }
}

/// The 0xff65-0xff69 misc-function band, which GNU spells `undo`, `redo`,
/// `menu`, `find` and `cancel`.
#[test]
fn translate_key_misc_function_band() {
    let expected: Vec<(NamedKey, u32)> = vec![
        (NamedKey::Undo, 0xff65),
        (NamedKey::Redo, 0xff66),
        (NamedKey::ContextMenu, 0xff67),
        (NamedKey::Find, 0xff68),
        (NamedKey::Cancel, 0xff69),
    ];
    for (named, keysym) in expected {
        assert_eq!(
            RenderApp::translate_keysym(&Key::Named(named)),
            keysym,
            "{named:?}"
        );
    }
}

/// The XF86 band: what the XF86Back/XF86Forward/XF86Copy keys arrive as on
/// X11/Wayland, and what GNU binds as `<XF86Back>`.
#[test]
fn translate_key_xf86_band() {
    let expected: Vec<(NamedKey, u32)> = vec![
        (NamedKey::BrowserBack, 0x1008ff26),
        (NamedKey::BrowserForward, 0x1008ff27),
        (NamedKey::Copy, 0x1008ff57),
        (NamedKey::Cut, 0x1008ff58),
        (NamedKey::Paste, 0x1008ff6d),
    ];
    for (named, keysym) in expected {
        assert_eq!(
            RenderApp::translate_keysym(&Key::Named(named)),
            keysym,
            "{named:?}"
        );
    }
}

/// A key no table names still carries an identity, so it stays bindable:
/// X11/Wayland hand over the raw keysym.
#[test]
fn translate_key_keeps_unmapped_native_keys() {
    assert_eq!(
        RenderApp::translate_keysym(&Key::Unidentified(NativeKey::Xkb(0x1008ff50))),
        0x1008ff50,
        "the raw keysym is the identity"
    );
}

/// Modifiers are not key events — they arrive through `ModifiersChanged` — and
/// the mapping says so with an arm of its own instead of relying on an
/// unlisted key falling through to zero.  `Hyper` is in the list because
/// winit's xkb keymap still delivers it for Hyper_L/R even though the spec
/// calls it legacy (see the arm's own note).
#[allow(deprecated)]
#[test]
fn translate_key_suppresses_modifiers() {
    for modifier in [
        NamedKey::Shift,
        NamedKey::Control,
        NamedKey::Alt,
        NamedKey::CapsLock,
        NamedKey::Hyper,
    ] {
        assert_eq!(
            RenderApp::translate_keysym(&Key::Named(modifier)),
            0,
            "{modifier:?}"
        );
    }
}

/// Every other `NamedKey` winit's xkb keymap can produce: the media, launch,
/// browser, mail, power, IME, 3270 and ISO group families.  The values come
/// from inverting that keymap, so each is the keysym an X11 or Wayland backend
/// hands GNU, and the trailing comment is the symbol the key becomes.  With
/// these, nothing winit can name reaches the "no keysym mapping yet" log.
#[test]
fn translate_key_names_the_media_launch_and_ime_families() {
    for (key, expected) in [
        (NamedKey::AllCandidates, 0x00ff3d),         // MultipleCandidate
        (NamedKey::Alphanumeric, 0x00ff2f),          // eisu-shift
        (NamedKey::Attn, 0x00fd0e),                  // 3270_Attn
        (NamedKey::AudioVolumeDown, 0x1008ff11),     // XF86AudioLowerVolume
        (NamedKey::AudioVolumeMute, 0x1008ff12),     // XF86AudioMute
        (NamedKey::AudioVolumeUp, 0x1008ff13),       // XF86AudioRaiseVolume
        (NamedKey::BrightnessDown, 0x1008ff03),      // XF86MonBrightnessDown
        (NamedKey::BrightnessUp, 0x1008ff02),        // XF86MonBrightnessUp
        (NamedKey::BrowserFavorites, 0x1008ff30),    // XF86Favorites
        (NamedKey::BrowserHome, 0x1008ff18),         // XF86HomePage
        (NamedKey::BrowserRefresh, 0x1008ff29),      // XF86Refresh
        (NamedKey::BrowserSearch, 0x1008ff1b),       // XF86Search
        (NamedKey::Clear, 0x00ff0b),                 // clear
        (NamedKey::Close, 0x1008ff56),               // XF86Close
        (NamedKey::CodeInput, 0x00ff37),             // Codeinput
        (NamedKey::Compose, 0x00ff20),               // Multi_key
        (NamedKey::Convert, 0x00ff23),               // henkan
        (NamedKey::CrSel, 0x00fd1c),                 // 3270_CursorSelect
        (NamedKey::Eject, 0x1008ff2c),               // XF86Eject
        (NamedKey::EraseEof, 0x00fd06),              // 3270_EraseEOF
        (NamedKey::ExSel, 0x00fd1b),                 // 3270_ExSelect
        (NamedKey::Execute, 0x00ff62),               // execute
        (NamedKey::GroupFirst, 0x00fe0c),            // key-12
        (NamedKey::GroupLast, 0x00fe0e),             // key-14
        (NamedKey::GroupNext, 0x00fe08),             // key-8
        (NamedKey::GroupPrevious, 0x00fe0a),         // key-10
        (NamedKey::Hankaku, 0x00ff29),               // hankaku
        (NamedKey::Help, 0x00ff6a),                  // help
        (NamedKey::Hibernate, 0x1008ffa8),           // XF86Hibernate
        (NamedKey::Hiragana, 0x00ff25),              // hiragana
        (NamedKey::HiraganaKatakana, 0x00ff27),      // hiragana-katakana
        (NamedKey::KanaMode, 0x00ff2d),              // kana-lock
        (NamedKey::KanjiMode, 0x00ff21),             // kanji
        (NamedKey::LaunchApplication1, 0x1008ff33),  // XF86MyComputer
        (NamedKey::LaunchApplication2, 0x1008ff1d),  // XF86Calculator
        (NamedKey::LaunchCalendar, 0x1008ff20),      // XF86Calendar
        (NamedKey::LaunchMail, 0x1008ff19),          // XF86Mail
        (NamedKey::LaunchMediaPlayer, 0x1008ff87),   // XF86Video
        (NamedKey::LaunchMusicPlayer, 0x1008ff92),   // XF86Music
        (NamedKey::LaunchPhone, 0x1008ff6e),         // XF86Phone
        (NamedKey::LaunchScreenSaver, 0x1008ff2d),   // XF86ScreenSaver
        (NamedKey::LaunchSpreadsheet, 0x1008ff5c),   // XF86Excel
        (NamedKey::LaunchWebBrowser, 0x1008ff2e),    // XF86WWW
        (NamedKey::LaunchWebCam, 0x1008ff8f),        // XF86WebCam
        (NamedKey::LaunchWordProcessor, 0x1008ff89), // XF86Word
        (NamedKey::LogOff, 0x1008ff61),              // XF86LogOff
        (NamedKey::MailForward, 0x1008ff90),         // XF86MailForward
        (NamedKey::MailReply, 0x1008ff72),           // XF86Reply
        (NamedKey::MailSend, 0x1008ff7b),            // XF86Send
        (NamedKey::MediaAudioTrack, 0x1008ff9b),     // XF86AudioCycleTrack
        (NamedKey::MediaFastForward, 0x1008ff97),    // XF86AudioForward
        (NamedKey::MediaPause, 0x1008ff31),          // XF86AudioPause
        (NamedKey::MediaPlay, 0x1008ff14),           // XF86AudioPlay
        (NamedKey::MediaRecord, 0x1008ff1c),         // XF86AudioRecord
        (NamedKey::MediaRewind, 0x1008ff3e),         // XF86AudioRewind
        (NamedKey::MediaStop, 0x1008ff15),           // XF86AudioStop
        (NamedKey::MediaTrackNext, 0x1008ff17),      // XF86AudioNext
        (NamedKey::MediaTrackPrevious, 0x1008ff16),  // XF86AudioPrev
        (NamedKey::ModeChange, 0x00ff7e),            // Mode_switch
        (NamedKey::New, 0x1008ff68),                 // XF86New
        (NamedKey::NonConvert, 0x00ff22),            // muhenkan
        (NamedKey::Open, 0x1008ff6b),                // XF86Open
        (NamedKey::Play, 0x00fd16),                  // 3270_Play
        (NamedKey::Power, 0x1008ff21),               // XF86PowerDown
        (NamedKey::PreviousCandidate, 0x00ff3e),     // PreviousCandidate
        (NamedKey::RandomToggle, 0x1008ff99),        // XF86AudioRandomPlay
        (NamedKey::Romaji, 0x00ff24),                // romaji
        (NamedKey::Save, 0x1008ff77),                // XF86Save
        (NamedKey::Select, 0x00ff60),                // select
        (NamedKey::SingleCandidate, 0x00ff3c),       // SingleCandidate
        (NamedKey::SpellCheck, 0x1008ff7c),          // XF86Spell
        (NamedKey::SplitScreenToggle, 0x1008ff7d),   // XF86SplitScreen
        (NamedKey::Standby, 0x1008ff10),             // XF86Standby
        (NamedKey::Subtitle, 0x1008ff9a),            // XF86Subtitle
        (NamedKey::VideoModeNext, 0x1008fe22),       // XF86Next_VMode
        (NamedKey::WakeUp, 0x1008ff2b),              // XF86WakeUp
        (NamedKey::Zenkaku, 0x00ff28),               // zenkaku
        (NamedKey::ZenkakuHankaku, 0x00ff2a),        // zenkaku-hankaku
        (NamedKey::ZoomIn, 0x1008ff8b),              // XF86ZoomIn
        (NamedKey::ZoomOut, 0x1008ff8c),             // XF86ZoomOut
    ] {
        assert_eq!(
            RenderApp::translate_keysym(&Key::Named(key)),
            expected,
            "{key:?}"
        );
    }
}

/// A pointer over a `(surface :id ID ...)` glyph names the surface and the
/// place in it in device pixels from its top-left, what a page's producer
/// lays its pixels out in: at scale 2, 20 × 10 logical pixels in is 40 × 20.
#[test]
fn a_pointer_over_a_surface_says_where_in_it_in_device_pixels() {
    use romacs_display_protocol::types::{Color, DisplayFrameId};
    let mut app = make_test_app(800, 600, 2.0);
    let window = app.frame_windows.primary_window_mut().unwrap();
    window.render.set_emacs_frame_id(0x42);
    let mut frame = FrameGlyphBuffer::with_size(800.0, 600.0);
    frame.set_frame_identity(DisplayFrameId::new(0x42), DisplayFrameId::new(0), 0.0, 0.0, 0, false, 0.0, Color::BLACK, false, 1.0);
    frame.presentation_id = PresentationId::new(5);
    frame.add_surface(romacs_display_protocol::SurfaceId::new(9), 240.0, 20.0, 80.0, 40.0);
    window.render.set_current_frame(Some(frame));
    let window = app.frame_windows.primary_window().unwrap();
    assert_eq!(RenderApp::surface_at_window_point(window, 260.0, 30.0), Some((9, 40.0, 20.0)));
    assert_eq!(RenderApp::surface_at_window_point(window, 10.0, 10.0), None, "no surface there");
    assert_eq!(RenderApp::surface_target_for_frame_window(&window.render, 0x42, 260.0, 30.0), Some((9, 0.25, 0.25)), "the shader's fraction, as before");
}

/// A press over a `(surface :id ID ...)` glyph reaches the evaluator in the
/// frame's logical pixels at any scale: the device position divided by the
/// window's scale factor. The evaluator's posn for that point names the
/// surface and the place in it in those pixels (romacs-vm's
/// `tests/surface_pointer.rs`); the producer's device pixels are
/// `surface_at_window_point`'s.
#[test]
fn a_press_over_a_surface_reaches_the_evaluator_in_logical_pixels_at_any_scale() {
    use romacs_display_protocol::types::DisplayFrameId;
    use winit::dpi::PhysicalPosition;
    use winit::event::{ElementState, MouseButton};
    for scale in [1.0_f32, 2.0] {
        let (mut app, emacs) = make_test_app_with_input(800, 600, f64::from(scale));
        let window_id = winit::window::WindowId::from_raw(1);
        app.frame_windows.primary_winit_id = Some(window_id);
        let window = app.frame_windows.primary_window_mut().unwrap();
        window.render.set_emacs_frame_id(0x42);
        let mut frame = FrameGlyphBuffer::with_size(800.0, 600.0);
        frame.set_frame_identity(DisplayFrameId::new(0x42), DisplayFrameId::new(0), 0.0, 0.0, 0, false, 0.0, Color::BLACK, false, 1.0);
        frame.presentation_id = PresentationId::new(5);
        frame.add_surface(romacs_display_protocol::SurfaceId::new(9), 240.0, 20.0, 80.0, 40.0);
        frame
            .install_presented_hit_index(
                PresentedHitIndex::from_parts(
                    frame.presentation_id,
                    vec![PresentedHitRegion::new(
                        Some(romacs_display_protocol::DisplayWindowId::new(1)),
                        PresentedRegionKind::TextBody,
                        FrameRect::new(0.0, 0.0, 800.0, 600.0).unwrap(),
                        0,
                    )],
                    vec![],
                )
                .unwrap(),
            )
            .unwrap();
        window.render.set_current_frame(Some(frame));

        app.handle_cursor_moved(window_id, PhysicalPosition::new(f64::from(260.0 * scale), f64::from(30.0 * scale)));
        app.handle_mouse_input(window_id, ElementState::Pressed, MouseButton::Left);
        let presses: Vec<_> = std::iter::from_fn(|| emacs.input_rx.try_recv().ok())
            .map(|event| match event {
                crate::thread_comm::InputEvent::Tracked { event, .. } => *event,
                event => event,
            })
            .filter_map(|event| match event {
                crate::thread_comm::InputEvent::PositionedPointer(input)
                    if matches!(input.action, crate::thread_comm::PointerAction::Button { pressed: true, .. }) =>
                {
                    Some((input.position.x, input.position.y))
                }
                _ => None,
            })
            .collect();
        assert_eq!(presses, [(260.0, 30.0)], "at scale {scale}");
        let window = app.frame_windows.primary_window().unwrap();
        let device = RenderApp::surface_at_window_point(window, 260.0, 30.0);
        assert_eq!(device, Some((9, 20.0 * scale, 10.0 * scale)), "at scale {scale}");
    }
}
