//! Bounded admission of baseline, single-scan DCT image samples for the direct OCR raster.
#![cfg(feature = "images")]

/// Qualify the decoder's supported subset and check the source dictionary dimensions
/// before any decoded image or component-plane allocation. Not a JPEG decoder.
fn header_matches(data: &[u8], width: u32, height: u32, channels: u8) -> bool {
    if !matches!(channels, 1 | 3)
        || width == 0
        || height == 0
        || data.len() > 64 << 20
        || !data.starts_with(&[0xff, 0xd8])
        || !data.ends_with(&[0xff, 0xd9])
    {
        return false;
    }
    let n = channels as usize;
    let mut p = 2usize;
    let mut frame = false;
    let mut jfif = false;
    while p + 4 <= data.len() {
        if data[p] != 0xff {
            return false;
        }
        let marker = data[p + 1];
        let len = u16::from_be_bytes([data[p + 2], data[p + 3]]) as usize;
        let Some(end) = p.checked_add(2).and_then(|v| v.checked_add(len)) else {
            return false;
        };
        if len < 2 || end > data.len() {
            return false;
        }
        let seg = &data[p + 4..end];
        match marker {
            0xc0 if !frame => {
                if seg.len() != 6 + 3 * n
                    || seg[0] != 8
                    || u16::from_be_bytes([seg[1], seg[2]]) as u32 != height
                    || u16::from_be_bytes([seg[3], seg[4]]) as u32 != width
                    || seg[5] as usize != n
                {
                    return false;
                }
                // The existing codec's grayscale/YCbCr layout assumes ordered
                // components. Refuse unrelated encodings/ambiguous component IDs.
                for (i, c) in seg[6..].chunks_exact(3).enumerate() {
                    if c[0] as usize != i + 1
                        || !(1..=4).contains(&(c[1] >> 4))
                        || !(1..=4).contains(&(c[1] & 15))
                        || c[2] > 3
                    {
                        return false;
                    }
                }
                frame = true;
            }
            0xe0 if seg.starts_with(b"JFIF\0") => jfif = true,
            0xee if seg.starts_with(b"Adobe") => {
                // Transcode's 3-component path is YCbCr, not Adobe raw RGB.
                if seg.len() < 12 || (channels == 3 && seg[11] != 1) {
                    return false;
                }
            }
            0xc4 | 0xdb | 0xdd | 0xe0..=0xef | 0xfe => {}
            0xda if frame && (channels == 1 || jfif) => {
                if seg.len() != 4 + 2 * n || seg[0] as usize != n || seg[1 + 2 * n..] != [0, 63, 0]
                {
                    return false;
                }
                for (i, c) in seg[1..1 + 2 * n].chunks_exact(2).enumerate() {
                    if c[0] as usize != i + 1 || c[1] >> 4 > 3 || c[1] & 15 > 3 {
                        return false;
                    }
                }
                // A single sequential scan may use stuffed bytes/restart markers;
                // any second frame/scan or premature EOI is outside this contract.
                let mut q = end;
                while q < data.len() {
                    if data[q] == 0xff {
                        let Some(&m) = data.get(q + 1) else {
                            return false;
                        };
                        match m {
                            0x00 | 0xd0..=0xd7 => q += 2,
                            0xd9 => return q + 2 == data.len(),
                            _ => return false,
                        }
                    } else {
                        q += 1;
                    }
                }
                return false;
            }
            _ => return false,
        }
        p = end;
    }
    false
}

pub(super) fn decode(data: &[u8], width: u32, height: u32, channels: u8) -> Option<Vec<u8>> {
    // Caller already checked the page's exact pixel budget. Preserve the hard
    // 16MP contract independently of Transcode's broader 100MP decoder ceiling.
    let count = (width as usize).checked_mul(height as usize)?;
    if count > 16_000_000 || !header_matches(data, width, height, channels) {
        return None;
    }
    let image = transcode::jpeg::decode(data).ok()?;
    if image.width != width
        || image.height != height
        || image.pixels.len() != count.checked_mul(4)?
    {
        return None;
    }
    // Preserve the existing OCR raster's exact source channel count. Compact the
    // existing codec buffer in place; no second full-frame RGB/gray allocation.
    // The codec still temporarily assembles RGBA and retains its allocation.
    let mut samples = image.pixels;
    let n = channels as usize;
    for i in 0..count {
        let j = i * 4;
        let [r, g, b, a] = <[u8; 4]>::try_from(&samples[j..j + 4]).ok()?;
        if a != 255 || (n == 1 && (r != g || r != b)) {
            return None;
        }
        if n == 1 {
            samples[i] = r;
        } else {
            samples[i * 3..i * 3 + 3].copy_from_slice(&[r, g, b]);
        }
    }
    samples.truncate(count.checked_mul(n)?);
    Some(samples)
}
