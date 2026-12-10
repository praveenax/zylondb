use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
static SEQUENCE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Generate a 26-character, lexicographically sortable ULID string.
pub fn generate_ulid() -> String {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;

    let seq = SEQUENCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id() as u64;
    let entropy_hi = ((pid.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ (seq >> 16)) & 0xFFFF;
    let entropy_lo = seq.wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ (now_ms << 20);

    // 48-bit timestamp (10 chars) + 80-bit entropy (16 chars) = 26 chars.
    let mut out = [b'0'; 26];

    let mut ts = now_ms;
    for i in (0..10).rev() {
        out[i] = CROCKFORD_ALPHABET[(ts & 0x1F) as usize];
        ts >>= 5;
    }

    let mut combined: u128 = ((entropy_hi as u128) << 64) | (entropy_lo as u128);
    for i in (10..26).rev() {
        out[i] = CROCKFORD_ALPHABET[(combined & 0x1F) as usize];
        combined >>= 5;
    }

    String::from_utf8(out.to_vec()).expect("Crockford base32 is valid ASCII")
}
