use super::{FacePaint, clip_glyph_quad, clip_new_rect_vertices, clip_new_rounded_vertices};
use crate::vertex::{GlyphVertex, RectVertex, RoundedRectVertex};
use romacs_display_protocol::{Color, ColorStop, Face, FaceId, Gradient};

#[test]
fn partial_box_clip_contains_sharp_and_rounded_vertices() {
    let clip = romacs_display_protocol::Rect::new(12.0, 7.0, 6.0, 5.0);
    let color = [1.0; 4];
    let mut sharp = vec![
        RectVertex {
            position: [10.0, 5.0],
            color,
        },
        RectVertex {
            position: [20.0, 5.0],
            color,
        },
        RectVertex {
            position: [20.0, 15.0],
            color,
        },
        RectVertex {
            position: [10.0, 5.0],
            color,
        },
        RectVertex {
            position: [20.0, 15.0],
            color,
        },
        RectVertex {
            position: [10.0, 15.0],
            color,
        },
    ];
    clip_new_rect_vertices(&mut sharp, 0, Some(&clip));
    assert!(sharp.iter().all(|v| (12.0..=18.0).contains(&v.position[0])));
    assert!(sharp.iter().all(|v| (7.0..=12.0).contains(&v.position[1])));

    let template = RoundedRectVertex {
        position: [0.0, 0.0],
        color,
        rect_min: [10.0, 5.0],
        rect_max: [20.0, 15.0],
        params: [1.0, 3.0],
        style_params: [0.0; 4],
        color2: color,
    };
    let mut rounded = [
        [10.0, 5.0],
        [20.0, 5.0],
        [20.0, 15.0],
        [10.0, 5.0],
        [20.0, 15.0],
        [10.0, 15.0],
    ]
    .map(|position| RoundedRectVertex {
        position,
        ..template
    })
    .to_vec();
    clip_new_rounded_vertices(&mut rounded, 0, Some(&clip));
    assert!(
        rounded
            .iter()
            .all(|v| (12.0..=18.0).contains(&v.position[0]))
    );
    assert!(
        rounded
            .iter()
            .all(|v| (7.0..=12.0).contains(&v.position[1]))
    );
    assert!(
        rounded
            .iter()
            .all(|v| v.rect_min == [10.0, 5.0] && v.rect_max == [20.0, 15.0])
    );
}

#[test]
fn shifted_overstrike_is_reclipped_with_uv_interpolation() {
    let color = [1.0; 4];
    let quad = [
        ([10.0, 5.0], [0.0, 0.0]),
        ([20.0, 5.0], [1.0, 0.0]),
        ([20.0, 15.0], [1.0, 1.0]),
        ([10.0, 5.0], [0.0, 0.0]),
        ([20.0, 15.0], [1.0, 1.0]),
        ([10.0, 15.0], [0.0, 1.0]),
    ]
    .map(|(position, tex_coords)| GlyphVertex {
        position,
        tex_coords,
        color,
    });
    let clip = romacs_display_protocol::Rect::new(12.0, 5.0, 6.0, 10.0);
    let base = clip_glyph_quad(quad, Some(&clip)).expect("base clipped");
    let shifted = base.map(|mut vertex| {
        vertex.position[0] += 1.0;
        vertex
    });
    let reclipped = clip_glyph_quad(shifted, Some(&clip)).expect("overstrike clipped");

    assert!(reclipped.iter().all(|v| v.position[0] <= 18.0));
    assert!(reclipped.iter().any(|v| v.tex_coords[0] < 1.0));
}

#[test]
fn subpixel_background_sampling_uses_immutable_paint_domain_not_output_clip() {
    let mut face = Face::new(FaceId::new(3));
    face.background_gradient = Some(Box::new(Gradient::Linear {
        angle: 0.0,
        stops: vec![
            ColorStop::new(0.0, Color::RED),
            ColorStop::new(1.0, Color::BLUE),
        ],
    }));
    let domain = romacs_display_protocol::Rect::new(0.0, 0.0, 100.0, 10.0);
    let output_clip = romacs_display_protocol::Rect::new(50.0, 0.0, 50.0, 10.0);
    let paint = FacePaint {
        face_id: face.id,
        domain,
        output_clip: Some(output_clip),
    };

    let sampled =
        super::super::WgpuRenderer::sample_face_paint_background(Some(&face), None, paint);
    let domain_sample = super::super::WgpuRenderer::sample_face_background(
        Some(&face),
        None,
        domain.x,
        domain.y,
        domain.width,
        domain.height,
        None,
    );
    let reanchored = super::super::WgpuRenderer::sample_face_background(
        Some(&face),
        None,
        domain.x,
        domain.y,
        domain.width,
        domain.height,
        Some(&output_clip),
    );
    assert_eq!(sampled, domain_sample);
    assert_ne!(sampled, reanchored);
}
