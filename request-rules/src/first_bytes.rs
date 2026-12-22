//! Knowing a picture by how its file starts, whatever the server calls it.

/// How files start in the formats we accept: PNG, JPEG and GIF.
const STARTS: [&[u8]; 4] = [b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff", b"GIF87a", b"GIF89a"];

/// Whether a file that starts like this is a picture. `None` while there is too little
/// of it to say.
pub fn is_picture(start: &[u8]) -> Option<bool> {
    if STARTS.iter().any(|known| start.starts_with(known)) {
        return Some(true);
    }
    let may_become_one = STARTS.iter().any(|known| known.starts_with(start));
    (!may_become_one).then_some(false)
}
