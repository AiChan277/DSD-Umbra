//! Lightweight MSB-first bit reader for ProRes/DNxHR frame headers and conformance tests.

/// Bounds-checked MSB-first bit reader over a byte slice.
pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    #[inline]
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    #[inline]
    pub fn bits_left(&self) -> usize {
        self.data.len().saturating_mul(8).saturating_sub(self.bit_pos)
    }

    #[inline]
    pub fn skip(&mut self, n: usize) -> Result<(), ()> {
        if n > self.bits_left() {
            return Err(());
        }
        self.bit_pos += n;
        Ok(())
    }

    #[inline]
    pub fn read_bits(&mut self, n: u32) -> Result<u32, ()> {
        let n_usize = n as usize;
        if n_usize == 0 {
            return Ok(0);
        }
        if n > 32 || n_usize > self.bits_left() {
            return Err(());
        }
        let mut out = 0u64;
        let mut remaining = n_usize;
        while remaining > 0 {
            let byte_idx = self.bit_pos >> 3;
            let bit_off = self.bit_pos & 7;
            let take = (8 - bit_off).min(remaining);
            let byte = self.data.get(byte_idx).copied().ok_or(())?;
            let shift = 8 - bit_off - take;
            let mask = ((1u16 << take) - 1) as u8;
            let chunk = (byte >> shift) & mask;
            out = (out << take) | u64::from(chunk);
            self.bit_pos += take;
            remaining -= take;
        }
        Ok(out as u32)
    }
}
