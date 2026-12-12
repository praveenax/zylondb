use std::{
    io::{self, ErrorKind},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const MAGIC: &[u8; 4] = b"\x00ZLE";
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_nonce() -> [u8; NONCE_LEN] {
    let seq = NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut nonce = [0u8; NONCE_LEN];
    nonce[..8].copy_from_slice(&nanos.wrapping_add(seq).to_le_bytes());
    nonce[8..12].copy_from_slice(&((seq >> 32) as u32 ^ std::process::id()).to_le_bytes());
    nonce
}

pub(crate) fn encrypt_record(
    key: &[u8; 32],
    aad: &[u8],
    plaintext: &[u8],
) -> Vec<u8> {
    let nonce = next_nonce();
    let (ciphertext, tag) = chacha20_poly1305_seal(key, &nonce, aad, plaintext);
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ciphertext.len() + TAG_LEN);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    out.extend_from_slice(&tag);
    out
}

pub(crate) fn decrypt_if_needed(
    data: Vec<u8>,
    aad: &[u8],
    encryption_key: Option<&[u8; 32]>,
) -> io::Result<Vec<u8>> {
    if data.len() >= MAGIC.len() && &data[..MAGIC.len()] == MAGIC {
        let Some(key) = encryption_key else {
            return Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "Record is encrypted but no encryption_key was provided",
            ));
        };
        let min_len = MAGIC.len() + NONCE_LEN + TAG_LEN;
        if data.len() < min_len {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "Truncated encrypted record",
            ));
        }
        let nonce: [u8; NONCE_LEN] = data[MAGIC.len()..MAGIC.len() + NONCE_LEN]
            .try_into()
            .unwrap();
        let ct_end = data.len() - TAG_LEN;
        let ciphertext = &data[MAGIC.len() + NONCE_LEN..ct_end];
        let tag: [u8; TAG_LEN] = data[ct_end..].try_into().unwrap();
        chacha20_poly1305_open(key, &nonce, aad, ciphertext, &tag).ok_or_else(|| {
            io::Error::new(
                ErrorKind::InvalidData,
                "Encrypted record authentication failed (wrong key or tampered data)",
            )
        })
    } else {
        Ok(data)
    }
}

#[inline]
fn quarter_round(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

fn chacha20_block(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut state = [0u32; 16];
    state[0] = 0x6170_7865;
    state[1] = 0x3320_646e;
    state[2] = 0x7962_2d32;
    state[3] = 0x6b20_6574;
    for i in 0..8 {
        state[4 + i] = u32::from_le_bytes(key[i * 4..i * 4 + 4].try_into().unwrap());
    }
    state[12] = counter;
    for i in 0..3 {
        state[13 + i] = u32::from_le_bytes(nonce[i * 4..i * 4 + 4].try_into().unwrap());
    }

    let mut working = state;
    for _ in 0..10 {
        quarter_round(&mut working, 0, 4, 8, 12);
        quarter_round(&mut working, 1, 5, 9, 13);
        quarter_round(&mut working, 2, 6, 10, 14);
        quarter_round(&mut working, 3, 7, 11, 15);
        quarter_round(&mut working, 0, 5, 10, 15);
        quarter_round(&mut working, 1, 6, 11, 12);
        quarter_round(&mut working, 2, 7, 8, 13);
        quarter_round(&mut working, 3, 4, 9, 14);
    }

    let mut out = [0u8; 64];
    for i in 0..16 {
        let word = working[i].wrapping_add(state[i]);
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    out
}

fn chacha20_xor(key: &[u8; 32], initial_counter: u32, nonce: &[u8; 12], input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut counter = initial_counter;
    for chunk in input.chunks(64) {
        let block = chacha20_block(key, counter, nonce);
        counter = counter.wrapping_add(1);
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ block[i]);
        }
    }
    out
}

fn poly1305_mac(otk: &[u8; 32], aad: &[u8], ciphertext: &[u8]) -> [u8; 16] {
    let mut r_bytes = [0u8; 16];
    r_bytes.copy_from_slice(&otk[..16]);
    r_bytes[3] &= 15;
    r_bytes[7] &= 15;
    r_bytes[11] &= 15;
    r_bytes[15] &= 15;
    r_bytes[4] &= 252;
    r_bytes[8] &= 252;
    r_bytes[12] &= 252;

    let r0 = u32::from_le_bytes(r_bytes[0..4].try_into().unwrap()) & 0x3ff_ffff;
    let r1 = (u32::from_le_bytes(r_bytes[3..7].try_into().unwrap()) >> 2) & 0x3ff_ffff;
    let r2 = (u32::from_le_bytes(r_bytes[6..10].try_into().unwrap()) >> 4) & 0x3ff_ffff;
    let r3 = (u32::from_le_bytes(r_bytes[9..13].try_into().unwrap()) >> 6) & 0x3ff_ffff;
    let r4 = (u32::from_le_bytes(r_bytes[12..16].try_into().unwrap()) >> 8) & 0x3ff_ffff;

    let s1 = r1 * 5;
    let s2 = r2 * 5;
    let s3 = r3 * 5;
    let s4 = r4 * 5;

    let mut h0 = 0u64;
    let mut h1 = 0u64;
    let mut h2 = 0u64;
    let mut h3 = 0u64;
    let mut h4 = 0u64;

    let mut process_block = |block: &[u8], hibit: u64| {
        let mut padded = [0u8; 17];
        padded[..block.len()].copy_from_slice(block);
        padded[block.len()] = 1;

        let t0 = u32::from_le_bytes(padded[0..4].try_into().unwrap()) as u64;
        let t1 = u32::from_le_bytes(padded[3..7].try_into().unwrap()) as u64;
        let t2 = u32::from_le_bytes(padded[6..10].try_into().unwrap()) as u64;
        let t3 = u32::from_le_bytes(padded[9..13].try_into().unwrap()) as u64;
        let t4 = u32::from_le_bytes(padded[12..16].try_into().unwrap()) as u64;

        h0 += t0 & 0x3ff_ffff;
        h1 += (t1 >> 2) & 0x3ff_ffff;
        h2 += (t2 >> 4) & 0x3ff_ffff;
        h3 += (t3 >> 6) & 0x3ff_ffff;
        h4 += ((t4 >> 8) & 0x3ff_ffff) | (hibit << 24);
        if block.len() < 16 {
            // hibit is 0 when padded with sentinel byte `1` above.
            h4 = (t4 >> 8) & 0x3ff_ffff;
            if block.len() == 15 {
                // sentinel bit landed at bit 120 (within t4)
            }
        }

        let d0 = h0 * r0 as u64 + h1 * s4 as u64 + h2 * s3 as u64 + h3 * s2 as u64 + h4 * s1 as u64;
        let d1 = h0 * r1 as u64 + h1 * r0 as u64 + h2 * s4 as u64 + h3 * s3 as u64 + h4 * s2 as u64;
        let d2 = h0 * r2 as u64 + h1 * r1 as u64 + h2 * r0 as u64 + h3 * s4 as u64 + h4 * s3 as u64;
        let d3 = h0 * r3 as u64 + h1 * r2 as u64 + h2 * r1 as u64 + h3 * r0 as u64 + h4 * s4 as u64;
        let d4 = h0 * r4 as u64 + h1 * r3 as u64 + h2 * r2 as u64 + h3 * r1 as u64 + h4 * r0 as u64;

        let mut c = d0 >> 26;
        h0 = d0 & 0x3ff_ffff;
        let d1 = d1 + c;
        c = d1 >> 26;
        h1 = d1 & 0x3ff_ffff;
        let d2 = d2 + c;
        c = d2 >> 26;
        h2 = d2 & 0x3ff_ffff;
        let d3 = d3 + c;
        c = d3 >> 26;
        h3 = d3 & 0x3ff_ffff;
        let d4 = d4 + c;
        c = d4 >> 26;
        h4 = d4 & 0x3ff_ffff;
        h0 += c * 5;
        c = h0 >> 26;
        h0 &= 0x3ff_ffff;
        h1 += c;
    };

    // Feed AAD, pad16, ciphertext, pad16, lengths
    for chunk in aad.chunks(16) {
        if chunk.len() == 16 {
            process_block(chunk, 1);
        } else {
            let mut pad = [0u8; 16];
            pad[..chunk.len()].copy_from_slice(chunk);
            process_block(&pad, 1);
        }
    }
    for chunk in ciphertext.chunks(16) {
        if chunk.len() == 16 {
            process_block(chunk, 1);
        } else {
            let mut pad = [0u8; 16];
            pad[..chunk.len()].copy_from_slice(chunk);
            process_block(&pad, 1);
        }
    }
    let mut lens = [0u8; 16];
    lens[..8].copy_from_slice(&(aad.len() as u64).to_le_bytes());
    lens[8..16].copy_from_slice(&(ciphertext.len() as u64).to_le_bytes());
    process_block(&lens, 1);

    // Finalize h mod (2^130 - 5)
    let mut c = h1 >> 26;
    h1 &= 0x3ff_ffff;
    h2 += c;
    c = h2 >> 26;
    h2 &= 0x3ff_ffff;
    h3 += c;
    c = h3 >> 26;
    h3 &= 0x3ff_ffff;
    h4 += c;
    c = h4 >> 26;
    h4 &= 0x3ff_ffff;
    h0 += c * 5;
    c = h0 >> 26;
    h0 &= 0x3ff_ffff;
    h1 += c;

    let mut g0 = h0 + 5;
    c = g0 >> 26;
    g0 &= 0x3ff_ffff;
    let mut g1 = h1 + c;
    c = g1 >> 26;
    g1 &= 0x3ff_ffff;
    let mut g2 = h2 + c;
    c = g2 >> 26;
    g2 &= 0x3ff_ffff;
    let mut g3 = h3 + c;
    c = g3 >> 26;
    g3 &= 0x3ff_ffff;
    let g4 = (h4 + c).wrapping_sub(1 << 26);

    let mask = (g4 >> 63).wrapping_sub(1);
    g0 &= mask;
    g1 &= mask;
    g2 &= mask;
    g3 &= mask;
    let g4 = g4 & mask;
    let nmask = !mask;
    h0 = (h0 & nmask) | g0;
    h1 = (h1 & nmask) | g1;
    h2 = (h2 & nmask) | g2;
    h3 = (h3 & nmask) | g3;
    h4 = (h4 & nmask) | g4;

    let f0 = (h0 | (h1 << 26)) as u32;
    let f1 = ((h1 >> 6) | (h2 << 20)) as u32;
    let f2 = ((h2 >> 12) | (h3 << 14)) as u32;
    let f3 = ((h3 >> 18) | (h4 << 8)) as u32;

    let s0 = u32::from_le_bytes(otk[16..20].try_into().unwrap()) as u64;
    let s1 = u32::from_le_bytes(otk[20..24].try_into().unwrap()) as u64;
    let s2 = u32::from_le_bytes(otk[24..28].try_into().unwrap()) as u64;
    let s3 = u32::from_le_bytes(otk[28..32].try_into().unwrap()) as u64;

    let sum0 = f0 as u64 + s0;
    let sum1 = f1 as u64 + s1 + (sum0 >> 32);
    let sum2 = f2 as u64 + s2 + (sum1 >> 32);
    let sum3 = f3 as u64 + s3 + (sum2 >> 32);

    let mut tag = [0u8; 16];
    tag[0..4].copy_from_slice(&(sum0 as u32).to_le_bytes());
    tag[4..8].copy_from_slice(&(sum1 as u32).to_le_bytes());
    tag[8..12].copy_from_slice(&(sum2 as u32).to_le_bytes());
    tag[12..16].copy_from_slice(&(sum3 as u32).to_le_bytes());
    tag
}

fn chacha20_poly1305_seal(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    plaintext: &[u8],
) -> (Vec<u8>, [u8; 16]) {
    let block0 = chacha20_block(key, 0, nonce);
    let otk: [u8; 32] = block0[..32].try_into().unwrap();
    let ciphertext = chacha20_xor(key, 1, nonce, plaintext);
    let tag = poly1305_mac(&otk, aad, &ciphertext);
    (ciphertext, tag)
}

fn chacha20_poly1305_open(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    ciphertext: &[u8],
    tag: &[u8; 16],
) -> Option<Vec<u8>> {
    let block0 = chacha20_block(key, 0, nonce);
    let otk: [u8; 32] = block0[..32].try_into().unwrap();
    let expected = poly1305_mac(&otk, aad, ciphertext);
    let mut diff = 0u8;
    for i in 0..16 {
        diff |= expected[i] ^ tag[i];
    }
    if diff != 0 {
        return None;
    }
    Some(chacha20_xor(key, 1, nonce, ciphertext))
}
