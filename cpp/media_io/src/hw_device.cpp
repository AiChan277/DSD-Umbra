// DSD Umbra — shared GPU hardware device & interop helpers (ARCH §9.1, §9.2, §9.4, ADR-0007).
#include "umbra/hw_device.hpp"

#include <algorithm>
#include <cstring>
#include <mutex>
#include <string>
#include <unordered_map>
#include <utility>
#include <vector>

#if defined(UMBRA_WITH_FFMPEG)

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <d3d11.h>
#include <d3d11_1.h>
#include <d3d11_4.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#endif

#if defined(_MSC_VER)
#pragma warning(push, 0)
#endif
extern "C" {
#include <libavutil/avutil.h>
#include <libavutil/buffer.h>
#include <libavutil/frame.h>
#include <libavutil/hwcontext.h>
#include <libavutil/pixdesc.h>
#include <libavutil/pixfmt.h>
}
#ifdef _WIN32
#include <libavutil/hwcontext_d3d11va.h>
#include <libavutil/hwcontext_d3d12va.h>
#endif
#include <libavutil/hwcontext_vulkan.h>
#if defined(_MSC_VER)
#pragma warning(pop)
#endif

namespace umbra::media {

namespace {

std::string make_ff_err(const char* op, int err) {
    char buf[AV_ERROR_MAX_STRING_SIZE] = {};
    av_strerror(err, buf, sizeof(buf));
    return std::string(op) + ": " + buf;
}

struct BufUnref {
    void operator()(AVBufferRef* b) const noexcept {
        if (b != nullptr) {
            av_buffer_unref(&b);
        }
    }
};
using BufPtr = std::unique_ptr<AVBufferRef, BufUnref>;

struct FrameFreer {
    void operator()(AVFrame* f) const noexcept {
        if (f != nullptr) {
            av_frame_free(&f);
        }
    }
};

struct VkOpaqueState {
    std::vector<std::string> inst_ext_storage;
    std::vector<const char*> inst_ext_ptrs;
    std::vector<std::string> dev_ext_storage;
    std::vector<const char*> dev_ext_ptrs;
    VkPhysicalDeviceSynchronization2Features sync2{};
    VkPhysicalDeviceTimelineSemaphoreFeatures timeline{};
    VkPhysicalDeviceSamplerYcbcrConversionFeatures ycbcr{};
    VkPhysicalDeviceVideoMaintenance1FeaturesKHR vm1{};
};

void free_vk_opaque(AVHWDeviceContext* ctx) {
    if (ctx != nullptr && ctx->user_opaque != nullptr) {
        delete static_cast<VkOpaqueState*>(ctx->user_opaque);
        ctx->user_opaque = nullptr;
    }
}

#ifdef _WIN32
struct Dx11EncodeSlot {
    std::uint64_t res_nt_handle = 0;
    std::uint64_t fence_nt_handle = 0;
    bool owns_handles = false;
    ID3D11Texture2D* tex = nullptr;
    ID3D11Fence* fence = nullptr;

    ~Dx11EncodeSlot() {
        if (fence != nullptr) {
            fence->Release();
            fence = nullptr;
        }
        if (tex != nullptr) {
            tex->Release();
            tex = nullptr;
        }
        if (owns_handles) {
            if (res_nt_handle != 0) {
                ::CloseHandle(reinterpret_cast<HANDLE>(res_nt_handle));
                res_nt_handle = 0;
            }
            if (fence_nt_handle != 0) {
                ::CloseHandle(reinterpret_cast<HANDLE>(fence_nt_handle));
                fence_nt_handle = 0;
            }
        }
    }
    Dx11EncodeSlot() = default;
    Dx11EncodeSlot(const Dx11EncodeSlot&) = delete;
    Dx11EncodeSlot& operator=(const Dx11EncodeSlot&) = delete;
};

struct Dx11PoolState {
    std::mutex mu;
    ID3D11Device5* dev5 = nullptr;
    ID3D11DeviceContext4* ctx4 = nullptr;
    std::unordered_map<std::uint64_t, std::unique_ptr<Dx11EncodeSlot>> opened_slots;

    ~Dx11PoolState() {
        opened_slots.clear();
        if (ctx4 != nullptr) {
            ctx4->Release();
            ctx4 = nullptr;
        }
        if (dev5 != nullptr) {
            dev5->Release();
            dev5 = nullptr;
        }
    }
};
#endif

}  // namespace

struct VulkanFrameToken::Impl {
    std::unique_ptr<AVFrame, FrameFreer> frame;
    AVBufferRef* frames_ctx_ref = nullptr;
    bool locked = false;

    ~Impl() {
        if (locked && frames_ctx_ref != nullptr && frame) {
            auto* hfc = reinterpret_cast<AVHWFramesContext*>(frames_ctx_ref->data);
            auto* vkfc = reinterpret_cast<AVVulkanFramesContext*>(hfc->hwctx);
            auto* vkf = reinterpret_cast<AVVkFrame*>(frame->data[0]);
            if (vkfc != nullptr && vkfc->unlock_frame != nullptr && vkf != nullptr) {
                vkfc->unlock_frame(hfc, vkf);
            }
            locked = false;
        }
    }
};

VulkanFrameToken::VulkanFrameToken(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
VulkanFrameToken::~VulkanFrameToken() = default;

std::shared_ptr<VulkanFrameToken> VulkanFrameToken::from_owned_av_frame(void* av_frame_ptr) {
    auto* f = static_cast<AVFrame*>(av_frame_ptr);
    if (f == nullptr) {
        return nullptr;
    }
    auto impl = std::make_unique<Impl>();
    impl->frames_ctx_ref = f->hw_frames_ctx;
    impl->frame.reset(f);
    return std::make_shared<VulkanFrameToken>(std::move(impl));
}

namespace {

VulkanFrameSnapshot read_vkf(const AVVkFrame* vkf, const AVVulkanFramesContext* vkfc) {
    VulkanFrameSnapshot snap;
    if (vkf == nullptr) {
        return snap;
    }
    std::uint32_t count = 0;
    for (int i = 0; i < 4; ++i) {
        if (vkf->img[i] != VK_NULL_HANDLE) {
            snap.vk_images[static_cast<std::size_t>(i)] =
                reinterpret_cast<std::uint64_t>(vkf->img[i]);
            snap.vk_layouts[static_cast<std::size_t>(i)] = static_cast<std::int32_t>(vkf->layout[i]);
            snap.vk_sems[static_cast<std::size_t>(i)] =
                reinterpret_cast<std::uint64_t>(vkf->sem[i]);
            snap.vk_sem_values[static_cast<std::size_t>(i)] = vkf->sem_value[i];
            snap.vk_queue_families[static_cast<std::size_t>(i)] = vkf->queue_family[i];
            snap.vk_formats[static_cast<std::size_t>(i)] =
                (vkfc != nullptr) ? static_cast<std::uint32_t>(vkfc->format[i]) : 0;
            count = static_cast<std::uint32_t>(i + 1);
        }
    }
    snap.num_images = count;
    return snap;
}

}  // namespace

Result<VulkanFrameSnapshot> VulkanFrameToken::snapshot_unlocked() const {
    if (!impl_ || !impl_->frame || impl_->frame->hw_frames_ctx == nullptr) {
        return Result<VulkanFrameSnapshot>::fail(Status::InvalidArgument,
                                                  "missing AVVkFrame context");
    }
    auto* hfc = reinterpret_cast<AVHWFramesContext*>(impl_->frame->hw_frames_ctx->data);
    auto* vkfc = reinterpret_cast<AVVulkanFramesContext*>(hfc->hwctx);
    auto* vkf = reinterpret_cast<AVVkFrame*>(impl_->frame->data[0]);
    if (vkf == nullptr) {
        return Result<VulkanFrameSnapshot>::fail(Status::DecodeError, "null AVVkFrame pointer");
    }
    return Result<VulkanFrameSnapshot>::ok(read_vkf(vkf, vkfc));
}

Result<VulkanFrameSnapshot> VulkanFrameToken::lock_frame() {
    if (!impl_ || !impl_->frame || impl_->frame->hw_frames_ctx == nullptr) {
        return Result<VulkanFrameSnapshot>::fail(Status::InvalidArgument,
                                                  "missing AVVkFrame context");
    }
    auto* hfc = reinterpret_cast<AVHWFramesContext*>(impl_->frame->hw_frames_ctx->data);
    auto* vkfc = reinterpret_cast<AVVulkanFramesContext*>(hfc->hwctx);
    auto* vkf = reinterpret_cast<AVVkFrame*>(impl_->frame->data[0]);
    if (vkf == nullptr) {
        return Result<VulkanFrameSnapshot>::fail(Status::DecodeError, "null AVVkFrame pointer");
    }
    if (!impl_->locked && vkfc != nullptr && vkfc->lock_frame != nullptr) {
        vkfc->lock_frame(hfc, vkf);
        impl_->locked = true;
    }
    return Result<VulkanFrameSnapshot>::ok(read_vkf(vkf, vkfc));
}

Status VulkanFrameToken::unlock_frame(const std::array<std::int32_t, 4>& layouts,
                                      const std::array<std::uint64_t, 4>& sem_values) {
    if (!impl_ || !impl_->frame || impl_->frame->hw_frames_ctx == nullptr) {
        return Status::InvalidArgument;
    }
    auto* hfc = reinterpret_cast<AVHWFramesContext*>(impl_->frame->hw_frames_ctx->data);
    auto* vkfc = reinterpret_cast<AVVulkanFramesContext*>(hfc->hwctx);
    auto* vkf = reinterpret_cast<AVVkFrame*>(impl_->frame->data[0]);
    if (vkf == nullptr) {
        return Status::DecodeError;
    }
    for (int i = 0; i < 4; ++i) {
        if (vkf->img[i] != VK_NULL_HANDLE) {
            vkf->layout[i] = static_cast<VkImageLayout>(layouts[static_cast<std::size_t>(i)]);
            vkf->access[i] = 0;
            if (sem_values[static_cast<std::size_t>(i)] > vkf->sem_value[i]) {
                vkf->sem_value[i] = sem_values[static_cast<std::size_t>(i)];
            }
        }
    }
    if (impl_->locked && vkfc != nullptr && vkfc->unlock_frame != nullptr) {
        vkfc->unlock_frame(hfc, vkf);
        impl_->locked = false;
    }
    return Status::Ok;
}

void* VulkanFrameToken::raw_av_frame() noexcept {
    return (impl_ && impl_->frame) ? impl_->frame.get() : nullptr;
}

struct SharedHwDevice::Impl {
    SharedDeviceDesc desc;
    BufPtr decode_dev;
    std::mutex encode_mu;
    BufPtr d3d11_dev;
    BufPtr qsv_dev;
#ifdef _WIN32
    Dx11PoolState dx11_pool;
#endif
};

SharedHwDevice::SharedHwDevice(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
SharedHwDevice::~SharedHwDevice() = default;

Result<std::shared_ptr<SharedHwDevice>> SharedHwDevice::create(const SharedDeviceDesc& desc) {
    if (desc.backend == SharedBackendKind::None) {
        return Result<std::shared_ptr<SharedHwDevice>>::fail(
            Status::InvalidArgument, "SharedDeviceDesc has backend None");
    }

    auto impl = std::make_unique<Impl>();
    impl->desc = desc;

    if (desc.backend == SharedBackendKind::Dx12) {
#ifdef _WIN32
        if (desc.d3d12_device == 0) {
            return Result<std::shared_ptr<SharedHwDevice>>::fail(
                Status::InvalidArgument, "missing d3d12_device handle");
        }
        auto* raw_d12 = reinterpret_cast<ID3D12Device*>(desc.d3d12_device);
        const LUID luid = raw_d12->GetAdapterLuid();
        std::memcpy(&impl->desc.adapter_luid, &luid, sizeof(impl->desc.adapter_luid));

        BufPtr dev_ref(av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_D3D12VA));
        if (!dev_ref) {
            return Result<std::shared_ptr<SharedHwDevice>>::fail(
                Status::OutOfMemory, "av_hwdevice_ctx_alloc(D3D12VA) failed");
        }
        auto* hw_ctx = reinterpret_cast<AVHWDeviceContext*>(dev_ref->data);
        auto* d12_hw = reinterpret_cast<AVD3D12VADeviceContext*>(hw_ctx->hwctx);
        raw_d12->AddRef();  // Balanced by av_buffer_unref when AVHWDeviceContext frees.
        d12_hw->device = raw_d12;
        d12_hw->resource_flags = D3D12_RESOURCE_FLAG_NONE;
        d12_hw->heap_flags = D3D12_HEAP_FLAG_NONE;

        if (const int err = av_hwdevice_ctx_init(dev_ref.get()); err < 0) {
            return Result<std::shared_ptr<SharedHwDevice>>::fail(
                Status::DecodeError, make_ff_err("av_hwdevice_ctx_init(D3D12VA)", err));
        }
        impl->decode_dev = std::move(dev_ref);
        return Result<std::shared_ptr<SharedHwDevice>>::ok(
            std::make_shared<SharedHwDevice>(std::move(impl)));
#else
        return Result<std::shared_ptr<SharedHwDevice>>::fail(
            Status::Unsupported, "DX12 shared device is Windows-only");
#endif
    }

    if (desc.backend == SharedBackendKind::Vulkan) {
        if (desc.vk_instance == 0 || desc.vk_physical_device == 0 || desc.vk_device == 0) {
            return Result<std::shared_ptr<SharedHwDevice>>::fail(
                Status::InvalidArgument, "missing Vulkan instance/physical_device/device");
        }
        BufPtr dev_ref(av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_VULKAN));
        if (!dev_ref) {
            return Result<std::shared_ptr<SharedHwDevice>>::fail(
                Status::OutOfMemory, "av_hwdevice_ctx_alloc(VULKAN) failed");
        }
        auto* hw_ctx = reinterpret_cast<AVHWDeviceContext*>(dev_ref->data);
        auto* vk_hw = reinterpret_cast<AVVulkanDeviceContext*>(hw_ctx->hwctx);

        auto opaque = std::make_unique<VkOpaqueState>();
        opaque->inst_ext_storage = desc.vk_inst_extensions;
        opaque->dev_ext_storage = desc.vk_dev_extensions;
        for (const auto& s : opaque->inst_ext_storage) {
            opaque->inst_ext_ptrs.push_back(s.c_str());
        }
        for (const auto& s : opaque->dev_ext_storage) {
            opaque->dev_ext_ptrs.push_back(s.c_str());
        }

        PFN_vkGetInstanceProcAddr gipa = nullptr;
        if (desc.vk_get_instance_proc_addr != 0) {
            gipa = reinterpret_cast<PFN_vkGetInstanceProcAddr>(desc.vk_get_instance_proc_addr);
        }
#ifdef _WIN32
        if (gipa == nullptr) {
            if (HMODULE mod = ::LoadLibraryA("vulkan-1.dll")) {
                gipa = reinterpret_cast<PFN_vkGetInstanceProcAddr>(
                    ::GetProcAddress(mod, "vkGetInstanceProcAddr"));
            }
        }
#endif
        vk_hw->get_proc_addr = gipa;
        vk_hw->inst = reinterpret_cast<VkInstance>(desc.vk_instance);
        vk_hw->phys_dev = reinterpret_cast<VkPhysicalDevice>(desc.vk_physical_device);
        vk_hw->act_dev = reinterpret_cast<VkDevice>(desc.vk_device);
        vk_hw->device_features.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
        opaque->sync2.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SYNCHRONIZATION_2_FEATURES;
        opaque->timeline.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TIMELINE_SEMAPHORE_FEATURES;
        opaque->ycbcr.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SAMPLER_YCBCR_CONVERSION_FEATURES;
        opaque->vm1.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VIDEO_MAINTENANCE_1_FEATURES_KHR;

        auto has_dev_ext = [&](const char* name) {
            return std::find(opaque->dev_ext_storage.begin(), opaque->dev_ext_storage.end(),
                             name) != opaque->dev_ext_storage.end();
        };
        void** tail = &vk_hw->device_features.pNext;
        auto append_feat = [&](auto& feat_struct) {
            *tail = &feat_struct;
            tail = &feat_struct.pNext;
        };
        if (has_dev_ext("VK_KHR_synchronization2")) {
            append_feat(opaque->sync2);
        }
        if (has_dev_ext("VK_KHR_timeline_semaphore")) {
            append_feat(opaque->timeline);
        }
        if (has_dev_ext("VK_KHR_sampler_ycbcr_conversion")) {
            append_feat(opaque->ycbcr);
        }
        if (has_dev_ext("VK_KHR_video_maintenance1")) {
            append_feat(opaque->vm1);
        }
        if (gipa != nullptr) {
            if (auto fn = reinterpret_cast<PFN_vkGetPhysicalDeviceFeatures2>(
                    gipa(vk_hw->inst, "vkGetPhysicalDeviceFeatures2"))) {
                fn(vk_hw->phys_dev, &vk_hw->device_features);
            }
        }
        vk_hw->enabled_inst_extensions =
            opaque->inst_ext_ptrs.empty() ? nullptr : opaque->inst_ext_ptrs.data();
        vk_hw->nb_enabled_inst_extensions = static_cast<int>(opaque->inst_ext_ptrs.size());
        vk_hw->enabled_dev_extensions =
            opaque->dev_ext_ptrs.empty() ? nullptr : opaque->dev_ext_ptrs.data();
        vk_hw->nb_enabled_dev_extensions = static_cast<int>(opaque->dev_ext_ptrs.size());

        const int qcount = std::min<int>(static_cast<int>(desc.vk_queue_families.size()), 64);
        vk_hw->nb_qf = qcount;
        for (int i = 0; i < qcount; ++i) {
            const auto& q = desc.vk_queue_families[static_cast<std::size_t>(i)];
            vk_hw->qf[i].idx = static_cast<int>(q.index);
            vk_hw->qf[i].num = static_cast<int>(std::max<std::uint32_t>(1, q.queue_count));
            vk_hw->qf[i].flags = static_cast<VkQueueFlagBits>(q.flags);
            vk_hw->qf[i].video_caps = static_cast<VkVideoCodecOperationFlagBitsKHR>(q.video_caps);
        }

        hw_ctx->user_opaque = opaque.release();
        hw_ctx->free = free_vk_opaque;

        if (const int err = av_hwdevice_ctx_init(dev_ref.get()); err < 0) {
            return Result<std::shared_ptr<SharedHwDevice>>::fail(
                Status::DecodeError, make_ff_err("av_hwdevice_ctx_init(VULKAN)", err));
        }
        impl->decode_dev = std::move(dev_ref);
        return Result<std::shared_ptr<SharedHwDevice>>::ok(
            std::make_shared<SharedHwDevice>(std::move(impl)));
    }

    return Result<std::shared_ptr<SharedHwDevice>>::fail(Status::InvalidArgument,
                                                         "unknown shared backend");
}

SharedBackendKind SharedHwDevice::backend() const noexcept {
    return impl_ ? impl_->desc.backend : SharedBackendKind::None;
}

bool SharedHwDevice::can_import_d3d12_into_vulkan() const noexcept {
#ifdef _WIN32
    if (!impl_ || impl_->desc.backend != SharedBackendKind::Vulkan) {
        return false;
    }
    const auto& ext = impl_->desc.vk_dev_extensions;
    const auto has = [&](const char* name) {
        return std::find(ext.begin(), ext.end(), name) != ext.end();
    };
    return has("VK_KHR_external_memory_win32") && has("VK_KHR_external_semaphore_win32");
#else
    return false;
#endif
}

bool SharedHwDevice::has_vulkan_video_maintenance1() const noexcept {
    if (!impl_ || impl_->desc.backend != SharedBackendKind::Vulkan) {
        return false;
    }
    return std::find(impl_->desc.vk_dev_extensions.begin(),
                     impl_->desc.vk_dev_extensions.end(),
                     "VK_KHR_video_maintenance1") != impl_->desc.vk_dev_extensions.end();
}

std::int64_t SharedHwDevice::adapter_luid() const noexcept {
    return impl_ ? impl_->desc.adapter_luid : 0;
}

std::uint32_t SharedHwDevice::adapter_vendor_id() const noexcept {
    return impl_ ? impl_->desc.adapter_vendor_id : 0;
}

void* SharedHwDevice::decode_hw_device_ref() const noexcept {
    return impl_ ? impl_->decode_dev.get() : nullptr;
}

std::uint64_t SharedHwDevice::d3d12_device_ptr() const noexcept {
    return impl_ ? impl_->desc.d3d12_device : 0;
}

Result<void*> SharedHwDevice::ensure_d3d11_encode_device_ref() {
#ifdef _WIN32
    if (!impl_ || impl_->desc.backend != SharedBackendKind::Dx12) {
        return Result<void*>::fail(Status::InvalidArgument, "D3D11 companion requires DX12 device");
    }
    std::lock_guard<std::mutex> lock(impl_->encode_mu);
    if (impl_->d3d11_dev) {
        return Result<void*>::ok(impl_->d3d11_dev.get());
    }

    IDXGIFactory4* raw_factory = nullptr;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&raw_factory))) || raw_factory == nullptr) {
        return Result<void*>::fail(Status::IoError, "CreateDXGIFactory1 failed");
    }
    struct FactoryGuard {
        IDXGIFactory4* f = nullptr;
        ~FactoryGuard() {
            if (f != nullptr) f->Release();
        }
    } fg{raw_factory};

    LUID luid{};
    std::memcpy(&luid, &impl_->desc.adapter_luid, sizeof(luid));
    IDXGIAdapter1* adapter = nullptr;
    if (FAILED(raw_factory->EnumAdapterByLuid(luid, IID_PPV_ARGS(&adapter))) || adapter == nullptr) {
        return Result<void*>::fail(Status::IoError, "EnumAdapterByLuid failed for D3D11 encode companion");
    }
    struct AdapterGuard {
        IDXGIAdapter1* a = nullptr;
        ~AdapterGuard() {
            if (a != nullptr) a->Release();
        }
    } ag{adapter};

    ID3D11Device* d11 = nullptr;
    ID3D11DeviceContext* d11_ctx = nullptr;
    const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0};
    HRESULT hr = D3D11CreateDevice(
        adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr,
        D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT, levels, 2,
        D3D11_SDK_VERSION, &d11, nullptr, &d11_ctx);
    if (FAILED(hr) || d11 == nullptr || d11_ctx == nullptr) {
        return Result<void*>::fail(Status::DecodeError, "D3D11CreateDevice companion failed");
    }
    struct D11Rel {
        ID3D11Device* d = nullptr;
        ID3D11DeviceContext* c = nullptr;
        ~D11Rel() {
            if (c != nullptr) c->Release();
            if (d != nullptr) d->Release();
        }
    } drel{d11, d11_ctx};

    ID3D10Multithread* mt = nullptr;
    if (SUCCEEDED(d11->QueryInterface(IID_PPV_ARGS(&mt))) && mt != nullptr) {
        mt->SetMultithreadProtected(TRUE);
        mt->Release();
    }

    if (FAILED(d11->QueryInterface(IID_PPV_ARGS(&impl_->dx11_pool.dev5))) ||
        FAILED(d11_ctx->QueryInterface(IID_PPV_ARGS(&impl_->dx11_pool.ctx4)))) {
        return Result<void*>::fail(Status::Unsupported,
                                   "D3D11 device lacks ID3D11Device5 / ID3D11DeviceContext4");
    }

    BufPtr d11_ref(av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_D3D11VA));
    if (!d11_ref) {
        return Result<void*>::fail(Status::OutOfMemory, "av_hwdevice_ctx_alloc(D3D11VA) failed");
    }
    auto* hw_ctx = reinterpret_cast<AVHWDeviceContext*>(d11_ref->data);
    auto* d11_hw = reinterpret_cast<AVD3D11VADeviceContext*>(hw_ctx->hwctx);
    d11->AddRef();
    d11_ctx->AddRef();
    d11_hw->device = d11;
    d11_hw->device_context = d11_ctx;
    if (const int err = av_hwdevice_ctx_init(d11_ref.get()); err < 0) {
        return Result<void*>::fail(Status::DecodeError,
                                   make_ff_err("av_hwdevice_ctx_init(D3D11VA)", err));
    }
    impl_->d3d11_dev = std::move(d11_ref);
    return Result<void*>::ok(impl_->d3d11_dev.get());
#else
    return Result<void*>::fail(Status::Unsupported, "D3D11 companion is Windows-only");
#endif
}

Result<void*> SharedHwDevice::ensure_qsv_encode_device_ref() {
#ifdef _WIN32
    auto d11_res = ensure_d3d11_encode_device_ref();
    if (!d11_res.is_ok()) {
        return d11_res;
    }
    std::lock_guard<std::mutex> lock(impl_->encode_mu);
    if (impl_->qsv_dev) {
        return Result<void*>::ok(impl_->qsv_dev.get());
    }
    AVBufferRef* raw_qsv = nullptr;
    if (const int err = av_hwdevice_ctx_create_derived(
            &raw_qsv, AV_HWDEVICE_TYPE_QSV, impl_->d3d11_dev.get(), 0);
        err < 0 || raw_qsv == nullptr) {
        return Result<void*>::fail(Status::DecodeError,
                                   make_ff_err("av_hwdevice_ctx_create_derived(QSV)", err));
    }
    impl_->qsv_dev.reset(raw_qsv);
    return Result<void*>::ok(impl_->qsv_dev.get());
#else
    return Result<void*>::fail(Status::Unsupported, "QSV D3D11 companion is Windows-only");
#endif
}

Result<SharedDx12EncodeHandles> SharedHwDevice::create_shared_d3d11_encode_surface(
    std::uint32_t width, std::uint32_t height, std::uint8_t bit_depth) {
#ifdef _WIN32
    auto d11_res = ensure_d3d11_encode_device_ref();
    if (!d11_res.is_ok()) {
        return Result<SharedDx12EncodeHandles>::fail(d11_res.status, d11_res.message);
    }
    const UINT even_w = std::max<UINT>(2U, (width + 1U) & ~1U);
    const UINT even_h = std::max<UINT>(2U, (height + 1U) & ~1U);
    const DXGI_FORMAT fmt = (bit_depth > 8) ? DXGI_FORMAT_P010 : DXGI_FORMAT_NV12;

    D3D11_TEXTURE2D_DESC td{};
    td.Width = even_w;
    td.Height = even_h;
    td.MipLevels = 1;
    td.ArraySize = 1;
    td.Format = fmt;
    td.SampleDesc.Count = 1;
    td.Usage = D3D11_USAGE_DEFAULT;
    td.BindFlags = D3D11_BIND_SHADER_RESOURCE;
    td.MiscFlags = D3D11_RESOURCE_MISC_SHARED | D3D11_RESOURCE_MISC_SHARED_NTHANDLE;

    ID3D11Texture2D* tex = nullptr;
    HRESULT hr = impl_->dx11_pool.dev5->CreateTexture2D(&td, nullptr, &tex);
    if (FAILED(hr) || tex == nullptr) {
        char buf[64]{};
        std::snprintf(buf, sizeof(buf), "0x%08X", static_cast<unsigned int>(hr));
        return Result<SharedDx12EncodeHandles>::fail(
            Status::IoError, std::string("D3D11 CreateTexture2D(shared enc) failed: ") + buf);
    }
    IDXGIResource1* dxgi_res = nullptr;
    hr = tex->QueryInterface(IID_PPV_ARGS(&dxgi_res));
    if (FAILED(hr) || dxgi_res == nullptr) {
        tex->Release();
        return Result<SharedDx12EncodeHandles>::fail(Status::IoError,
                                                     "QueryInterface(IDXGIResource1) failed");
    }
    HANDLE res_h = nullptr;
    hr = dxgi_res->CreateSharedHandle(
        nullptr, DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE, nullptr, &res_h);
    dxgi_res->Release();
    if (FAILED(hr) || res_h == nullptr) {
        tex->Release();
        char buf[64]{};
        std::snprintf(buf, sizeof(buf), "0x%08X", static_cast<unsigned int>(hr));
        return Result<SharedDx12EncodeHandles>::fail(
            Status::IoError, std::string("IDXGIResource1::CreateSharedHandle failed: ") + buf);
    }

    ID3D11Fence* fence = nullptr;
    hr = impl_->dx11_pool.dev5->CreateFence(0, D3D11_FENCE_FLAG_SHARED, IID_PPV_ARGS(&fence));
    if (FAILED(hr) || fence == nullptr) {
        ::CloseHandle(res_h);
        tex->Release();
        return Result<SharedDx12EncodeHandles>::fail(Status::IoError,
                                                     "D3D11 CreateFence(SHARED) failed");
    }
    HANDLE fence_h = nullptr;
    hr = fence->CreateSharedHandle(nullptr, GENERIC_ALL, nullptr, &fence_h);
    if (FAILED(hr) || fence_h == nullptr) {
        fence->Release();
        ::CloseHandle(res_h);
        tex->Release();
        return Result<SharedDx12EncodeHandles>::fail(Status::IoError,
                                                     "ID3D11Fence::CreateSharedHandle failed");
    }

    const auto res_u64 = reinterpret_cast<std::uint64_t>(res_h);
    const auto fence_u64 = reinterpret_cast<std::uint64_t>(fence_h);
    auto slot = std::make_unique<Dx11EncodeSlot>();
    slot->res_nt_handle = res_u64;
    slot->fence_nt_handle = fence_u64;
    slot->owns_handles = true;
    slot->tex = tex;
    slot->fence = fence;

    {
        std::lock_guard<std::mutex> lock(impl_->dx11_pool.mu);
        impl_->dx11_pool.opened_slots[res_u64] = std::move(slot);
    }

    return Result<SharedDx12EncodeHandles>::ok(
        SharedDx12EncodeHandles{res_u64, fence_u64, static_cast<std::uint32_t>(fmt)});
#else
    (void)width;
    (void)height;
    (void)bit_depth;
    return Result<SharedDx12EncodeHandles>::fail(Status::Unsupported,
                                                 "D3D11 shared surface is Windows-only");
#endif
}

Status SharedHwDevice::copy_dx12_shared_surface_to_d3d11_texture(
    std::uint64_t res_nt_handle,
    std::uint64_t fence_nt_handle,
    std::uint64_t fence_wait_value,
    void* dst_d3d11_texture2d,
    std::uint32_t dst_subresource,
    std::string* err_out) {
    auto fail_hr = [&](Status st, const char* step, HRESULT hr) -> Status {
        if (err_out != nullptr) {
            char buf[64]{};
            std::snprintf(buf, sizeof(buf), "0x%08X", static_cast<unsigned int>(hr));
            *err_out = std::string(step) + " failed (HRESULT=" + buf + ")";
        }
        return st;
    };
#ifdef _WIN32
    if (res_nt_handle == 0 || dst_d3d11_texture2d == nullptr) {
        return Status::InvalidArgument;
    }
    auto d11_res = ensure_d3d11_encode_device_ref();
    if (!d11_res.is_ok()) {
        if (err_out != nullptr) {
            *err_out = d11_res.message;
        }
        return d11_res.status;
    }
    std::lock_guard<std::mutex> lock(impl_->dx11_pool.mu);
    auto& slot_ptr = impl_->dx11_pool.opened_slots[res_nt_handle];
    if (!slot_ptr) {
        auto slot = std::make_unique<Dx11EncodeSlot>();
        slot->res_nt_handle = res_nt_handle;
        slot->fence_nt_handle = fence_nt_handle;
        HRESULT hr = impl_->dx11_pool.dev5->OpenSharedResource1(
            reinterpret_cast<HANDLE>(res_nt_handle), IID_PPV_ARGS(&slot->tex));
        if (FAILED(hr) || slot->tex == nullptr) {
            return fail_hr(Status::IoError, "OpenSharedResource1", hr);
        }
        if (fence_nt_handle != 0) {
            hr = impl_->dx11_pool.dev5->OpenSharedFence(
                reinterpret_cast<HANDLE>(fence_nt_handle), IID_PPV_ARGS(&slot->fence));
            if (FAILED(hr) || slot->fence == nullptr) {
                return fail_hr(Status::IoError, "OpenSharedFence", hr);
            }
        }
        slot_ptr = std::move(slot);
    }

    if (fence_wait_value > 0 && slot_ptr->fence != nullptr) {
        const HRESULT whr = impl_->dx11_pool.ctx4->Wait(slot_ptr->fence, fence_wait_value);
        if (FAILED(whr)) {
            return fail_hr(Status::IoError, "ID3D11DeviceContext4::Wait", whr);
        }
    }

    auto* dst_tex = static_cast<ID3D11Texture2D*>(dst_d3d11_texture2d);
    impl_->dx11_pool.ctx4->CopySubresourceRegion(
        dst_tex, dst_subresource, 0, 0, 0, slot_ptr->tex, 0, nullptr);
    impl_->dx11_pool.ctx4->Flush();
    return Status::Ok;
#else
    (void)res_nt_handle;
    (void)fence_nt_handle;
    (void)fence_wait_value;
    (void)dst_d3d11_texture2d;
    (void)dst_subresource;
    (void)fail_hr;
    return Status::Unsupported;
#endif
}

}  // namespace umbra::media

#else  // !UMBRA_WITH_FFMPEG

namespace umbra::media {

struct VulkanFrameToken::Impl {};
VulkanFrameToken::VulkanFrameToken(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
VulkanFrameToken::~VulkanFrameToken() = default;
std::shared_ptr<VulkanFrameToken> VulkanFrameToken::from_owned_av_frame(void*) {
    return nullptr;
}

Result<VulkanFrameSnapshot> VulkanFrameToken::snapshot_unlocked() const {
    return Result<VulkanFrameSnapshot>::fail(
        Status::Unsupported, "ffmpeg backend is disabled (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}

Result<VulkanFrameSnapshot> VulkanFrameToken::lock_frame() {
    return Result<VulkanFrameSnapshot>::fail(
        Status::Unsupported, "ffmpeg backend is disabled (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}

Status VulkanFrameToken::unlock_frame(const std::array<std::int32_t, 4>&,
                                      const std::array<std::uint64_t, 4>&) {
    return Status::Unsupported;
}

void* VulkanFrameToken::raw_av_frame() noexcept {
    return nullptr;
}

struct SharedHwDevice::Impl {};
SharedHwDevice::SharedHwDevice(std::unique_ptr<Impl> impl) : impl_(std::move(impl)) {}
SharedHwDevice::~SharedHwDevice() = default;

Result<std::shared_ptr<SharedHwDevice>> SharedHwDevice::create(const SharedDeviceDesc&) {
    return Result<std::shared_ptr<SharedHwDevice>>::fail(
        Status::Unsupported, "ffmpeg backend is disabled (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}

SharedBackendKind SharedHwDevice::backend() const noexcept {
    return SharedBackendKind::None;
}
bool SharedHwDevice::has_vulkan_video_maintenance1() const noexcept { return false; }
bool SharedHwDevice::can_import_d3d12_into_vulkan() const noexcept { return false; }
std::int64_t SharedHwDevice::adapter_luid() const noexcept { return 0; }
std::uint32_t SharedHwDevice::adapter_vendor_id() const noexcept { return 0; }
void* SharedHwDevice::decode_hw_device_ref() const noexcept { return nullptr; }
Result<void*> SharedHwDevice::ensure_d3d11_encode_device_ref() {
    return Result<void*>::fail(
        Status::Unsupported, "ffmpeg backend is disabled (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}
Result<void*> SharedHwDevice::ensure_qsv_encode_device_ref() {
    return Result<void*>::fail(
        Status::Unsupported, "ffmpeg backend is disabled (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}
Result<SharedDx12EncodeHandles> SharedHwDevice::create_shared_d3d11_encode_surface(std::uint32_t,
                                                                               std::uint32_t,
                                                                               std::uint8_t) {
    return Result<SharedDx12EncodeHandles>::fail(
        Status::Unsupported, "ffmpeg backend is disabled (UMBRA_WITH_FFMPEG=OFF, M2-12)");
}

Status SharedHwDevice::copy_dx12_shared_surface_to_d3d11_texture(std::uint64_t,
                                                                 std::uint64_t,
                                                                 std::uint64_t,
                                                                 void*,
                                                                 std::uint32_t,
                                                                 std::string*) {
    return Status::Unsupported;
}
std::uint64_t SharedHwDevice::d3d12_device_ptr() const noexcept { return 0; }

}  // namespace umbra::media

#endif
