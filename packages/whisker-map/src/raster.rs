//! Shading for `raster-dem` tiles.

use crate::tiles::Dem;

/// Earth's circumference at the equator in meters.
const CIRCUMFERENCE: f32 = 40_075_016.7;

/// The DEM's slope as MapLibre's hillshade prepare pass encodes it: red and green hold an eighth of
/// the east and south gradients above 128, scaled up at low zooms where slopes would otherwise
/// vanish.
pub(crate) fn hillshade_texture(dem: &Dem, z: u8, y: u32) -> Vec<u8> {
    let size = dem.size as i32;
    let n = (1u64 << z) as f32;
    let factor = if z < 2 {
        0.4
    } else if z < 5 {
        0.35
    } else {
        0.3
    };
    let exaggeration = if z < 15 {
        (f32::from(z) - 15.0) * factor
    } else {
        0.0
    };
    let boost = 2f32.powf(-exaggeration);
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for row in 0..size {
        let merc = (y as f32 + (row as f32 + 0.5) / size as f32) / n;
        let lat = (std::f32::consts::PI * (1.0 - 2.0 * merc)).sinh().atan();
        let meters_per_sample = CIRCUMFERENCE * lat.cos() / (size as f32 * n);
        for x in 0..size {
            let h = |dx: i32, dy: i32| dem.height(x + dx, row + dy);
            let dzdx = ((h(1, -1) + 2.0 * h(1, 0) + h(1, 1))
                - (h(-1, -1) + 2.0 * h(-1, 0) + h(-1, 1)))
                / (8.0 * meters_per_sample);
            let dzdy = ((h(-1, 1) + 2.0 * h(0, 1) + h(1, 1))
                - (h(-1, -1) + 2.0 * h(0, -1) + h(1, -1)))
                / (8.0 * meters_per_sample);
            let encode = |d: f32| (d * boost / 8.0 * 255.0 + 128.0).round().clamp(0.0, 255.0) as u8;
            pixels.extend_from_slice(&[encode(dzdx), encode(dzdy), 0, 255]);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_ground_has_no_slope() {
        let dem = Dem {
            size: 4,
            heights: vec![100.0; 36],
        };
        let pixels = hillshade_texture(&dem, 10, 0);
        assert_eq!(pixels.len(), 64);
        assert!(pixels.chunks(4).all(|p| p[0] == 128 && p[1] == 128));
    }

    #[test]
    fn ground_rising_east_has_a_positive_east_gradient() {
        let stride = 6;
        let heights = (0..stride * stride)
            .map(|i| (i % stride) as f32 * 100.0)
            .collect();
        let dem = Dem { size: 4, heights };
        let pixels = hillshade_texture(&dem, 12, 1000);
        assert!(pixels.chunks(4).all(|p| p[0] > 128 && p[1] == 128));
    }
}
