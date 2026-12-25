//! Zero-dependency pure Rust `ThumbHash` encoder (Evan Wallace's compact image placeholder format).
//!
//! Takes a downscaled RGBA8 image (`1..=100` × `1..=100`) and encodes its approximate aspect
//! ratio, average color, optional alpha channel, and low-frequency DCT coefficients into ~21–30
//! bytes suitable for inline JSON embedding in chat attachment metadata.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// Maximum pixel dimension accepted by `ThumbHash`.
pub const MAX_DIMENSION: usize = 100;

/// Encodes an RGBA8 image (`1..=100` × `1..=100`) into raw `ThumbHash` bytes.
///
/// Returns `None` when dimensions are out of range or `rgba.len() != width * height * 4`.
#[must_use]
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "ThumbHash math follows the reference floating-point DCT and nibble-packing spec"
)]
pub fn rgba_to_thumbhash(width: usize, height: usize, rgba: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return None;
    }
    let pixel_count = width.checked_mul(height)?;
    let expected_len = pixel_count.checked_mul(4)?;
    if rgba.len() != expected_len {
        return None;
    }

    // 1. Determine average color weighted by alpha.
    let mut avg_r = 0.0_f64;
    let mut avg_g = 0.0_f64;
    let mut avg_b = 0.0_f64;
    let mut avg_a = 0.0_f64;
    for px in rgba.as_chunks::<4>().0 {
        let a = f64::from(px[3]) / 255.0;
        avg_r += (a / 255.0) * f64::from(px[0]);
        avg_g += (a / 255.0) * f64::from(px[1]);
        avg_b += (a / 255.0) * f64::from(px[2]);
        avg_a += a;
    }
    if avg_a > 0.0 {
        avg_r /= avg_a;
        avg_g /= avg_a;
        avg_b /= avg_a;
    }
    let has_alpha = avg_a < pixel_count as f64;
    let l_limit = if has_alpha { 5_usize } else { 7_usize };
    let max_dim = width.max(height) as f64;
    let lx = ((l_limit * width) as f64 / max_dim).round().max(1.0) as usize;
    let ly = ((l_limit * height) as f64 / max_dim).round().max(1.0) as usize;

    // 2. Convert pixels into LPQA space (luminance, yellow-blue, red-green, alpha).
    let mut luma = vec![0.0_f64; pixel_count];
    let mut yellow_blue = vec![0.0_f64; pixel_count];
    let mut red_green = vec![0.0_f64; pixel_count];
    let mut alpha_ch = vec![0.0_f64; pixel_count];
    for (idx, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let alpha = f64::from(px[3]) / 255.0;
        let red = avg_r * (1.0 - alpha) + (alpha / 255.0) * f64::from(px[0]);
        let green = avg_g * (1.0 - alpha) + (alpha / 255.0) * f64::from(px[1]);
        let blue = avg_b * (1.0 - alpha) + (alpha / 255.0) * f64::from(px[2]);
        luma[idx] = (red + green + blue) / 3.0;
        yellow_blue[idx] = f64::midpoint(red, green) - blue;
        red_green[idx] = red - green;
        alpha_ch[idx] = alpha;
    }

    // 3. Encode each channel via low-frequency 2D DCT.
    let (luma_avg, luma_coeffs, luma_scale) =
        encode_channel(&luma, width, height, lx.max(3), ly.max(3));
    let (yb_avg, yb_coeffs, yb_scale) = encode_channel(&yellow_blue, width, height, 3, 3);
    let (rg_avg, rg_coeffs, rg_scale) = encode_channel(&red_green, width, height, 3, 3);
    let alpha_encoded = has_alpha.then(|| encode_channel(&alpha_ch, width, height, 5, 5));

    // 4. Pack 24-bit + 16-bit headers and 4-bit quantized AC nibbles.
    let is_landscape = width > height;
    let header24 = (63.0 * luma_avg).round() as u32
        | (((31.5 + 31.5 * yb_avg).round() as u32) << 6)
        | (((31.5 + 31.5 * rg_avg).round() as u32) << 12)
        | (((31.0 * luma_scale).round() as u32) << 18)
        | (u32::from(has_alpha) << 23);
    let header16 = ((if is_landscape { ly } else { lx }) as u16)
        | (((63.0 * yb_scale).round() as u16) << 3)
        | (((63.0 * rg_scale).round() as u16) << 9)
        | (u16::from(is_landscape) << 15);

    let mut hash = Vec::with_capacity(28);
    hash.push((header24 & 0xff) as u8);
    hash.push(((header24 >> 8) & 0xff) as u8);
    hash.push(((header24 >> 16) & 0xff) as u8);
    hash.push((header16 & 0xff) as u8);
    hash.push(((header16 >> 8) & 0xff) as u8);

    if let Some((alpha_avg, _, alpha_scale)) = &alpha_encoded {
        hash.push(((15.0 * alpha_avg).round() as u8) | (((15.0 * alpha_scale).round() as u8) << 4));
    }

    let mut is_odd = false;
    let mut push_nibble = |value: f64| {
        let nibble = (15.0 * value).round().clamp(0.0, 15.0) as u8;
        if is_odd {
            if let Some(last) = hash.last_mut() {
                *last |= nibble << 4;
            }
        } else {
            hash.push(nibble);
        }
        is_odd = !is_odd;
    };

    for &coeff in &luma_coeffs {
        push_nibble(coeff);
    }
    for &coeff in &yb_coeffs {
        push_nibble(coeff);
    }
    for &coeff in &rg_coeffs {
        push_nibble(coeff);
    }
    if let Some((_, alpha_coeffs, _)) = alpha_encoded {
        for coeff in alpha_coeffs {
            push_nibble(coeff);
        }
    }
    Some(hash)
}

/// Encodes an RGBA8 image (`1..=100` × `1..=100`) into a standard base64 `ThumbHash` string.
#[must_use]
pub fn encode_thumbhash_base64(width: usize, height: usize, rgba: &[u8]) -> Option<String> {
    let bytes = rgba_to_thumbhash(width, height, rgba)?;
    Some(STANDARD.encode(bytes))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "DCT frequencies are evaluated in f64 per the ThumbHash reference algorithm"
)]
fn encode_channel(
    channel: &[f64],
    width: usize,
    height: usize,
    nx: usize,
    ny: usize,
) -> (f64, Vec<f64>, f64) {
    let mut dc = 0.0_f64;
    let mut ac = Vec::new();
    let mut scale = 0.0_f64;
    let mut fx = vec![0.0_f64; width];
    let norm = (width * height) as f64;

    for cy in 0..ny {
        let mut cx = 0_usize;
        while cx * ny < nx * (ny - cy) {
            let mut f = 0.0_f64;
            for (x, slot) in fx.iter_mut().enumerate() {
                *slot = (std::f64::consts::PI / width as f64 * cx as f64 * (x as f64 + 0.5)).cos();
            }
            for y in 0..height {
                let fy =
                    (std::f64::consts::PI / height as f64 * cy as f64 * (y as f64 + 0.5)).cos();
                let row = y * width;
                for (x, &fx_val) in fx.iter().enumerate() {
                    f += channel[row + x] * fx_val * fy;
                }
            }
            f /= norm;
            if cx > 0 || cy > 0 {
                ac.push(f);
                scale = scale.max(f.abs());
            } else {
                dc = f;
            }
            cx += 1;
        }
    }

    if scale > 0.0 {
        for val in &mut ac {
            *val = 0.5 + 0.5 / scale * *val;
        }
    } else {
        ac.fill(0.5);
    }
    (dc, ac, scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_dimensions_and_short_buffers() {
        assert!(rgba_to_thumbhash(0, 10, &[]).is_none());
        assert!(rgba_to_thumbhash(10, 0, &[]).is_none());
        assert!(rgba_to_thumbhash(101, 10, &vec![0; 101 * 10 * 4]).is_none());
        assert!(rgba_to_thumbhash(4, 4, &[255; 10]).is_none());
    }

    #[test]
    fn encodes_opaque_and_transparent_images_deterministically() {
        let mut opaque = Vec::with_capacity(16 * 12 * 4);
        for y in 0..12_u8 {
            for x in 0..16_u8 {
                opaque.extend_from_slice(&[x * 16, y * 20, 128, 255]);
            }
        }
        let h1 = rgba_to_thumbhash(16, 12, &opaque).expect("opaque thumbhash");
        let h2 = rgba_to_thumbhash(16, 12, &opaque).expect("opaque thumbhash repeat");
        assert_eq!(h1, h2);
        assert!((20..=30).contains(&h1.len()), "len={}", h1.len());
        let b64 = encode_thumbhash_base64(16, 12, &opaque).expect("base64");
        assert_eq!(STANDARD.decode(&b64).expect("valid base64"), h1);

        let mut alpha = opaque;
        alpha[3] = 64;
        let ha = rgba_to_thumbhash(16, 12, &alpha).expect("alpha thumbhash");
        assert!((20..=32).contains(&ha.len()), "alpha len={}", ha.len());
        assert_ne!(ha, h1);
    }
}
