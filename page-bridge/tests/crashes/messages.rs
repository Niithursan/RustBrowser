//! Makes messages of made-up bytes, for the readers beside this file.

/// The process that is said to send them.
pub const PROCESS: u32 = 7;

/// Short messages whose headers are right, since next to nothing that is made up gets
/// past those. In `bytes` each is its kind (one byte), its length (two) and its contents,
/// or what is left of them.
pub fn with_headers(magic: [u8; 4], bytes: &[u8]) -> Vec<u8> {
    let (mut rest, mut said) = (bytes, Vec::new());
    let mut number = 0_u32;
    while let [kind, low, high, more @ ..] = rest {
        let length = usize::from(u16::from_le_bytes([*low, *high])).min(more.len());
        let (contents, after) = more.split_at(length);
        number += 1;
        said.extend(magic);
        said.extend(1_u16.to_le_bytes());
        said.extend(u16::from(*kind).to_le_bytes());
        said.extend(PROCESS.to_le_bytes());
        said.extend(number.to_le_bytes());
        said.extend((length as u32).to_le_bytes());
        said.extend(contents);
        rest = after;
    }
    said
}
