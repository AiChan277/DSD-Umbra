// DSD Umbra — Windows DXGI 1.4 memory budget & change notification implementation.
#include "umbra/dxgi_memory.hpp"

#include <algorithm>
#include <cctype>
#include <cstring>
#include <string_view>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <psapi.h>
#include <dxgi1_4.h>
#endif

namespace umbra::gpu_sys {

#ifdef _WIN32

namespace {

template <typename T>
class ComPtr {
public:
    ComPtr() = default;
    ~ComPtr() { reset(); }
    ComPtr(const ComPtr&) = delete;
    ComPtr& operator=(const ComPtr&) = delete;
    ComPtr(ComPtr&& other) noexcept : ptr_(other.ptr_) { other.ptr_ = nullptr; }
    ComPtr& operator=(ComPtr&& other) noexcept {
        if (this != &other) {
            reset();
            ptr_ = other.ptr_;
            other.ptr_ = nullptr;
        }
        return *this;
    }

    void reset() noexcept {
        if (ptr_ != nullptr) {
            ptr_->Release();
            ptr_ = nullptr;
        }
    }

    [[nodiscard]] T** put() noexcept {
        reset();
        return &ptr_;
    }
    [[nodiscard]] T* get() const noexcept { return ptr_; }
    [[nodiscard]] T* detach() noexcept {
        T* out = ptr_;
        ptr_ = nullptr;
        return out;
    }
    T* operator->() const noexcept { return ptr_; }
    explicit operator bool() const noexcept { return ptr_ != nullptr; }

private:
    T* ptr_{nullptr};
};

std::string wide_to_utf8(const wchar_t* wstr) {
    if (wstr == nullptr || wstr[0] == L'\0') {
        return {};
    }
    const int needed = ::WideCharToMultiByte(CP_UTF8, 0, wstr, -1, nullptr, 0, nullptr, nullptr);
    if (needed <= 1) {
        return {};
    }
    std::string out(static_cast<std::size_t>(needed - 1), '\0');
    ::WideCharToMultiByte(CP_UTF8, 0, wstr, -1, out.data(), needed, nullptr, nullptr);
    return out;
}

std::string to_lower_ascii(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (unsigned char c : s) {
        out.push_back(static_cast<char>(std::tolower(c)));
    }
    return out;
}

DxgiMemorySegment query_segment(IDXGIAdapter3* adapter3, DXGI_MEMORY_SEGMENT_GROUP group) {
    DxgiMemorySegment seg{};
    if (adapter3 == nullptr) {
        return seg;
    }
    DXGI_QUERY_VIDEO_MEMORY_INFO info{};
    if (SUCCEEDED(adapter3->QueryVideoMemoryInfo(0, group, &info))) {
        seg.queried = true;
        seg.budget_bytes = info.Budget;
        seg.current_usage_bytes = info.CurrentUsage;
        seg.available_for_reservation_bytes = info.AvailableForReservation;
        seg.current_reservation_bytes = info.CurrentReservation;
    }
    return seg;
}

DxgiAdapterMemoryInfo fill_adapter_info(
    std::uint32_t index, IDXGIAdapter1* adapter1, IDXGIAdapter3* adapter3) {
    DxgiAdapterMemoryInfo out{};
    if (adapter1 == nullptr) {
        return out;
    }
    DXGI_ADAPTER_DESC1 desc{};
    if (FAILED(adapter1->GetDesc1(&desc))) {
        return out;
    }
    out.found = true;
    out.adapter_index = index;
    out.vendor_id = desc.VendorId;
    out.device_id = desc.DeviceId;
    out.subsys_id = desc.SubSysId;
    out.revision = desc.Revision;
    static_assert(sizeof(out.luid) == sizeof(desc.AdapterLuid), "LUID must be 8 bytes");
    std::memcpy(&out.luid, &desc.AdapterLuid, sizeof(out.luid));
    out.description = wide_to_utf8(desc.Description);
    out.dedicated_vram_bytes = static_cast<std::uint64_t>(desc.DedicatedVideoMemory);
    out.dedicated_sys_bytes = static_cast<std::uint64_t>(desc.DedicatedSystemMemory);
    out.shared_sys_bytes = static_cast<std::uint64_t>(desc.SharedSystemMemory);
    out.dxgi_flags = desc.Flags;
    if (adapter3 != nullptr) {
        out.local = query_segment(adapter3, DXGI_MEMORY_SEGMENT_GROUP_LOCAL);
        out.non_local = query_segment(adapter3, DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL);
    }
    return out;
}

struct MatchedAdapter {
    ComPtr<IDXGIAdapter1> adapter1;
    ComPtr<IDXGIAdapter3> adapter3;
    std::uint32_t index{0};
};

MatchedAdapter find_matching_adapter(
    std::uint32_t vendor_id, std::uint32_t device_id, const std::string& preferred_name) {
    MatchedAdapter best{};
    ComPtr<IDXGIFactory4> factory;
    if (FAILED(::CreateDXGIFactory1(IID_PPV_ARGS(factory.put()))) || !factory) {
        return best;
    }

    const std::string needle = to_lower_ascii(preferred_name);
    const bool want_warp = vendor_id == 0x1414U || needle.find("warp") != std::string::npos ||
                           needle.find("basic render") != std::string::npos;
    int best_score = -1;

    for (UINT idx = 0;; ++idx) {
        ComPtr<IDXGIAdapter1> adapter1;
        const HRESULT enum_hr = factory->EnumAdapters1(idx, adapter1.put());
        if (enum_hr == DXGI_ERROR_NOT_FOUND) {
            break;
        }
        if (FAILED(enum_hr) || !adapter1) {
            continue;
        }
        DXGI_ADAPTER_DESC1 desc{};
        if (FAILED(adapter1->GetDesc1(&desc))) {
            continue;
        }
        if (desc.VendorId != vendor_id) {
            continue;
        }
        if (device_id != 0 && desc.DeviceId != device_id) {
            continue;
        }
        const bool is_sw = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0;
        if (!want_warp && is_sw) {
            continue;
        }

        int score = 100;
        if (desc.DeviceId == device_id && device_id != 0) {
            score += 100;
        }
        if (!needle.empty()) {
            const std::string hay = to_lower_ascii(wide_to_utf8(desc.Description));
            if (hay == needle) {
                score += 50;
            } else if (hay.find(needle) != std::string::npos ||
                       needle.find(hay) != std::string::npos) {
                score += 25;
            }
        }
        if (score > best_score) {
            ComPtr<IDXGIAdapter3> adapter3;
            (void)adapter1->QueryInterface(IID_PPV_ARGS(adapter3.put()));
            best.adapter1 = std::move(adapter1);
            best.adapter3 = std::move(adapter3);
            best.index = idx;
            best_score = score;
        }
    }

    if (!best.adapter1 && want_warp) {
        ComPtr<IDXGIAdapter1> warp;
        if (SUCCEEDED(factory->EnumWarpAdapter(IID_PPV_ARGS(warp.put()))) && warp) {
            ComPtr<IDXGIAdapter3> warp3;
            (void)warp->QueryInterface(IID_PPV_ARGS(warp3.put()));
            best.adapter1 = std::move(warp);
            best.adapter3 = std::move(warp3);
            best.index = 0xFFFFU;
        }
    }

    return best;
}

}  // namespace

ProcessMemoryInfo query_process_memory() {
    ProcessMemoryInfo out;
    PROCESS_MEMORY_COUNTERS_EX counters{};
    counters.cb = sizeof(counters);
    if (::K32GetProcessMemoryInfo(::GetCurrentProcess(),
                                  reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&counters),
                                  sizeof(counters)) != 0) {
        out.queried = true;
        out.working_set_bytes = counters.WorkingSetSize;
        out.peak_working_set_bytes = counters.PeakWorkingSetSize;
        out.private_bytes = counters.PrivateUsage;
    }
    return out;
}

std::vector<DxgiAdapterMemoryInfo> enumerate_dxgi_adapters() {
    std::vector<DxgiAdapterMemoryInfo> out;
    ComPtr<IDXGIFactory4> factory;
    if (FAILED(::CreateDXGIFactory1(IID_PPV_ARGS(factory.put()))) || !factory) {
        return out;
    }

    for (UINT idx = 0;; ++idx) {
        ComPtr<IDXGIAdapter1> adapter1;
        const HRESULT enum_hr = factory->EnumAdapters1(idx, adapter1.put());
        if (enum_hr == DXGI_ERROR_NOT_FOUND) {
            break;
        }
        if (FAILED(enum_hr) || !adapter1) {
            continue;
        }
        ComPtr<IDXGIAdapter3> adapter3;
        (void)adapter1->QueryInterface(IID_PPV_ARGS(adapter3.put()));
        DxgiAdapterMemoryInfo info = fill_adapter_info(idx, adapter1.get(), adapter3.get());
        if (info.found) {
            out.push_back(std::move(info));
        }
    }
    return out;
}

DxgiAdapterMemoryInfo query_dxgi_adapter_memory(
    std::uint32_t vendor_id, std::uint32_t device_id, const std::string& preferred_name) {
    MatchedAdapter m = find_matching_adapter(vendor_id, device_id, preferred_name);
    if (!m.adapter1) {
        return DxgiAdapterMemoryInfo{};
    }
    return fill_adapter_info(m.index, m.adapter1.get(), m.adapter3.get());
}

struct DxgiBudgetWatcher::Impl {
    ComPtr<IDXGIAdapter1> adapter1;
    ComPtr<IDXGIAdapter3> adapter3;
    std::uint32_t index{0};
    HANDLE event_handle{nullptr};
    DWORD cookie{0};

    ~Impl() {
        if (adapter3 && cookie != 0) {
            adapter3->UnregisterVideoMemoryBudgetChangeNotification(cookie);
            cookie = 0;
        }
        if (event_handle != nullptr) {
            ::CloseHandle(event_handle);
            event_handle = nullptr;
        }
    }
};

DxgiBudgetWatcher::~DxgiBudgetWatcher() = default;
DxgiBudgetWatcher::DxgiBudgetWatcher(DxgiBudgetWatcher&& other) noexcept = default;
DxgiBudgetWatcher& DxgiBudgetWatcher::operator=(DxgiBudgetWatcher&& other) noexcept = default;

std::unique_ptr<DxgiBudgetWatcher> DxgiBudgetWatcher::open(
    std::uint32_t vendor_id, std::uint32_t device_id, const std::string& preferred_name) {
    auto watcher = std::make_unique<DxgiBudgetWatcher>();
    auto impl = std::make_unique<Impl>();

    MatchedAdapter m = find_matching_adapter(vendor_id, device_id, preferred_name);
    impl->adapter1 = std::move(m.adapter1);
    impl->adapter3 = std::move(m.adapter3);
    impl->index = m.index;

    if (impl->adapter3) {
        impl->event_handle = ::CreateEventW(nullptr, FALSE, FALSE, nullptr);
        if (impl->event_handle != nullptr) {
            DWORD cookie = 0;
            if (SUCCEEDED(impl->adapter3->RegisterVideoMemoryBudgetChangeNotificationEvent(
                    impl->event_handle, &cookie))) {
                impl->cookie = cookie;
                watcher->registered_ = true;
            } else {
                ::CloseHandle(impl->event_handle);
                impl->event_handle = nullptr;
            }
        }
    }

    watcher->impl_ = std::move(impl);
    return watcher;
}

DxgiAdapterMemoryInfo DxgiBudgetWatcher::current() const {
    if (!impl_ || !impl_->adapter1) {
        return DxgiAdapterMemoryInfo{};
    }
    return fill_adapter_info(impl_->index, impl_->adapter1.get(), impl_->adapter3.get());
}

bool DxgiBudgetWatcher::poll_changed(DxgiAdapterMemoryInfo& out) const {
    if (!impl_ || !registered_ || impl_->event_handle == nullptr) {
        return false;
    }
    if (::WaitForSingleObject(impl_->event_handle, 0) == WAIT_OBJECT_0) {
        out = current();
        return out.found;
    }
    return false;
}

#else

struct DxgiBudgetWatcher::Impl {};

DxgiBudgetWatcher::~DxgiBudgetWatcher() = default;
DxgiBudgetWatcher::DxgiBudgetWatcher(DxgiBudgetWatcher&& other) noexcept = default;
DxgiBudgetWatcher& DxgiBudgetWatcher::operator=(DxgiBudgetWatcher&& other) noexcept = default;

ProcessMemoryInfo query_process_memory() { return ProcessMemoryInfo{}; }

std::vector<DxgiAdapterMemoryInfo> enumerate_dxgi_adapters() { return {}; }

DxgiAdapterMemoryInfo query_dxgi_adapter_memory(
    std::uint32_t, std::uint32_t, const std::string&) {
    return DxgiAdapterMemoryInfo{};
}

std::unique_ptr<DxgiBudgetWatcher> DxgiBudgetWatcher::open(
    std::uint32_t, std::uint32_t, const std::string&) {
    return std::make_unique<DxgiBudgetWatcher>();
}

DxgiAdapterMemoryInfo DxgiBudgetWatcher::current() const { return DxgiAdapterMemoryInfo{}; }

bool DxgiBudgetWatcher::poll_changed(DxgiAdapterMemoryInfo&) const { return false; }

#endif

}  // namespace umbra::gpu_sys
