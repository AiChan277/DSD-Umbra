#include "umbra/dxgi_memory.hpp"
#include "umbra_test.hpp"

#ifdef _WIN32
UMBRA_TEST(dxgi_enumerates_and_watches_budget) {
    const auto adapters = umbra::gpu_sys::enumerate_dxgi_adapters();
    CHECK(!adapters.empty());

    const auto& first = adapters.front();
    CHECK(first.found);
    CHECK(first.vendor_id != 0);

    const auto queried = umbra::gpu_sys::query_dxgi_adapter_memory(
        first.vendor_id, first.device_id, first.description);
    CHECK(queried.found);
    CHECK(queried.vendor_id == first.vendor_id);
    CHECK(queried.device_id == first.device_id);
    CHECK(queried.local.queried);
    CHECK(queried.local.budget_bytes > 0 || queried.shared_sys_bytes > 0);

    auto watcher = umbra::gpu_sys::DxgiBudgetWatcher::open(
        first.vendor_id, first.device_id, first.description);
    CHECK(watcher != nullptr);
    const auto cur = watcher->current();
    CHECK(cur.found);
    if (first.vendor_id != 0x1414U) {
        CHECK(watcher->is_registered());
    }
    umbra::gpu_sys::DxgiAdapterMemoryInfo polled{};
    (void)watcher->poll_changed(polled);
}
#else
UMBRA_TEST(dxgi_stub_on_non_windows) {
    CHECK(umbra::gpu_sys::enumerate_dxgi_adapters().empty());
}
#endif
