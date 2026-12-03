use super::*;

fn viewport() -> Viewport { Viewport { width: 1280, height: 720, scale: 1.5 } }

#[test]
fn every_request_reads_back() {
    let requests = [
        Request::Open { page: 1, url: "https://example.org/".into(), viewport: viewport(), hidden: true },
        Request::Navigate { page: 2, url: "about:blank".into() },
        Request::Go { page: 3, go: Go::Reload },
        Request::Resize { page: 4, viewport: viewport() },
        Request::Hidden { page: 5, hidden: false },
        Request::Focus { page: 6, focused: true },
        Request::Call { page: 7, request: 9, method: "Runtime.evaluate".into(), params: r#"{"expression":"1"}"#.into() },
        Request::Close { page: 8 },
        Request::Shutdown,
    ];
    for request in requests {
        let (kind, payload) = request.encode();
        assert_eq!(Request::decode(kind, &payload), Ok(Some(request)));
    }
}

#[test]
fn every_push_reads_back() {
    let state = PageState { url: "https://example.org/".into(), title: "Example".into(), loading: true, progress: 0.5, can_go_back: true, can_go_forward: false, editable_focus: true };
    let pushes = [
        Push::Ready { cef: "158.0.6".into(), chromium: "158.0.8127.89".into(), api: 15100 },
        Push::State { page: 1, state },
        Push::Event { page: 1, event: PageEvent::LoadFinished, status: 200 },
        Push::Reply { request: 4, ok: false, result: "no such node".into() },
        Push::Closed { page: 1 },
    ];
    for push in pushes {
        let (kind, payload) = push.encode();
        assert_eq!(Push::decode(kind, &payload), Ok(Some(push)));
    }
}

#[test]
fn an_unknown_kind_is_skipped_and_a_short_one_is_an_error() {
    assert_eq!(Request::decode(99, &[]), Ok(None));
    assert_eq!(Push::decode(99, &[]), Ok(None));
    let (kind, payload) = Request::Navigate { page: 2, url: "about:blank".into() }.encode();
    assert_eq!(Request::decode(kind, &payload[..payload.len() - 1]), Err(Error::Truncated));
}

#[test]
fn a_paint_reads_back_and_refuses_too_many_planes() {
    let paint = frame::Paint {
        page: 3,
        seq: 41,
        width: 1920,
        height: 1080,
        format: 0x3432_5241,
        modifier: 0x0200_0000_1234_5678,
        planes: vec![frame::Plane { stride: 7680, offset: 0, size: 8_294_400 }, frame::Plane { stride: 256, offset: 8_294_400, size: 65_536 }],
    };
    assert_eq!(frame::Paint::decode(&paint.encode()), Ok(paint.clone()));
    let mut bytes = paint.encode();
    bytes[36] = 5;
    assert_eq!(frame::Paint::decode(&bytes), Err(Error::Truncated));
    assert_eq!(frame::read_ack(&frame::ack(3, 41)), Ok((3, 41)));
}
