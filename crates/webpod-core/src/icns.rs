//! Minimal `.icns` writer: a header plus PNG-encoded entries.

/// Pixel sizes the encoder wants, largest first.
pub const SIZES: [u32; 6] = [1024, 512, 256, 128, 64, 32];

/// Build an `.icns` from `(pixel size, PNG bytes)` pairs. Unknown sizes are skipped.
pub fn encode(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (size, png) in images {
        // A size can fill two slots: the 1x slot and the @2x slot of half the point size.
        let types: &[&[u8; 4]] = match size {
            32 => &[b"ic11"],
            64 => &[b"ic12"],
            128 => &[b"ic07"],
            256 => &[b"ic08", b"ic13"],
            512 => &[b"ic09", b"ic14"],
            1024 => &[b"ic10"],
            _ => &[],
        };
        for ty in types {
            body.extend_from_slice(*ty);
            body.extend_from_slice(&(png.len() as u32 + 8).to_be_bytes());
            body.extend_from_slice(png);
        }
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        let out = super::encode(&[(256, vec![1, 2, 3]), (7, vec![9])]);
        assert_eq!(&out[..4], b"icns");
        assert_eq!(u32::from_be_bytes(out[4..8].try_into().unwrap()) as usize, out.len());
        assert_eq!(&out[8..12], b"ic08");
        assert_eq!(u32::from_be_bytes(out[12..16].try_into().unwrap()), 11);
        assert_eq!(&out[19..23], b"ic13");
        assert_eq!(out.len(), 8 + 2 * 11);
    }
}
