use image::{Rgba, RgbaImage};
use xastge::render::texture::*;

#[test]
fn mip_chain_halves_down_to_one_pixel() {
    let chain = mip_chain(&RgbaImage::new(16, 4), false);
    let sizes: Vec<_> = chain.iter().map(|m| (m.width(), m.height())).collect();
    assert_eq!(sizes, vec![(16, 4), (8, 2), (4, 1), (2, 1), (1, 1)]);
}

#[test]
fn srgb_mips_average_light_not_bytes() {
    let checker = RgbaImage::from_fn(2, 2, |x, y| if (x + y) % 2 == 0 { Rgba([0, 0, 0, 255]) } else { Rgba([255, 255, 255, 255]) });

    let srgb = mip_chain(&checker, true);
    let bytes = mip_chain(&checker, false);

    assert!((185..=191).contains(&srgb[1].get_pixel(0, 0).0[0]), "half the light is about 188 in sRGB, got {:?}", srgb[1].get_pixel(0, 0));
    assert!((126..=129).contains(&bytes[1].get_pixel(0, 0).0[0]));
}
