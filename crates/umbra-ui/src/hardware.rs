//! GPU hardware summary & user preference selection types (`ARCHITECTURE §6.1.1 GV-6..GV-9`,
//! `§9.3`).
//!
//! `umbra-ui` never owns a GPU device; `umbra-app` pushes [`HardwareStatusSnapshot`] updates
//! from `umbra_gpu` + native DXGI queries and consumes [`HardwareApplyRequest`] emitted from
//! Preferences > Hardware.

/// Selectable GPU backend in Preferences > Hardware (`ARCH §6.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HardwareBackendChoice {
    #[default]
    Auto,
    Dx12,
    Vulkan,
    Metal,
}

impl HardwareBackendChoice {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Dx12, Self::Vulkan, Self::Metal];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Dx12 => "DX12",
            Self::Vulkan => "Vulkan",
            Self::Metal => "Metal",
        }
    }

    #[must_use]
    pub const fn cli_value(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dx12 => "dx12",
            Self::Vulkan => "vulkan",
            Self::Metal => "metal",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "dx12" | "d3d12" => Self::Dx12,
            "vulkan" | "vk" => Self::Vulkan,
            "metal" | "mtl" => Self::Metal,
            _ => Self::Auto,
        }
    }
}

/// Enumerated GPU adapter row shown in Preferences > Hardware (`GV-6`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareAdapterInfo {
    pub index: usize,
    pub name: String,
    pub vendor_id: u32,
    pub vendor_name: String,
    pub device_id: u32,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub max_tex_2d: u32,
    pub os_budget_bytes: u64,
    pub os_usage_bytes: u64,
    pub render_graph_budget_bytes: u64,
    pub integrated_shared: bool,
    pub proxies_default_above_1080p: bool,
    pub is_warp: bool,
}

/// Live GPU + OS memory snapshot displayed in Preferences > Hardware (`GV-6..GV-9`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HardwareStatusSnapshot {
    pub active_adapter_name: String,
    pub active_backend: String,
    pub active_vendor_name: String,
    pub active_vendor_id: u32,
    pub active_device_id: u32,
    pub active_device_type: String,
    pub active_driver: String,
    pub os_budget_bytes: u64,
    pub os_usage_bytes: u64,
    pub render_graph_budget_bytes: u64,
    pub budget_watcher_registered: bool,
    pub budget_change_events: u64,
    pub recovery_count: u64,
    pub integrated_shared: bool,
    pub proxies_default_above_1080p: bool,
    pub last_notice: Option<String>,
    pub adapters: Vec<HardwareAdapterInfo>,
}

/// One pool row of Help > Memory (`ARCHITECTURE.md` 9.5 ME-10).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryPoolRow {
    pub name: String,
    pub live_bytes: u64,
    pub peak_bytes: u64,
    pub budget_bytes: Option<u64>,
    pub live_count: usize,
}

/// Data of the Help > Memory panel, refreshed by the app while the panel is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryPanelSnapshot {
    pub pools: Vec<MemoryPoolRow>,
    pub ledger_total_bytes: u64,
    pub ram_working_set_bytes: Option<u64>,
    pub vram_os_usage_bytes: Option<u64>,
    pub allocator_untracked_bytes: Option<u64>,
}

/// Action emitted when the user clicks Apply in Preferences > Hardware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareApplyRequest {
    pub backend: HardwareBackendChoice,
    pub adapter_selector: String,
}

/// Format a byte count cleanly in MiB/GiB for UI display without literal prefixes.
#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else if bytes > 0 {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else {
        "n/a".to_owned()
    }
}

/// Format a queried OS memory usage byte count (`"0 B"` when validly queried at zero,
/// `"n/a"` only when `queried` is false).
#[must_use]
pub fn format_usage_bytes(bytes: u64, queried: bool) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const KIB: f64 = 1024.0;
    if !queried {
        return "n/a".to_owned();
    }
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_usage_distinguishes_zero_from_unqueried() {
        assert_eq!(format_usage_bytes(0, false), "n/a");
        assert_eq!(format_usage_bytes(0, true), "0 B");
        assert_eq!(format_usage_bytes(512 * 1024, true), "512.0 KiB");
        assert_eq!(format_usage_bytes(32 * 1024 * 1024, true), "32.0 MiB");
    }
}
