//! RGBA32F memory accounting (`docs/ARCHITECTURE.md` §6.2, §6.5).
//!
//! A UHD RGBA32F frame is 3840·2160·16 B = 132.7 MB. The render graph aliases
//! transient textures whose lifetimes do not overlap, so peak memory is the
//! maximum *live* set, not the sum of all passes. The pool refuses to grow past
//! the budget and the scheduler then splits work into tiles (§6.4).

use crate::PIPELINE_BYTES_PER_TEXEL;

#[must_use]
pub const fn texture_bytes(width: u32, height: u32) -> u64 {
    width as u64 * height as u64 * PIPELINE_BYTES_PER_TEXEL
}

/// Default budget as a fraction of the adapter's reported VRAM (or of a fixed
/// 4 GiB when the backend cannot report it).
#[must_use]
pub fn default_budget(vram_bytes: Option<u64>) -> u64 {
    const FALLBACK: u64 = 4 << 30;
    vram_bytes.map_or(FALLBACK, |v| v / 10 * 6)
}

/// A transient resource lifetime in pass indices `[first, last]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lifetime {
    pub first: usize,
    pub last: usize,
    pub bytes: u64,
}

/// Peak bytes when transients are aliased (interval sweep). This is the
/// number the render graph compares against the budget before execution.
#[must_use]
pub fn peak_aliased_bytes(lifetimes: &[Lifetime]) -> u64 {
    let mut events: Vec<(usize, i8, u64)> = Vec::with_capacity(lifetimes.len() * 2);
    for l in lifetimes {
        events.push((l.first, 1, l.bytes));
        events.push((l.last + 1, -1, l.bytes));
    }
    // Frees before allocations at the same index.
    events.sort_by_key(|&(i, kind, _)| (i, kind));
    let (mut live, mut peak) = (0u64, 0u64);
    for (_, kind, bytes) in events {
        if kind > 0 {
            live += bytes;
            peak = peak.max(live);
        } else {
            live = live.saturating_sub(bytes);
        }
    }
    peak
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uhd_frame_size() {
        assert_eq!(texture_bytes(3840, 2160), 132_710_400);
    }

    #[test]
    fn aliasing_reduces_peak() {
        let f = texture_bytes(1920, 1080);
        // A -> B -> C chain where each texture dies after the next pass.
        let l = [
            Lifetime { first: 0, last: 1, bytes: f },
            Lifetime { first: 1, last: 2, bytes: f },
            Lifetime { first: 2, last: 3, bytes: f },
        ];
        assert_eq!(peak_aliased_bytes(&l), 2 * f);
    }
}
