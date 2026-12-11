//! Origin: storytold/craft-libs (commit f9bc79a98c309c908380f4b75015384ba6ccc324)
//!   crates/video/src/prores/bits.rs
//!   Licence: MIT OR Apache-2.0.
//!
//! Fast MSB-first bit reader and writer for ProRes slice payloads.

use super::tables::Codebook;

/// Bit reader over one slice component with a 64-bit MSB-aligned cache.
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    next: usize,
    cache: u64,
    avail: u32,
}

impl<'a> Reader<'a> {
    #[inline]
    pub fn new(data: &'a [u8]) -> Self {
        let mut r = Self { data, next: 0, cache: 0, avail: 0 };
        r.refill();
        r
    }

    #[inline(always)]
    fn refill(&mut self) {
        if self.avail >= 56 {
            return;
        }
        if let Some(s) = self.data.get(self.next..self.next + 8) {
            let w = u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
            self.cache |= w >> self.avail;
            self.next += ((63 - self.avail) >> 3) as usize;
            self.avail |= 56;
        } else {
            while self.avail <= 56 {
                let b = self.data.get(self.next).copied().unwrap_or(0) as u64;
                self.cache |= b << (56 - self.avail);
                self.avail += 8;
                self.next += 1;
            }
        }
    }

    #[inline(always)]
    fn consume(&mut self, n: u32) {
        self.cache = if n >= 64 { 0 } else { self.cache << n };
        self.avail -= n;
    }

    #[inline]
    fn consumed(&self) -> usize {
        self.next * 8 - self.avail as usize
    }

    #[inline]
    pub fn bits_left(&self) -> isize {
        (self.data.len() * 8) as isize - self.consumed() as isize
    }

    #[inline]
    pub fn overrun(&self) -> bool {
        self.consumed() > self.data.len() * 8
    }

    #[inline(always)]
    pub fn only_padding_left(&mut self) -> bool {
        let left = self.bits_left();
        if left > 56 {
            return false;
        }
        if left <= 0 {
            return true;
        }
        self.refill();
        self.cache >> (64 - left as u32) == 0
    }

    #[inline]
    pub fn read(&mut self, n: u32) -> u32 {
        debug_assert!(n <= 32);
        if n == 0 {
            return 0;
        }
        self.refill();
        let v = (self.cache >> (64 - n)) as u32;
        self.consume(n);
        v
    }

    #[inline(always)]
    pub fn read_bit(&mut self) -> bool {
        if self.avail == 0 {
            self.refill();
        }
        let b = self.cache >> 63 == 1;
        self.consume(1);
        b
    }

    #[inline(always)]
    pub fn read_cw(&mut self, cb: Codebook) -> Option<u32> {
        self.refill();
        let w = self.cache;
        let q = w.leading_zeros();
        let rq = cb.rice_q_max as u32;
        if q <= rq {
            let rice = cb.rice as u32;
            let len = q + 1 + rice;
            let low = if rice == 0 { 0 } else { ((w << (q + 1)) >> (64 - rice)) as u32 };
            self.consume(len);
            Some((q << rice) | low)
        } else {
            let exp = cb.exp as u32;
            let len = 2 * q - rq + exp;
            if len > 56 {
                return None;
            }
            let code = w >> (64 - len);
            self.consume(len);
            let v = code - (1u64 << exp) + (((rq + 1) as u64) << cb.rice);
            u32::try_from(v).ok()
        }
    }
}

/// Number of bits of the codeword for `val` in codebook `cb`.
#[inline]
pub(crate) fn cw_len(cb: Codebook, val: u32) -> u32 {
    let rq = cb.rice_q_max as u32;
    let rice = cb.rice as u32;
    let rice_span = (rq + 1) << rice;
    if val < rice_span {
        (val >> rice) + 1 + rice
    } else {
        let exp = cb.exp as u32;
        let v = (val - rice_span) as u64 + (1u64 << exp);
        let nbits = 64 - v.leading_zeros();
        let n = nbits - exp - 1;
        (rq + 1 + n) + nbits
    }
}

/// MSB-first bit writer. Bits collect in a 64-bit accumulator and leave it 32 at a time
/// (`n < 32` between calls), so one codeword costs one accumulator update.
#[derive(Default)]
pub(crate) struct Writer {
    pub buf: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_capacity(bytes: usize) -> Self {
        Self { buf: Vec::with_capacity(bytes), acc: 0, n: 0 }
    }

    pub fn finish(mut self) -> Vec<u8> {
        while self.n >= 8 {
            self.n -= 8;
            self.buf.push((self.acc >> self.n) as u8);
        }
        if self.n > 0 {
            self.buf.push((self.acc << (8 - self.n)) as u8);
            self.n = 0;
        }
        self.buf
    }

    /// Append the low `bits` (<= 32) bits of `v`; `v` must not have higher bits set.
    #[inline(always)]
    fn put_bits(&mut self, v: u64, bits: u32) {
        self.acc = (self.acc << bits) | v;
        self.n += bits;
        if self.n >= 32 {
            self.n -= 32;
            self.buf.extend_from_slice(&((self.acc >> self.n) as u32).to_be_bytes());
            self.acc &= (1u64 << self.n) - 1;
        }
    }

    /// Append `len` bits of `v` (`v < 2^len`, `len <= 64`).
    #[inline(always)]
    fn put_long(&mut self, v: u64, len: u32) {
        if len <= 32 {
            self.put_bits(v, len);
        } else {
            self.put_bits(v >> 32, len - 32);
            self.put_bits(v & 0xffff_ffff, 32);
        }
    }

    #[inline]
    pub fn put(&mut self, val: u32, bits: u32) {
        debug_assert!(bits <= 32);
        if bits == 0 {
            return;
        }
        self.put_bits(u64::from(val) & ((1u64 << bits) - 1), bits);
    }

    #[inline]
    pub fn put_cw(&mut self, cb: Codebook, val: u32) {
        let rq = cb.rice_q_max as u32;
        let rice = cb.rice as u32;
        let rice_span = (rq + 1) << rice;
        if val < rice_span {
            // `q` zeros, a one, then the `rice` low bits: one codeword of `q + 1 + rice` bits.
            let q = val >> rice;
            let v = (1u64 << rice) | u64::from(val & ((1 << rice) - 1));
            self.put_long(v, q + 1 + rice);
        } else {
            // `rq + 1 + n` zeros followed by `v` in `nbits` bits.
            let exp = cb.exp as u32;
            let v = (val - rice_span) as u64 + (1u64 << exp);
            let nbits = 64 - v.leading_zeros();
            let n = nbits - exp - 1;
            let zeros = rq + 1 + n;
            if zeros + nbits <= 64 {
                self.put_long(v, zeros + nbits);
            } else {
                self.put_long(0, zeros);
                self.put_long(v, nbits);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::prores::tables::*;

    #[test]
    fn codeword_roundtrip_all_codebooks() {
        let mut books = vec![FIRST_DC_CB];
        books.extend_from_slice(&DC_CB);
        books.extend_from_slice(&RUN_CB);
        books.extend_from_slice(&LEVEL_CB);
        let vals: Vec<u32> = (0..300).chain([1000, 4095, 65535, 1 << 20]).collect();
        for cb in books {
            let mut w = Writer::new();
            let mut total = 0;
            for &v in &vals {
                w.put_cw(cb, v);
                total += cw_len(cb, v);
            }
            let bits = w.buf.len() as u32 * 8 + w.n;
            assert_eq!(bits, total);
            let data = w.finish();
            let mut r = Reader::new(&data);
            for &v in &vals {
                assert_eq!(r.read_cw(cb), Some(v), "{cb:?}");
            }
            assert!(!r.overrun());
        }
    }
}
