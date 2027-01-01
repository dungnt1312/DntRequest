//! Hex view of a binary body: offset, sixteen bytes, their printable characters.

/// Only this much of a body is shown.
pub const HEX_PREVIEW_BYTES: usize = 64 * 1024;
pub const BYTES_PER_ROW: usize = 16;

pub fn hex_row_count(len: usize) -> usize {
    len.min(HEX_PREVIEW_BYTES).div_ceil(BYTES_PER_ROW)
}

pub fn hex_row(body: &[u8], row: usize) -> String {
    let start = (row * BYTES_PER_ROW).min(body.len());
    let chunk = &body[start..body.len().min(start + BYTES_PER_ROW)];
    let mut hex = String::new();
    for index in 0..BYTES_PER_ROW {
        if index == 8 {
            hex.push(' ');
        }
        match chunk.get(index) {
            Some(byte) => hex.push_str(&format!("{byte:02x} ")),
            None => hex.push_str("   "),
        }
    }
    let ascii: String = chunk.iter().map(|b| if b.is_ascii_graphic() || *b == b' ' { *b as char } else { '.' }).collect();
    format!("{start:08x}  {hex} |{ascii}|")
}
