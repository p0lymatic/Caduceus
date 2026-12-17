use crate::state::Attachment;
use ashpd::desktop::screenshot::Screenshot;
use base64::Engine;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use std::path::PathBuf;

pub async fn capture_screenshot(max_width: u32, jpeg_quality: u8) -> Result<Attachment, String> {
    let response = Screenshot::request()
        .interactive(false)
        .modal(false)
        .send()
        .await
        .map_err(|e| format!("Screenshot portal request failed: {e}"))?
        .response()
        .map_err(|e| format!("Screenshot portal response failed: {e}"))?;

    let uri = response.uri().to_string();
    let path = uri_to_path(&uri)?;
    let raw_file = tokio::fs::read(&path)
        .await
        .map_err(|e| format!("Failed to read screenshot {}: {e}", path.display()))?;

    let encoded =
        tokio::task::spawn_blocking(move || encode_jpeg(&raw_file, max_width, jpeg_quality))
            .await
            .map_err(|e| format!("Screenshot encode task failed: {e}"))??;

    let b64 = base64::engine::general_purpose::STANDARD.encode(&encoded);
    Ok(Attachment {
        id: uuid::Uuid::new_v4().to_string(),
        name: "screenshot.jpg".to_string(),
        is_image: true,
        mime: "image/jpeg".to_string(),
        base64_data: b64,
        raw_bytes: encoded,
    })
}

fn uri_to_path(uri: &str) -> Result<PathBuf, String> {
    if let Some(rest) = uri.strip_prefix("file://") {
        Ok(PathBuf::from(percent_decode(rest)))
    } else {
        Ok(PathBuf::from(uri))
    }
}

fn percent_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn encode_jpeg(raw_bytes: &[u8], max_width: u32, jpeg_quality: u8) -> Result<Vec<u8>, String> {
    let img =
        image::load_from_memory(raw_bytes).map_err(|e| format!("Image decode failed: {e}"))?;
    let resized = if max_width > 0 && img.width() > max_width {
        let new_h =
            ((img.height() as f64) * (max_width as f64 / img.width() as f64)).round() as u32;
        img.resize(max_width, new_h.max(1), FilterType::Lanczos3)
    } else {
        img
    };

    let rgb = resized.to_rgb8();
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, jpeg_quality.clamp(10, 100));
    encoder
        .encode_image(&rgb)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgb};
    use std::io::Cursor;

    #[test]
    fn test_encode_jpeg_resize() {
        let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_fn(2000, 1000, |x, y| {
            Rgb([(x % 255) as u8, (y % 255) as u8, 128])
        });
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .expect("write png");

        let jpeg = encode_jpeg(&png_bytes, 1000, 80).expect("encode jpeg");
        let decoded = image::load_from_memory(&jpeg).expect("decode jpeg");
        assert_eq!(decoded.width(), 1000);
        assert_eq!(decoded.height(), 500);
    }

    #[test]
    fn test_uri_to_path() {
        assert_eq!(
            uri_to_path("file:///tmp/my%20shot.png").unwrap(),
            PathBuf::from("/tmp/my shot.png")
        );
    }
}
