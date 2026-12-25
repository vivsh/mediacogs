use super::*;

#[test]
fn reference_blend_and_alpha() {
    for (mode, expected) in [
        (Blend::Normal, 128),
        (Blend::Multiply, 56),
        (Blend::Screen, 136),
        (Blend::Overlay, 80),
        (Blend::Add, 160),
    ] {
        assert_eq!(
            pixel(mode, Rgba([64, 64, 64, 255]), Rgba([192, 192, 192, 128])),
            Rgba([expected, expected, expected, 255])
        );
        assert_eq!(
            pixel(mode, Rgba([40, 40, 40, 0]), Rgba([192, 192, 192, 128])),
            Rgba([192, 192, 192, 128])
        );
    }
    assert_eq!(
        pixel(
            Blend::Normal,
            Rgba([0, 0, 255, 128]),
            Rgba([255, 0, 0, 128])
        ),
        Rgba([170, 0, 85, 192])
    );
}
