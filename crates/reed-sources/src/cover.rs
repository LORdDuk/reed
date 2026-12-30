use crate::{Result, SourceError};

pub const MAX_COVER_BYTES: usize = 512 * 1024;

/// Only validated raster bytes can enter the cover response or EPUB manifest.
/// This is a signature/container check, not a full image decoder.
pub struct Cover {
    bytes: Vec<u8>,
    format: (&'static str, &'static str),
}

impl Cover {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_COVER_BYTES {
            return Err(SourceError::TooLarge);
        }
        let b = bytes.as_slice();
        let format = if b.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
            png(b).ok_or(SourceError::InvalidCover)?;
            ("image/png", "png")
        } else if b.starts_with(b"\xff\xd8\xff") {
            jpeg(b).ok_or(SourceError::InvalidCover)?;
            ("image/jpeg", "jpg")
        } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
            gif(b).ok_or(SourceError::InvalidCover)?;
            ("image/gif", "gif")
        } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
            webp(b).ok_or(SourceError::InvalidCover)?;
            ("image/webp", "webp")
        } else {
            return Err(SourceError::InvalidCover);
        };
        Ok(Self { bytes, format })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
    pub fn mime_type(&self) -> &'static str {
        self.format.0
    }
    pub(crate) fn extension(&self) -> &'static str {
        self.format.1
    }
}

const MAX_EDGE: u32 = 4096;
const MAX_PIXELS: u32 = 4 * 1024 * 1024;

fn canvas(w: u32, h: u32, frames: u32) -> Option<()> {
    ((1..=MAX_EDGE).contains(&w)
        && (1..=MAX_EDGE).contains(&h)
        && w * h <= MAX_PIXELS
        && (1..=64).contains(&frames)
        && w * h * frames <= 4 * MAX_PIXELS)
        .then_some(())
}

fn bytes<const N: usize>(b: &[u8], i: usize) -> Option<[u8; N]> {
    b.get(i..)?.get(..N)?.try_into().ok()
}

fn png(b: &[u8]) -> Option<()> {
    let w = u32::from_be_bytes(bytes(b, 16)?);
    let h = u32::from_be_bytes(bytes(b, 20)?);
    canvas(w, h, 1)?;
    let mut rest = b.get(33..)?;
    let mut image = false;
    let mut declared = None;
    let mut frames = 0;
    while !rest.is_empty() {
        let len = u32::from_be_bytes(bytes(rest, 0)?) as usize;
        let chunk = rest.get(..len.checked_add(12)?)?;
        match &chunk[4..8] {
            b"acTL" if len == 8 && declared.is_none() && !image => {
                let count = u32::from_be_bytes(bytes(chunk, 8)?);
                canvas(w, h, count)?;
                declared = Some(count);
            }
            b"fcTL" if len == 26 => {
                frames += 1;
                if frames > declared? {
                    return None;
                }
                let fw = u32::from_be_bytes(bytes(chunk, 12)?);
                let fh = u32::from_be_bytes(bytes(chunk, 16)?);
                canvas(fw, fh, 1)?;
                if fw.checked_add(u32::from_be_bytes(bytes(chunk, 20)?))? > w
                    || fh.checked_add(u32::from_be_bytes(bytes(chunk, 24)?))? > h
                {
                    return None;
                }
            }
            b"acTL" | b"fcTL" | b"IHDR" => return None,
            b"IDAT" => image |= len != 0,
            b"IEND" => {
                return (image
                    && declared.unwrap_or(0) == frames
                    && rest == b"\0\0\0\0IEND\xaeB\x60\x82")
                    .then_some(())
            }
            _ => {}
        }
        rest = &rest[chunk.len()..];
    }
    None
}

fn jpeg(b: &[u8]) -> Option<()> {
    if !b.ends_with(b"\xff\xd9") {
        return None;
    }
    let mut rest = b.get(2..)?;
    let mut sized = false;
    while rest.first() == Some(&0xff) {
        rest = &rest[1..];
        if rest.first() == Some(&0xff) {
            continue;
        }
        let marker = *rest.first()?;
        let len = u16::from_be_bytes(bytes(rest, 1)?) as usize;
        if len < 2 {
            return None;
        }
        let segment = rest.get(1..=len)?;
        match marker {
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                let h = u16::from_be_bytes(bytes(segment, 3)?);
                let w = u16::from_be_bytes(bytes(segment, 5)?);
                canvas(w.into(), h.into(), 1)?;
                sized = true;
            }
            0xda => return sized.then_some(()),
            _ => {}
        }
        rest = &rest[1 + len..];
    }
    None
}

fn le16(b: &[u8], i: usize) -> Option<u32> {
    Some(u16::from_le_bytes(bytes(b, i)?).into())
}

fn gif(b: &[u8]) -> Option<()> {
    let table = |flag: u8| {
        if flag & 128 == 0 {
            0
        } else {
            6usize << (flag & 7)
        }
    };
    let (w, h) = (le16(b, 6)?, le16(b, 8)?);
    canvas(w, h, 1)?;
    let mut rest = b.get(13 + table(*b.get(10)?)..)?;
    let mut frames = 0;
    loop {
        match rest.first()? {
            0x3b => return (frames > 0 && rest.len() == 1).then_some(()),
            0x21 => rest = rest.get(2..)?,
            0x2c => {
                frames += 1;
                canvas(w, h, frames)?;
                let (fw, fh) = (le16(rest, 5)?, le16(rest, 7)?);
                canvas(fw, fh, 1)?;
                if le16(rest, 1)? + fw > w || le16(rest, 3)? + fh > h {
                    return None;
                }
                rest = rest.get(11 + table(*rest.get(9)?)..)?;
            }
            _ => return None,
        }
        loop {
            let len = *rest.first()? as usize;
            rest = rest.get(len + 1..)?;
            if len == 0 {
                break;
            }
        }
    }
}

fn le24(b: &[u8], i: usize) -> Option<u32> {
    let [a, b, c] = bytes(b, i)?;
    Some(u32::from_le_bytes([a, b, c, 0]))
}

fn webp_chunk<'a>(rest: &mut &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    let n = u32::from_le_bytes(bytes(rest, 4)?) as usize;
    let kind = rest.get(..4)?;
    let data = rest.get(8..)?.get(..n)?;
    *rest = rest.get(8 + n + (n & 1)..)?;
    Some((kind, data))
}

fn webp_size(kind: &[u8], data: &[u8]) -> Option<(u32, u32)> {
    match kind {
        b"VP8 " if data.get(3..6)? == b"\x9d\x01\x2a" => {
            Some((le16(data, 6)? & 0x3fff, le16(data, 8)? & 0x3fff))
        }
        b"VP8L" if data.first()? == &0x2f => {
            let size = u32::from_le_bytes(bytes(data, 1)?);
            Some(((size & 0x3fff) + 1, ((size >> 14) & 0x3fff) + 1))
        }
        _ => None,
    }
}

fn webp(b: &[u8]) -> Option<()> {
    if u32::from_le_bytes(bytes(b, 4)?) as usize != b.len() - 8 {
        return None;
    }
    let mut rest = b.get(12..)?;
    let mut bounds = None;
    let mut animated = false;
    let mut frames = 0;
    while !rest.is_empty() {
        let (kind, data) = webp_chunk(&mut rest)?;
        match kind {
            b"VP8X" if data.len() == 10 && bounds.is_none() && frames == 0 => {
                let (w, h) = (le24(data, 4)? + 1, le24(data, 7)? + 1);
                canvas(w, h, 1)?;
                bounds = Some((w, h));
                animated = data[0] & 2 != 0;
            }
            b"VP8 " | b"VP8L" if !animated && frames == 0 => {
                let (w, h) = webp_size(kind, data)?;
                canvas(w, h, 1)?;
                if bounds.is_some_and(|b| b != (w, h)) {
                    return None;
                }
                frames = 1;
            }
            b"ANMF" if animated => {
                let (cw, ch) = bounds?;
                frames += 1;
                canvas(cw, ch, frames)?;
                let (w, h) = (le24(data, 6)? + 1, le24(data, 9)? + 1);
                if 2 * le24(data, 0)? + w > cw || 2 * le24(data, 3)? + h > ch {
                    return None;
                }
                let mut frame = data.get(16..)?;
                let mut found = false;
                while !frame.is_empty() {
                    let (kind, bytes) = webp_chunk(&mut frame)?;
                    if matches!(kind, b"VP8 " | b"VP8L") {
                        if found || webp_size(kind, bytes)? != (w, h) {
                            return None;
                        }
                        found = true;
                    }
                }
                if !found {
                    return None;
                }
            }
            b"VP8X" | b"VP8 " | b"VP8L" | b"ANMF" => return None,
            _ if bounds.is_some() || frames > 0 => {}
            _ => return None,
        }
    }
    (frames > 0).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    // Minimal chunk directories exercise the size preflight, not image decoding.
    #[test]
    fn animated_headers_must_agree_with_frame_dimensions_and_total_pixels() {
        let mut apng =
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\0\0\0\0".to_vec();
        apng.extend_from_slice(b"\0\0\0\x08acTL\0\0\0\x01\0\0\0\0\0\0\0\0");
        let fctl = apng.len();
        apng.extend_from_slice(b"\0\0\0\x1afcTL\0\0\0\0\0\0\0\x01\0\0\0\x01");
        apng.extend_from_slice(&[0; 18]);
        apng.extend_from_slice(b"\0\0\0\x01IDATa\0\0\0\0\0\0\0\0IEND\xaeB\x60\x82");
        assert!(Cover::from_bytes(apng.clone()).is_ok());
        apng[fctl + 15] = 2;
        assert!(Cover::from_bytes(apng).is_err());

        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\0\0\0\0\0\0".to_vec();
        webp.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0ANMF\x22\0\0\0");
        webp.extend_from_slice(&[0; 16]);
        webp.extend_from_slice(b"VP8 \x0a\0\0\0\0\0\0\x9d\x01\x2a\x01\0\x01\0");
        let end = webp.len();
        webp[4..8].copy_from_slice(&((end - 8) as u32).to_le_bytes());
        assert!(Cover::from_bytes(webp.clone()).is_ok());
        webp[end - 4] = 2;
        assert!(Cover::from_bytes(webp).is_err());
        assert!(canvas(2048, 2048, 4).is_some());
        assert!(canvas(2048, 2048, 5).is_none());
        assert!(canvas(1, 1, 65).is_none());
    }

    #[test]
    fn cover_limits_check_decoded_pixels_and_nested_frames() {
        let mut gif =
            b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;"
                .to_vec();
        assert!(Cover::from_bytes(gif.clone()).is_ok());
        gif[24..26].copy_from_slice(&100u16.to_le_bytes());
        assert!(Cover::from_bytes(gif.clone()).is_err());
        gif[6..10].copy_from_slice(&[0, 16, 0, 16]);
        assert!(Cover::from_bytes(gif).is_err());

        let mut webp = b"RIFF\x16\0\0\0WEBPVP8 \x0a\0\0\0\0\0\0\x9d\x01\x2a\x01\0\x01\0".to_vec();
        assert!(Cover::from_bytes(webp.clone()).is_ok());
        webp[26..28].copy_from_slice(&4097u16.to_le_bytes());
        assert!(Cover::from_bytes(webp).is_err());

        let mut jpg=b"\xff\xd8\xff\xe0\0\x04\xff\xc0\xff\xc0\0\x0b\x08\0\x01\0\x01\x01\x01\x11\0\xff\xda\0\x02\xff\xd9".to_vec();
        assert!(Cover::from_bytes(jpg.clone()).is_ok());
        jpg[13..15].copy_from_slice(&8300u16.to_be_bytes());
        assert!(Cover::from_bytes(jpg).is_err());

        let mut png=b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\0\0\0\0\0\0\0\x01IDATa\0\0\0\0\0\0\0\0IEND\xaeB\x60\x82".to_vec();
        assert!(Cover::from_bytes(png.clone()).is_ok());
        png[16..20].copy_from_slice(&3000u32.to_be_bytes());
        png[20..24].copy_from_slice(&3000u32.to_be_bytes());
        assert!(Cover::from_bytes(png).is_err());
    }
}
