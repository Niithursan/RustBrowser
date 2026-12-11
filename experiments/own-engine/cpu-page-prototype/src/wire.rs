//! PROTOTYPE. Every message is 16 numbers. The page process can send no handle,
//! name, pointer or size that the browser would use.
pub type Msg = [u32; 16];
pub const BYTES: usize = 64;
pub const MAGIC: u32 = 0x5242_5050;
pub const VERSION: u32 = 1;

// To the page.
pub const CONFIGURE: u32 = 1; // width, height, buffer count, handle 0, handle 1
pub const WHEEL: u32 = 2; // pixels (signed), input number
pub const RELEASE: u32 = 3; // buffer
pub const PING: u32 = 4;
pub const ANIMATE: u32 = 5; // on
pub const FAULT: u32 = 6; // which, detail

// To the browser.
pub const FRAME_READY: u32 = 101; // buffer, frame, input number, then three times
pub const UNMAPPED: u32 = 102;
pub const PONG: u32 = 103;
pub const REPORT: u32 = 104;

pub const FAULT_HANG: u32 = 1;
pub const FAULT_CRASH: u32 = 2;
pub const FAULT_CRASH_AFTER_FRAME: u32 = 3;
pub const FAULT_SCRIBBLE: u32 = 4;
pub const FAULT_BAD_MESSAGE: u32 = 5;
pub const FAULT_HOG: u32 = 6;

pub const BAD_MESSAGES: [&str; 12] = [
    "wrong magic number",
    "wrong version",
    "wrong process number",
    "skipped message number",
    "unknown message kind",
    "buffer number 2",
    "same buffer sent twice",
    "a size never issued",
    "an input that was never sent",
    "a reply nobody asked for",
    "random bytes",
    "half a message, then exit",
];

pub fn message(kind: u32, instance: u32, seq: u32, generation: u32, payload: &[u32]) -> Msg {
    let mut m = [0; 16];
    m[..6].copy_from_slice(&[MAGIC, VERSION, kind, instance, seq, generation]);
    m[6..6 + payload.len()].copy_from_slice(payload);
    m
}
pub fn bytes(m: &Msg) -> [u8; BYTES] {
    let mut b = [0; BYTES];
    for (i, w) in m.iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    b
}
pub fn words(b: &[u8; BYTES]) -> Msg {
    std::array::from_fn(|i| {
        u32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]])
    })
}
pub fn join(lo: u32, hi: u32) -> i64 {
    (lo as u64 | (hi as u64) << 32) as i64
}
pub fn split(v: i64) -> [u32; 2] {
    [v as u32, (v >> 32) as u32]
}
