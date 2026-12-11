#pragma once

// DSD Umbra — shared GPU device contexts for zero-copy Path A decode/encode
// (docs/ARCHITECTURE.md §9, ADR-0007). Pure C++20 public header; zero rust/cxx headers.

#include "umbra/media_io.hpp"

#include <array>
#include <cstdint>
#include <memory>
#include <string>
#include <vector>

namespace umbra::media {

enum class SharedBackendKind : std::uint8_t {
    None = 0,
    Dx12 = 1,
    Vulkan = 2,
};

struct SharedVulkanQueueFamily {
    std::uint32_t index = 0;
    std::uint32_t queue_count = 0;
    std::uint32_t flags = 0;
    std::uint32_t video_caps = 0;
};

struct SharedDeviceDesc {
    SharedBackendKind backend = SharedBackendKind::None;
    std::uint32_t adapter_vendor_id = 0;
    std::uint32_t adapter_device_id = 0;
    std::int64_t adapter_luid = 0;
    std::uint64_t d3d12_device = 0;
    std::uint64_t d3d12_queue = 0;
    std::uint64_t vk_instance = 0;
    std::uint64_t vk_physical_device = 0;
    std::uint64_t vk_device = 0;
    std::uint64_t vk_get_instance_proc_addr = 0;
    std::uint32_t vk_graphics_queue_family = 0;
    std::uint32_t vk_graphics_queue_index = 0;
    std::vector<std::string> vk_inst_extensions;
    std::vector<std::string> vk_dev_extensions;
    std::vector<SharedVulkanQueueFamily> vk_queue_families;
};

struct VulkanFrameSnapshot {
    std::array<std::uint64_t, 4> vk_images{};
    std::array<std::int32_t, 4> vk_layouts{};
    std::array<std::uint64_t, 4> vk_sems{};
    std::array<std::uint64_t, 4> vk_sem_values{};
    std::array<std::uint32_t, 4> vk_queue_families{};
    std::array<std::uint32_t, 4> vk_formats{};
    std::uint32_t num_images = 0;
};

/// Owns a cloned hardware `AVFrame` referencing an FFmpeg `AVVkFrame` and exposes thread-safe
/// `lock_frame` / `unlock_frame` calls around `VkQueueSubmit`.
class VulkanFrameToken {
public:
    struct Impl;
    explicit VulkanFrameToken(std::unique_ptr<Impl> impl);
    ~VulkanFrameToken();
    VulkanFrameToken(const VulkanFrameToken&) = delete;
    VulkanFrameToken& operator=(const VulkanFrameToken&) = delete;

    /// Take ownership of an already-allocated `AVFrame*` referencing an `AVVkFrame`.
    [[nodiscard]] static std::shared_ptr<VulkanFrameToken> from_owned_av_frame(void* av_frame_ptr);

    [[nodiscard]] Result<VulkanFrameSnapshot> snapshot_unlocked() const;
    [[nodiscard]] Result<VulkanFrameSnapshot> lock_frame();
    [[nodiscard]] Status unlock_frame(const std::array<std::int32_t, 4>& layouts,
                                      const std::array<std::uint64_t, 4>& sem_values);

    /// Internal: mutable access to backing AVFrame for Vulkan Video encode submission.
    void* raw_av_frame() noexcept;

private:
    std::unique_ptr<Impl> impl_;
};

/// Decoded frame returned by `VideoReader::read_frame_gpu` (Path A zero-copy or Path B SW fallback).
struct GpuDecodedFrame {
    bool is_gpu_surface = false;
    SharedBackendKind backend = SharedBackendKind::None;
    std::string sw_pix_fmt;
    std::uint32_t dxgi_format = 0;
    std::uint64_t d3d12_resource = 0;
    std::uint32_t d3d12_subresource = 0;
    std::uint64_t d3d12_fence = 0;
    std::uint64_t d3d12_fence_value = 0;
    std::shared_ptr<VulkanFrameToken> vk_token;
    /// Pinned AVFrame lease (DX12 keeps this alive until GPU queue completion signals).
    std::shared_ptr<void> gpu_frame_owner;
    /// Populated with full pixel bytes when `is_gpu_surface == false` (Path B fallback), or with
    /// timing/colour metadata only (`data` empty) when `is_gpu_surface == true` (Path A zero-copy).
    DecodedFrame frame_meta;
};

/// Shared D3D11 NV12/P010 texture + fence NT handles created for D3D12 -> D3D11 GPU encode (`ARCH §9.2`).
struct SharedDx12EncodeHandles {
    std::uint64_t resource_nt_handle = 0;
    std::uint64_t fence_nt_handle = 0;
    std::uint32_t dxgi_format = 0;
};

/// Renderer's shared FFmpeg hardware device contexts (created on the same adapter & GPU device).
class SharedHwDevice {
public:
    struct Impl;
    explicit SharedHwDevice(std::unique_ptr<Impl> impl);
    ~SharedHwDevice();
    SharedHwDevice(const SharedHwDevice&) = delete;
    SharedHwDevice& operator=(const SharedHwDevice&) = delete;

    [[nodiscard]] static Result<std::shared_ptr<SharedHwDevice>> create(
        const SharedDeviceDesc& desc);

    [[nodiscard]] SharedBackendKind backend() const noexcept;
    [[nodiscard]] bool has_vulkan_video_maintenance1() const noexcept;
    /// Vulkan device can import D3D12 resources and fences (`VK_KHR_external_memory_win32`,
    /// `VK_KHR_external_semaphore_win32`): D3D12VA frames reach the renderer without a CPU copy
    /// (`PAR-MED-HW-VK10`, ARCH 9.1).
    [[nodiscard]] bool can_import_d3d12_into_vulkan() const noexcept;
    [[nodiscard]] std::int64_t adapter_luid() const noexcept;
    [[nodiscard]] std::uint32_t adapter_vendor_id() const noexcept;

    /// `AVBufferRef*` (`AVHWDeviceContext`) for decode (`D3D12VA` on DX12, `VULKAN` on Vulkan).
    [[nodiscard]] void* decode_hw_device_ref() const noexcept;

    /// Lazy companion `AV_HWDEVICE_TYPE_D3D11VA` `AVBufferRef*` on matching LUID (`ARCH §9.2`).
    [[nodiscard]] Result<void*> ensure_d3d11_encode_device_ref();

    /// Lazy `AV_HWDEVICE_TYPE_QSV` `AVBufferRef*` derived from the LUID-matched D3D11 device.
    [[nodiscard]] Result<void*> ensure_qsv_encode_device_ref();

    /// Allocate a D3D11 shared `NV12`/`P010` surface + shared fence on the companion LUID device and
    /// return its NT handles for D3D12 `OpenSharedHandle` (`ARCH §9.2`).
    [[nodiscard]] Result<SharedDx12EncodeHandles> create_shared_d3d11_encode_surface(
        std::uint32_t width, std::uint32_t height, std::uint8_t bit_depth);

    /// Open a D3D12 shared resource + shared fence NT handle onto the D3D11 encode device, wait on
    /// `fence_value` on the D3D11 GPU context, and execute a GPU-to-GPU CopySubresourceRegion into
    /// `dst_d3d11_texture2d` (`dst_subresource`) with zero CPU readback.
    [[nodiscard]] Status copy_dx12_shared_surface_to_d3d11_texture(
        std::uint64_t res_nt_handle,
        std::uint64_t fence_nt_handle,
        std::uint64_t fence_wait_value,
        void* dst_d3d11_texture2d,
        std::uint32_t dst_subresource,
        std::string* err_out = nullptr);

    /// Raw `ID3D12Device*` (`backend == Dx12`) or `0`.
    [[nodiscard]] std::uint64_t d3d12_device_ptr() const noexcept;

private:
    std::unique_ptr<Impl> impl_;
};

}  // namespace umbra::media
