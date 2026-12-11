// DSD Umbra — DXGI adapter memory budget and change notifications (ARCHITECTURE GV-8, §9.3).
// Pure C++20 public header; zero dependency on cxx (HR-03).
#pragma once

#include <cstdint>
#include <memory>
#include <string>
#include <vector>

namespace umbra::gpu_sys {

struct DxgiMemorySegment {
    bool queried{false};
    std::uint64_t budget_bytes{0};
    std::uint64_t current_usage_bytes{0};
    std::uint64_t available_for_reservation_bytes{0};
    std::uint64_t current_reservation_bytes{0};
};

struct DxgiAdapterMemoryInfo {
    bool found{false};
    std::uint32_t adapter_index{0};
    std::uint32_t vendor_id{0};
    std::uint32_t device_id{0};
    std::uint32_t subsys_id{0};
    std::uint32_t revision{0};
    std::int64_t luid{0};
    std::string description;
    std::uint64_t dedicated_vram_bytes{0};
    std::uint64_t dedicated_sys_bytes{0};
    std::uint64_t shared_sys_bytes{0};
    std::uint32_t dxgi_flags{0};
    DxgiMemorySegment local;
    DxgiMemorySegment non_local;
};

/// Resident and committed memory of the current process (`--mem-report`, ARCHITECTURE ME-10).
struct ProcessMemoryInfo {
    bool queried{false};
    std::uint64_t working_set_bytes{0};
    std::uint64_t peak_working_set_bytes{0};
    std::uint64_t private_bytes{0};
};

/// Query `GetProcessMemoryInfo` for this process (Windows only; `queried == false` elsewhere).
[[nodiscard]] ProcessMemoryInfo query_process_memory();

/// Enumerate every DXGI adapter visible to the process (Windows only; empty on other OSes).
[[nodiscard]] std::vector<DxgiAdapterMemoryInfo> enumerate_dxgi_adapters();

/// Query current DXGI local and non-local memory info for `(vendor_id, device_id)` (GV-8).
[[nodiscard]] DxgiAdapterMemoryInfo query_dxgi_adapter_memory(
    std::uint32_t vendor_id, std::uint32_t device_id, const std::string& preferred_name = {});

/// RAII wrapper around `IDXGIAdapter3::RegisterVideoMemoryBudgetChangeNotificationEvent`.
class DxgiBudgetWatcher {
public:
    DxgiBudgetWatcher() = default;
    ~DxgiBudgetWatcher();

    DxgiBudgetWatcher(const DxgiBudgetWatcher&) = delete;
    DxgiBudgetWatcher& operator=(const DxgiBudgetWatcher&) = delete;
    DxgiBudgetWatcher(DxgiBudgetWatcher&& other) noexcept;
    DxgiBudgetWatcher& operator=(DxgiBudgetWatcher&& other) noexcept;

    /// Open a budget watcher for the DXGI adapter matching `(vendor_id, device_id)`.
    [[nodiscard]] static std::unique_ptr<DxgiBudgetWatcher> open(
        std::uint32_t vendor_id, std::uint32_t device_id, const std::string& preferred_name = {});

    /// True if OS budget-change notification event registration succeeded.
    [[nodiscard]] bool is_registered() const noexcept { return registered_; }

    /// Query the adapter's current DXGI memory info immediately.
    [[nodiscard]] DxgiAdapterMemoryInfo current() const;

    /// Non-blocking check for whether the OS signaled a budget change since the last poll.
    /// If true, refreshes `out` with the updated memory info.
    [[nodiscard]] bool poll_changed(DxgiAdapterMemoryInfo& out) const;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
    bool registered_{false};
};

}  // namespace umbra::gpu_sys
