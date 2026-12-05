use super::*;
use std::io::Write;

const ANIMATED: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2" fill="red"><animate attributeName="opacity" from="1" to="0" dur="1s" repeatCount="indefinite"/></rect></svg>"#;
const PREFIXED: &[u8] = br#"<s:svg xmlns:s="http://www.w3.org/2000/svg" width="2" height="2"><s:rect width="2" height="2" fill="red"><s:animate attributeName="opacity" from="1" to="0" dur="1s" repeatCount="indefinite"/></s:rect></s:svg>"#;
const STATIC: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2" fill="red"/></svg>"#;

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn decode_data(bytes: &[u8], frame: u64, policy: ImageAnimationPolicy) -> Option<DecodedPixels> {
    Decode::decode_data(
        EncodedBytes::copy_of(bytes),
        ImageSizeSpec::default(),
        ImageRotation::None,
        ImageColorContext::default(),
        ImageRealization::default(),
        ImageMaskPolicy::Preserve,
        policy,
        ImageFrameIndex::new(frame),
        crate::svg::SvgResourceContext::Isolated,
        &ImageSequenceCache::new(),
        ImageSequenceId::new(1).unwrap(),
        None,
    )
}

#[test]
fn svgz_data_materializes_the_same_animation_as_plain_svg() {
    let policy = ImageAnimationPolicy::enabled(Some(4));
    let plain = decode_data(ANIMATED, 1, policy).expect("plain frame one");
    let compressed = decode_data(&gzip(ANIMATED), 1, policy).expect("SVGZ frame one");
    assert_eq!(compressed.rgba, plain.rgba);
    assert_eq!(compressed.embedded, plain.embedded);
    assert_eq!(compressed.embedded.frame_count(), Some(4));
}

#[test]
fn namespace_prefixed_data_materializes_the_same_animation_as_plain_svg() {
    let policy = ImageAnimationPolicy::enabled(Some(4));
    let plain = decode_data(ANIMATED, 1, policy).expect("plain frame one");
    let prefixed = decode_data(PREFIXED, 1, policy).expect("prefixed frame one");
    assert_eq!(prefixed.rgba, plain.rgba);
    assert_eq!(prefixed.embedded, plain.embedded);
}

#[test]
fn static_svg_data_ignores_index_like_gnu() {
    for (bytes, policy) in [
        (STATIC, ImageAnimationPolicy::enabled(Some(4))),
        (ANIMATED, ImageAnimationPolicy::disabled()),
    ] {
        let first = decode_data(bytes, 0, policy).expect("static first frame");
        let indexed = decode_data(bytes, 7, policy).expect("static SVG ignores index");
        assert_eq!(first.rgba, indexed.rgba);
        assert!(indexed.embedded.is_empty());
    }
}

#[test]
fn computed_animation_out_of_range_index_does_not_become_static() {
    let policy = ImageAnimationPolicy::enabled(Some(4));
    assert!(decode_data(ANIMATED, 7, policy).is_none());
}
