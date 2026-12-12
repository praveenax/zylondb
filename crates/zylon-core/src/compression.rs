use std::io::{self, ErrorKind};

const MAGIC: &[u8; 4] = b"\x00ZLC";
const MIN_COMPRESS_LEN: usize = 64;
const WINDOW_SIZE: usize = 32_768;
const MIN_MATCH: usize = 4;
const MAX_MATCH: usize = 258;
const HASH_BITS: usize = 14;
const HASH_SIZE: usize = 1 << HASH_BITS;

/// Compress `input` if it is large enough and compresses smaller than the original.
/// Returns `None` when storing `input` uncompressed is smaller or equal.
pub(crate) fn compress_if_smaller(input: &[u8]) -> Option<Vec<u8>> {
    if input.len() < MIN_COMPRESS_LEN || input.len() > u32::MAX as usize {
        return None;
    }

    let compressed = lz_compress(input);
    // Header = 4-byte magic + 4-byte little-endian original length.
    if 8 + compressed.len() >= input.len() {
        return None;
    }

    let mut out = Vec::with_capacity(8 + compressed.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(input.len() as u32).to_le_bytes());
    out.extend_from_slice(&compressed);
    Some(out)
}

/// Decompress `data` if it carries the `MAGIC` header; otherwise return `data` unchanged.
pub(crate) fn decompress_if_needed(data: Vec<u8>) -> io::Result<Vec<u8>> {
    if data.len() >= 8 && &data[..4] == MAGIC {
        let orig_len = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
        lz_decompress(&data[8..], orig_len)
    } else {
        Ok(data)
    }
}

#[inline]
fn hash4(bytes: &[u8]) -> usize {
    let v = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    ((v.wrapping_mul(2_654_435_761)) >> (32 - HASH_BITS)) as usize & (HASH_SIZE - 1)
}

fn lz_compress(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() / 2);
    let mut table = vec![u32::MAX; HASH_SIZE];
    let mut pos = 0usize;
    let mut lit_start = 0usize;
    let len = input.len();

    while pos + MIN_MATCH <= len {
        let h = hash4(&input[pos..pos + 4]);
        let prev = table[h];
        table[h] = pos as u32;

        let mut best_len = 0usize;
        let mut best_dist = 0usize;

        if prev != u32::MAX {
            let p = prev as usize;
            let dist = pos - p;
            if dist > 0 && dist <= WINDOW_SIZE && input[p..p + 4] == input[pos..pos + 4] {
                let max_l = (len - pos).min(MAX_MATCH);
                let mut m = 4;
                while m < max_l && input[p + m] == input[pos + m] {
                    m += 1;
                }
                best_len = m;
                best_dist = dist;
            }
        }

        if best_len >= MIN_MATCH {
            flush_literals(&input[lit_start..pos], &mut out);
            // Match token: 1xxxxxxx (1 bit flag = 1, 7 bits len_minus_4) or extended if >= 131
            let l_adj = best_len - MIN_MATCH;
            if l_adj < 127 {
                out.push(0x80 | (l_adj as u8));
            } else {
                out.push(0xFF);
                out.push((l_adj - 127) as u8);
            }
            out.extend_from_slice(&(best_dist as u16).to_le_bytes());

            pos += best_len;
            lit_start = pos;
        } else {
            pos += 1;
        }
    }

    flush_literals(&input[lit_start..], &mut out);
    out
}

fn flush_literals(lits: &[u8], out: &mut Vec<u8>) {
    let mut offset = 0;
    while offset < lits.len() {
        // Literal token: 0xxxxxxx => 1..=128 literals (value = count - 1)
        let chunk = (lits.len() - offset).min(128);
        out.push((chunk - 1) as u8);
        out.extend_from_slice(&lits[offset..offset + chunk]);
        offset += chunk;
    }
}

fn lz_decompress(src: &[u8], orig_len: usize) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(orig_len);
    let mut i = 0usize;

    while i < src.len() {
        let tag = src[i];
        i += 1;
        if tag & 0x80 == 0 {
            let count = (tag as usize) + 1;
            if i + count > src.len() {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "Corrupt compressed literal run",
                ));
            }
            out.extend_from_slice(&src[i..i + count]);
            i += count;
        } else {
            let l_adj = if tag == 0xFF {
                if i >= src.len() {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "Truncated compressed match length",
                    ));
                }
                let extra = src[i] as usize;
                i += 1;
                127 + extra
            } else {
                (tag & 0x7F) as usize
            };
            let match_len = l_adj + MIN_MATCH;
            if i + 2 > src.len() {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "Truncated compressed match distance",
                ));
            }
            let dist = u16::from_le_bytes([src[i], src[i + 1]]) as usize;
            i += 2;
            if dist == 0 || dist > out.len() {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "Invalid compressed back-reference distance",
                ));
            }
            for _ in 0..match_len {
                let b = out[out.len() - dist];
                out.push(b);
            }
        }
    }

    if out.len() != orig_len {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Decompressed length mismatch",
        ));
    }
    Ok(out)
}
