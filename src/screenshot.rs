use crate::state::Attachment;

pub async fn capture_screenshot(
    _max_width: u32,
    _jpeg_quality: u8,
) -> Result<Attachment, String> {
    Err("Not implemented yet".to_string())
}
