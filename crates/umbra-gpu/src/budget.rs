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

/// OS-reported adapter video/shared memory snapshot (populated from DXGI on Windows, `GV-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OsMemorySnapshot {
    pub local_budget_bytes: u64,
    pub non_local_budget_bytes: u64,
    pub dedicated_vram_bytes: u64,
    pub shared_sys_bytes: u64,
}

/// Derived Umbra pool budgets (`ARCH §9.3`, `GV-8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdapterMemoryBudgets {
    pub os_budget_bytes: u64,
    pub usable_budget_bytes: u64,
    pub render_graph_bytes: u64,
    pub gpu_cache_bytes: u64,
    pub neural_bytes: u64,
    pub integrated_shared: bool,
    pub proxies_default_above_1080p: bool,
    pub cache_rgba16f_only: bool,
}

fn pct(bytes: u64, percent: u64) -> u64 {
    ((u128::from(bytes) * u128::from(percent)) / 100) as u64
}

/// Compute per-pool budgets from adapter type and OS memory limits (`ARCH §9.3`, `GV-8`).
#[must_use]
pub fn compute_adapter_budgets(
    device_type: wgpu::DeviceType,
    os: OsMemorySnapshot,
) -> AdapterMemoryBudgets {
    const FALLBACK_4GIB: u64 = 4 << 30;
    const FALLBACK_2GIB: u64 = 2 << 30;

    match device_type {
        wgpu::DeviceType::IntegratedGpu => {
            let shared =
                os.shared_sys_bytes.max(os.non_local_budget_bytes).max(os.local_budget_bytes);
            let effective = if shared > 0 { shared } else { FALLBACK_4GIB };
            // GV-8: 50% of shared budget usable; ARCH §9.3: 30% render graph, 10% GPU cache, 15% neural.
            AdapterMemoryBudgets {
                os_budget_bytes: effective,
                usable_budget_bytes: pct(effective, 50),
                render_graph_bytes: pct(effective, 30),
                gpu_cache_bytes: pct(effective, 10),
                neural_bytes: pct(effective, 15),
                integrated_shared: true,
                proxies_default_above_1080p: true,
                cache_rgba16f_only: true,
            }
        }
        wgpu::DeviceType::Cpu => {
            let raw = os.shared_sys_bytes.max(os.local_budget_bytes);
            let effective = if raw > 0 { raw.min(FALLBACK_4GIB) } else { FALLBACK_2GIB };
            let usable = pct(effective, 50);
            AdapterMemoryBudgets {
                os_budget_bytes: effective,
                usable_budget_bytes: usable,
                render_graph_bytes: pct(usable, 50),
                gpu_cache_bytes: pct(usable, 20),
                neural_bytes: pct(usable, 25),
                integrated_shared: true,
                proxies_default_above_1080p: true,
                cache_rgba16f_only: true,
            }
        }
        _ => {
            let raw = if os.local_budget_bytes > 0 {
                os.local_budget_bytes
            } else {
                os.dedicated_vram_bytes
            };
            let effective = if raw > 0 { raw } else { FALLBACK_4GIB };
            // ARCH §9.3 discrete GPU: 50% render graph, 20% GPU caches, 25% Neural Engine.
            AdapterMemoryBudgets {
                os_budget_bytes: effective,
                usable_budget_bytes: effective,
                render_graph_bytes: pct(effective, 50),
                gpu_cache_bytes: pct(effective, 20),
                neural_bytes: pct(effective, 25),
                integrated_shared: false,
                proxies_default_above_1080p: false,
                cache_rgba16f_only: true,
            }
        }
    }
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

    #[test]
    fn discrete_and_integrated_budgets_follow_arch_9_3_and_gv_8() {
        let discrete = compute_adapter_budgets(
            wgpu::DeviceType::DiscreteGpu,
            OsMemorySnapshot {
                local_budget_bytes: 8 << 30,
                non_local_budget_bytes: 16 << 30,
                dedicated_vram_bytes: 8 << 30,
                shared_sys_bytes: 16 << 30,
            },
        );
        assert_eq!(discrete.render_graph_bytes, 4 << 30);
        assert!(!discrete.integrated_shared);
        assert!(!discrete.proxies_default_above_1080p);

        let igpu = compute_adapter_budgets(
            wgpu::DeviceType::IntegratedGpu,
            OsMemorySnapshot {
                local_budget_bytes: 512 << 20,
                non_local_budget_bytes: 10 << 30,
                dedicated_vram_bytes: 128 << 20,
                shared_sys_bytes: 10 << 30,
            },
        );
        assert!(igpu.integrated_shared);
        assert!(igpu.proxies_default_above_1080p);
        assert!(igpu.cache_rgba16f_only);
        assert_eq!(igpu.usable_budget_bytes, 5 << 30);
        assert_eq!(igpu.render_graph_bytes, 3 << 30);
    }
}
