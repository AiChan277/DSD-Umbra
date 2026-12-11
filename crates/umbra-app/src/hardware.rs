//! Hardware adapter diagnostics & OS memory budget helpers (`ARCHITECTURE §6.1.1 GV-6..GV-9`,
//! `§9.3`). Connects `umbra_gpu` adapter/budget policy with Windows DXGI queries in `umbra_ffi`.

use umbra_ffi::{DxgiAdapterMemoryInfo, dxgi_query_adapter_memory};
use umbra_gpu::budget::{AdapterMemoryBudgets, OsMemorySnapshot, compute_adapter_budgets};
use umbra_gpu::device::{AdapterSummary, GpuBackend, GpuDevice, enumerate_adapters};
use umbra_ui::hardware::{HardwareAdapterInfo, HardwareStatusSnapshot};

/// Convert an FFI DXGI memory query into `umbra_gpu`'s OS memory snapshot.
#[must_use]
pub fn dxgi_to_os_snapshot(dxgi: &DxgiAdapterMemoryInfo) -> OsMemorySnapshot {
    if !dxgi.found {
        return OsMemorySnapshot::default();
    }
    OsMemorySnapshot {
        local_budget_bytes: dxgi.local.budget_bytes,
        non_local_budget_bytes: dxgi.non_local.budget_bytes,
        dedicated_vram_bytes: dxgi.dedicated_vram_bytes,
        shared_sys_bytes: dxgi.shared_sys_bytes,
    }
}

/// Query DXGI memory info for `summary` (empty snapshot off Windows or when unmatched).
#[must_use]
pub fn query_adapter_memory(
    summary: &AdapterSummary,
) -> (DxgiAdapterMemoryInfo, OsMemorySnapshot, AdapterMemoryBudgets) {
    let dxgi = dxgi_query_adapter_memory(summary.vendor, summary.device, &summary.name);
    let os = dxgi_to_os_snapshot(&dxgi);
    let budgets = compute_adapter_budgets(summary.device_type, os);
    (dxgi, os, budgets)
}

/// Collect full UI hardware diagnostics across all enumerated adapters.
#[must_use]
pub fn collect_adapter_rows(backend: GpuBackend) -> Vec<HardwareAdapterInfo> {
    enumerate_adapters(backend)
        .into_iter()
        .map(|s| {
            let (dxgi, _, budgets) = query_adapter_memory(&s);
            let (os_budget_bytes, os_usage_bytes) = if dxgi.found {
                if budgets.integrated_shared {
                    (
                        dxgi.shared_sys_bytes.max(dxgi.non_local.budget_bytes),
                        dxgi.non_local.current_usage_bytes.max(dxgi.local.current_usage_bytes),
                    )
                } else {
                    (dxgi.local.budget_bytes, dxgi.local.current_usage_bytes)
                }
            } else {
                (budgets.os_budget_bytes, 0)
            };
            HardwareAdapterInfo {
                index: s.index,
                name: s.name,
                vendor_id: s.vendor,
                vendor_name: s.vendor_name.to_owned(),
                device_id: s.device,
                backend: format!("{:?}", s.backend),
                device_type: format!("{:?}", s.device_type),
                driver: if s.driver_info.is_empty() {
                    s.driver
                } else {
                    format!("{} ({})", s.driver, s.driver_info)
                },
                max_tex_2d: s.max_texture_dimension_2d,
                os_budget_bytes,
                os_usage_bytes,
                render_graph_budget_bytes: budgets.render_graph_bytes,
                integrated_shared: budgets.integrated_shared,
                proxies_default_above_1080p: budgets.proxies_default_above_1080p,
                is_warp: s.is_warp,
            }
        })
        .collect()
}

/// Parameters required to assemble a complete `HardwareStatusSnapshot` for Preferences.
pub struct HardwareStatusArgs<'a> {
    pub gpu: &'a GpuDevice,
    pub dxgi: &'a DxgiAdapterMemoryInfo,
    pub adapters: Vec<HardwareAdapterInfo>,
    pub graph_budget_bytes: u64,
    pub watcher_registered: bool,
    pub budget_change_events: u64,
    pub recovery_count: u64,
    pub last_notice: Option<String>,
}

/// Build the snapshot rendered in `Preferences > Hardware`.
#[must_use]
pub fn build_hardware_status_snapshot(args: HardwareStatusArgs<'_>) -> HardwareStatusSnapshot {
    let info = args.gpu.info();
    let os = dxgi_to_os_snapshot(args.dxgi);
    let budgets = args.gpu.budgets_with_os(os);
    let (os_budget_bytes, os_usage_bytes) = if args.dxgi.found {
        if budgets.integrated_shared {
            (
                args.dxgi.shared_sys_bytes.max(args.dxgi.non_local.budget_bytes),
                args.dxgi.non_local.current_usage_bytes.max(args.dxgi.local.current_usage_bytes),
            )
        } else {
            (args.dxgi.local.budget_bytes, args.dxgi.local.current_usage_bytes)
        }
    } else {
        (budgets.os_budget_bytes, 0)
    };
    HardwareStatusSnapshot {
        active_adapter_name: info.name.clone(),
        active_backend: format!("{:?}", info.backend),
        active_vendor_name: info.vendor_name.to_owned(),
        active_vendor_id: info.vendor,
        active_device_id: info.device,
        active_device_type: format!("{:?}", info.device_type),
        active_driver: if info.driver_info.is_empty() {
            info.driver.clone()
        } else {
            format!("{} ({})", info.driver, info.driver_info)
        },
        os_budget_bytes,
        os_usage_bytes,
        render_graph_budget_bytes: args.graph_budget_bytes,
        budget_watcher_registered: args.watcher_registered,
        budget_change_events: args.budget_change_events,
        recovery_count: args.recovery_count,
        integrated_shared: budgets.integrated_shared,
        proxies_default_above_1080p: budgets.proxies_default_above_1080p,
        last_notice: args.last_notice,
        adapters: args.adapters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use umbra_gpu::device::{AdapterSelector, GpuConfig};
    use umbra_gpu::wgpu;
    use umbra_ui::hardware::format_usage_bytes;

    #[test]
    fn info_dxgi_local_usage_is_queried_and_tracks_live_gpu_allocations() {
        let Ok(gpu) = GpuDevice::new(&GpuConfig {
            backend: GpuBackend::Auto,
            selector: AdapterSelector::Auto,
        }) else {
            return;
        };
        let (dxgi_before, _, _) = query_adapter_memory(gpu.info());
        if cfg!(target_os = "windows") {
            assert!(dxgi_before.found);
            assert!(dxgi_before.local.queried);
            assert_ne!(
                format_usage_bytes(
                    dxgi_before.local.current_usage_bytes,
                    dxgi_before.local.queried
                ),
                "n/a"
            );
        }

        // Allocate a real GPU texture and confirm DXGI CurrentUsage reflects it.
        let tex = gpu.alloc_texture(
            umbra_gpu::memory::MemPool::Viewer,
            &wgpu::TextureDescriptor {
                label: Some("umbra-dxgi-local-usage-probe"),
                size: wgpu::Extent3d { width: 2048, height: 2048, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
        );
        let (dxgi_after, _, _) = query_adapter_memory(gpu.info());
        drop(tex);
        if cfg!(target_os = "windows") {
            assert!(dxgi_after.local.queried);
            assert!(
                dxgi_after.local.current_usage_bytes > 0,
                "DXGI QueryVideoMemoryInfo CurrentUsage must report active VRAM usage after texture allocation"
            );
        }
    }
}
