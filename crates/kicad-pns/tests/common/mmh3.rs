//! `MMH3_HASH` (MurmurHash3 x64_128, streaming) port of KiCad's
//! `include/mmh3_hash.h` + `hash_128.h`, used by the PNS regression harness to
//! match a `pns.log` `board_hash` to its `.kicad_pcb` file
//! (`IO_UTILS::fileHashMMH3`, seed `0x68AF835D`, 1024-byte chunks).
//!
//! Because the file is streamed in 1024-byte chunks and 1024 is a multiple of
//! 16, no partial 16-byte block ever crosses a chunk boundary, so hashing the
//! whole buffer in one pass is bit-identical to the C++ streaming loop.

#![allow(dead_code)]

const C1: u64 = 0x87c3_7b91_1142_53d5;
const C2: u64 = 0x4cf5_ad43_2745_937f;

#[inline]
fn rotl64(x: u64, r: u32) -> u64 {
    x.rotate_left(r)
}

#[inline]
fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^= k >> 33;
    k
}

/// MurmurHash3 x64_128 over `data` with the KiCad file seed; returns the
/// `HASH_128::ToString()` value (32 uppercase hex chars).
pub fn file_hash_mmh3(data: &[u8]) -> String {
    let seed: u32 = 0x68AF_835D;
    let mut h1: u64 = seed as u64;
    let mut h2: u64 = seed as u64;

    let nblocks = data.len() / 16;
    for i in 0..nblocks {
        let base = i * 16;
        let k1 = u64::from_le_bytes(data[base..base + 8].try_into().unwrap());
        let k2 = u64::from_le_bytes(data[base + 8..base + 16].try_into().unwrap());

        let mut k1 = k1.wrapping_mul(C1);
        k1 = rotl64(k1, 31);
        k1 = k1.wrapping_mul(C2);
        h1 ^= k1;
        h1 = rotl64(h1, 27);
        h1 = h1.wrapping_add(h2);
        h1 = h1.wrapping_mul(5).wrapping_add(0x52dc_e729);

        let mut k2 = k2.wrapping_mul(C2);
        k2 = rotl64(k2, 33);
        k2 = k2.wrapping_mul(C1);
        h2 ^= k2;
        h2 = rotl64(h2, 31);
        h2 = h2.wrapping_add(h1);
        h2 = h2.wrapping_mul(5).wrapping_add(0x3849_5ab5);
    }

    // len is uint32_t in the C++ (truncates for files > 4 GiB; never here).
    let len = data.len() as u32;
    let tail = &data[nblocks * 16..];
    let mut k1: u64 = 0;
    let mut k2: u64 = 0;
    let t = |i: usize| tail[i] as u64;
    let rem = (len & 15) as usize;
    if rem >= 15 {
        k2 ^= t(14) << 48;
    }
    if rem >= 14 {
        k2 ^= t(13) << 40;
    }
    if rem >= 13 {
        k2 ^= t(12) << 32;
    }
    if rem >= 12 {
        k2 ^= t(11) << 24;
    }
    if rem >= 11 {
        k2 ^= t(10) << 16;
    }
    if rem >= 10 {
        k2 ^= t(9) << 8;
    }
    if rem >= 9 {
        k2 ^= t(8);
        k2 = k2.wrapping_mul(C2);
        k2 = rotl64(k2, 33);
        k2 = k2.wrapping_mul(C1);
        h2 ^= k2;
    }
    if rem >= 8 {
        k1 ^= t(7) << 56;
    }
    if rem >= 7 {
        k1 ^= t(6) << 48;
    }
    if rem >= 6 {
        k1 ^= t(5) << 40;
    }
    if rem >= 5 {
        k1 ^= t(4) << 32;
    }
    if rem >= 4 {
        k1 ^= t(3) << 24;
    }
    if rem >= 3 {
        k1 ^= t(2) << 16;
    }
    if rem >= 2 {
        k1 ^= t(1) << 8;
    }
    if rem >= 1 {
        k1 ^= t(0);
        k1 = k1.wrapping_mul(C1);
        k1 = rotl64(k1, 31);
        k1 = k1.wrapping_mul(C2);
        h1 ^= k1;
    }

    h1 ^= len as u64;
    h2 ^= len as u64;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix64(h1);
    h2 = fmix64(h2);
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);

    format!("{h1:016X}{h2:016X}")
}
