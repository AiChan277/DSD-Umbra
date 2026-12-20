//! GPU-accelerated ProRes and DNxHR compute pipeline (`M2-13`, `ARCH §9.1`, `EMAD §7.6`).
//!
//! Coordinates T4 slice/row entropy threads with persistent wgpu compute pipelines for:
//! - `shaders/codec/prores_dequant.wgsl`
//! - `shaders/codec/dnx_dequant.wgsl`
//! - `shaders/codec/idct8x8.wgsl`
//! - `shaders/codec/fdct8x8.wgsl`
//!
//! Large rasters (>262,144 blocks / >64 MiB coefficients) automatically process in chunks so every
//! storage buffer binding stays strictly inside the `128 MiB` `GV-4` portable limit across NVIDIA,
//! AMD, Intel, and WARP adapters (DX12 and Vulkan).

use std::sync::{Arc, mpsc};

use bytemuck::{Pod, Zeroable};
use umbra_gpu::device::GpuDevice;
use umbra_gpu::error::GpuError;
use umbra_gpu::memory::{GpuBuffer, MemPool};
use umbra_gpu::pool::{TextureHandle, TextureKey, TexturePool};
use umbra_gpu::shader_cache::ShaderCache;
use umbra_gpu::upload::aligned_row_bytes;
use umbra_gpu::wgpu;

use super::dnx::{self, DnxEntropyData};
use super::prores::header::row_slice_widths;
use super::prores::{self, AlphaType, ChromaFormat, ProResEntropyData};

/// 262,144 8x8 blocks * 64 floats * 4 bytes = 64 MiB (well below 128 MiB `GV-4` binding cap).
const CHUNK_BLOCKS: usize = 262_144;
const GRID_STRIDE: u32 = 16_384;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ProResDequantUniform {
    block_count: u32,
    block_offset: u32,
    grid_stride: u32,
    _pad0: u32,
    qmat_luma: [[u32; 4]; 4],
    qmat_chroma: [[u32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DnxDequantUniform {
    block_count: u32,
    block_offset: u32,
    grid_stride: u32,
    flags: u32,
    inv_4p: f32,
    p_half: u32,
    _pad0: u32,
    _pad1: u32,
    weight_luma: [[u32; 4]; 4],
    weight_chroma: [[u32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct IdctUniform {
    block_count: u32,
    block_offset: u32,
    grid_stride: u32,
    mode_flags: u32,
    scale: f32,
    bias: f32,
    clamp_min: f32,
    clamp_max: f32,
    plane_w: [u32; 4],
    plane_h: [u32; 4],
    plane_row_u32: [u32; 4],
    plane_base_u32: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SliceBitsUniform {
    slice_count: u32,
    cand_count: u32,
    _pad0: u32,
    _pad1: u32,
    q_inv: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FdctUniform {
    block_count: u32,
    block_offset: u32,
    grid_stride: u32,
    bit_shift: u32,
    in_scale: f32,
    in_bias: f32,
    max_code: u32,
    _pad0: u32,
    plane_w: [u32; 4],
    plane_h: [u32; 4],
    plane_row_u32: [u32; 4],
    plane_base_u32: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct PackRgbaUniform {
    dst_w: u32,
    dst_h: u32,
    cw: u32,
    is_444: u32,
    base_y_u32: u32,
    base_cb_u32: u32,
    base_cr_u32: u32,
    row_y_u32: u32,
    row_c_u32: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, Pod, Zeroable)]
pub struct FdctBlockMeta {
    pub unused: u32,
    pub plane_and_flags: u32,
    pub x0: u32,
    pub y0: u32,
}

#[derive(Clone, PartialEq, Eq)]
enum CachedEncodeLayoutKey {
    ProRes { w: u32, h: u32, chroma444: bool, log2_slice_mbs: u8 },
    Dnx { w: u32, h: u32, chroma444: bool, chroma420: bool },
}

/// GPU-decoded planar texture triple (`R16Unorm`) ready for `yuv_to_rgb.wgsl` + `csc.wgsl`.
#[derive(Debug, Clone, Copy)]
pub struct DecodedCodecGpuPlanes {
    pub y: TextureHandle,
    pub cb: TextureHandle,
    pub cr: TextureHandle,
    pub width: u32,
    pub height: u32,
    pub chroma_width: u32,
    pub chroma_height: u32,
    pub bit_depth: u8,
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

struct CachedPipelines {
    bgl: Arc<wgpu::BindGroupLayout>,
    pack_bgl: Arc<wgpu::BindGroupLayout>,
    prores_dequant: Arc<wgpu::ComputePipeline>,
    dnx_dequant: Arc<wgpu::ComputePipeline>,
    idct8x8: Arc<wgpu::ComputePipeline>,
    fdct8x8: Arc<wgpu::ComputePipeline>,
    prores_slice_bits: Arc<wgpu::ComputePipeline>,
    prores_pack_rgba: Arc<wgpu::ComputePipeline>,
}

/// Persistent GPU codec state reusing host & device buffers across frames (`R-10`, `ME-8`).
#[derive(Default)]
pub struct GpuCodecContext {
    pipelines: Option<CachedPipelines>,
    uniform_dequant: Option<GpuBuffer>,
    uniform_dct: Option<GpuBuffer>,
    uniform_pack: Option<GpuBuffer>,
    packed_levels_buf: Option<(u64, GpuBuffer)>,
    metas_buf: Option<(u64, GpuBuffer)>,
    coeffs_buf: Option<(u64, GpuBuffer)>,
    planes_io_buf: Option<(u64, GpuBuffer)>,
    readback_buf: Option<(u64, GpuBuffer)>,
    uniform_bits: Option<GpuBuffer>,
    slice_ranges_buf: Option<(u64, GpuBuffer)>,
    slice_bits_buf: Option<(u64, GpuBuffer)>,
    slice_bits_readback: Option<(u64, GpuBuffer)>,
    /// First-round slice counts recorded with the FDCT (`candidates`, `counts`).
    slice_bits_precount: Option<(Vec<u8>, Vec<u64>)>,
    /// Second FDCT block buffer of [`Self::encode_prores_frames`].
    encode_dct_spare: Vec<[f32; 64]>,
    /// First-round candidates to count in the next `run_fdct` (ProRes only).
    slice_bits_pending: Option<Vec<u8>>,
    prores_entropy: Option<ProResEntropyData>,
    dnx_entropy: Option<DnxEntropyData>,
    encode_layout_key: Option<CachedEncodeLayoutKey>,
    encode_metas_host: Vec<FdctBlockMeta>,
    encode_packed_host: Vec<u32>,
    encode_dct_host: Vec<[f32; 64]>,
    slice_count: usize,
}

impl std::fmt::Debug for GpuCodecContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuCodecContext").field("initialized", &self.pipelines.is_some()).finish()
    }
}

impl GpuCodecContext {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_pipelines(
        &mut self,
        device: &wgpu::Device,
        shaders: &mut ShaderCache,
    ) -> Result<&CachedPipelines, GpuError> {
        if self.pipelines.is_none() {
            let bgl = Arc::new(device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("umbra-codec-bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 3,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                ],
            }));
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("umbra-codec-pl"),
                bind_group_layouts: &[Some(&bgl)],
                immediate_size: 0,
            });
            let pack_bgl =
                Arc::new(device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("umbra-codec-pack-bgl"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: false },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: false },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                    ],
                }));
            let pack_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("umbra-codec-pack-pl"),
                bind_group_layouts: &[Some(&pack_bgl)],
                immediate_size: 0,
            });
            let mut mk = |rel_path: &str,
                          layout: &wgpu::PipelineLayout|
             -> Result<Arc<wgpu::ComputePipeline>, GpuError> {
                let (_, module) = shaders.get_or_compile_module(device, rel_path)?;
                Ok(Arc::new(device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(rel_path),
                    layout: Some(layout),
                    module: &module,
                    entry_point: Some("main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    cache: None,
                })))
            };
            let prores_dequant = mk("codec/prores_dequant.wgsl", &pl)?;
            let dnx_dequant = mk("codec/dnx_dequant.wgsl", &pl)?;
            let idct8x8 = mk("codec/idct8x8.wgsl", &pl)?;
            let fdct8x8 = mk("codec/fdct8x8.wgsl", &pl)?;
            let prores_slice_bits = mk("codec/prores_slice_bits.wgsl", &pl)?;
            let prores_pack_rgba = mk("codec/prores_pack_rgba.wgsl", &pack_pl)?;
            self.pipelines = Some(CachedPipelines {
                bgl,
                pack_bgl,
                prores_dequant,
                dnx_dequant,
                idct8x8,
                fdct8x8,
                prores_slice_bits,
                prores_pack_rgba,
            });
        }
        self.pipelines
            .as_ref()
            .ok_or_else(|| GpuError::InvalidGraph("codec pipelines missing".to_owned()))
    }

    fn ensure_storage_buf(
        slot: &mut Option<(u64, GpuBuffer)>,
        gpu: &GpuDevice,
        label: &str,
        bytes: u64,
        usage: wgpu::BufferUsages,
    ) {
        let needed = bytes.max(64);
        // Slots are shared between the decode and encode paths, which need different usage
        // flags; recreate on a missing flag too, keeping the union so the paths stop thrashing.
        let recreate =
            slot.as_ref().is_none_or(|(cap, buf)| *cap < needed || !buf.usage().contains(usage));
        if recreate {
            let usage = slot.as_ref().map_or(usage, |(_, buf)| buf.usage() | usage);
            let cap =
                slot.as_ref().map_or(0, |(cap, _)| *cap).max(needed.next_power_of_two().max(4096));
            let buf = gpu.alloc_buffer(
                MemPool::Codec,
                &wgpu::BufferDescriptor {
                    label: Some(label),
                    size: cap,
                    usage,
                    mapped_at_creation: false,
                },
            );
            *slot = Some((cap, buf));
        }
    }

    fn ensure_uniform_bufs(&mut self, gpu: &GpuDevice) {
        if self.uniform_dequant.is_none() {
            self.uniform_dequant = Some(gpu.alloc_buffer(
                MemPool::Codec,
                &wgpu::BufferDescriptor {
                    label: Some("umbra-codec-u-dequant"),
                    size: 256,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            ));
        }
        if self.uniform_dct.is_none() {
            self.uniform_dct = Some(gpu.alloc_buffer(
                MemPool::Codec,
                &wgpu::BufferDescriptor {
                    label: Some("umbra-codec-u-dct"),
                    size: 256,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            ));
        }
        if self.uniform_pack.is_none() {
            self.uniform_pack = Some(gpu.alloc_buffer(
                MemPool::Codec,
                &wgpu::BufferDescriptor {
                    label: Some("umbra-codec-u-pack"),
                    size: 256,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            ));
        }
    }

    /// Decode a ProRes compressed frame using T4 entropy + GPU `prores_dequant.wgsl` + `idct8x8.wgsl`,
    /// reading back planar `u16` output frames (`VG-HW-006` parity & CPU-frame twin verification).
    pub fn decode_prores_frame(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        data: &[u8],
        opts: &prores::DecodeOptions,
    ) -> Result<prores::Frame, String> {
        let mut entropy = self.prores_entropy.take().unwrap_or_else(|| ProResEntropyData {
            header: prores::FrameHeader {
                header_size: 20,
                bitstream_version: 0,
                encoder_id: *b"umbr",
                width: 0,
                height: 0,
                chroma: ChromaFormat::Yuv422,
                interlace: prores::Interlace::Progressive,
                aspect_ratio: 0,
                frame_rate_code: 0,
                color: Default::default(),
                alpha: AlphaType::None,
                qmat_luma: [4; 64],
                qmat_chroma: [4; 64],
                luma_matrix_present: false,
                chroma_matrix_present: false,
            },
            depth: 10,
            interlaced: false,
            total_blocks: 0,
            packed_levels: Vec::new(),
            blocks: Vec::new(),
            alpha: None,
            needs_cpu_fallback: false,
        });
        let parse_res = prores::decode_frame_entropy(data, opts);
        match parse_res {
            Ok(parsed) => {
                entropy = parsed;
            }
            Err(e) => {
                self.prores_entropy = Some(entropy);
                return Err(e.to_string());
            }
        }
        if entropy.needs_cpu_fallback {
            self.prores_entropy = Some(entropy);
            return prores::decode_frame_with(data, opts).map_err(|e| e.to_string());
        }

        let hdr = entropy.header.clone();
        let depth = entropy.depth;
        let width = u32::from(hdr.width);
        let height = u32::from(hdr.height);
        let cw = hdr.chroma.chroma_width(width);
        let plane_spec = PlanePackSpec::unpadded_even(width, height, cw, height);
        let total_u32 = plane_spec.total_u32;
        let out_bytes = (total_u32 as u64) * 4;

        let res = self.run_prores_dequant_idct(
            gpu,
            shaders,
            &entropy,
            &plane_spec,
            None,
            Some(out_bytes),
        );
        let read_bytes = match res {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                self.prores_entropy = Some(entropy);
                return Err("missing readback output".to_owned());
            }
            Err(e) => {
                self.prores_entropy = Some(entropy);
                return Err(e);
            }
        };

        let y = unpack_u16_plane(
            &read_bytes,
            plane_spec.base_u32[0],
            plane_spec.row_u32[0],
            width,
            height,
        );
        let cb = unpack_u16_plane(
            &read_bytes,
            plane_spec.base_u32[1],
            plane_spec.row_u32[1],
            cw,
            height,
        );
        let cr = unpack_u16_plane(
            &read_bytes,
            plane_spec.base_u32[2],
            plane_spec.row_u32[2],
            cw,
            height,
        );
        let alpha = entropy.alpha.take();
        self.prores_entropy = Some(entropy);

        Ok(prores::Frame {
            width,
            height,
            chroma: hdr.chroma,
            bit_depth: depth,
            y,
            cb,
            cr,
            alpha,
            interlace: hdr.interlace,
            color: hdr.color,
            aspect_ratio: hdr.aspect_ratio,
            frame_rate_code: hdr.frame_rate_code,
        })
    }

    /// Decode a ProRes compressed frame directly into pooled GPU `R16Unorm` textures (ZERO CPU
    /// decoded pixel readback!) for `--decode-bench` and timeline playback (`M2-13`, `ARCH Â§9.1`).
    pub fn decode_prores_to_gpu_planes(
        &mut self,
        gpu: &GpuDevice,
        pool: &mut TexturePool,
        shaders: &mut ShaderCache,
        data: &[u8],
        opts: &prores::DecodeOptions,
    ) -> Result<DecodedCodecGpuPlanes, String> {
        let mut entropy = self.prores_entropy.take().unwrap_or_else(|| ProResEntropyData {
            header: prores::FrameHeader {
                header_size: 20,
                bitstream_version: 0,
                encoder_id: *b"umbr",
                width: 0,
                height: 0,
                chroma: ChromaFormat::Yuv422,
                interlace: prores::Interlace::Progressive,
                aspect_ratio: 0,
                frame_rate_code: 0,
                color: Default::default(),
                alpha: AlphaType::None,
                qmat_luma: [4; 64],
                qmat_chroma: [4; 64],
                luma_matrix_present: false,
                chroma_matrix_present: false,
            },
            depth: 10,
            interlaced: false,
            total_blocks: 0,
            packed_levels: Vec::new(),
            blocks: Vec::new(),
            alpha: None,
            needs_cpu_fallback: false,
        });
        if let Err(e) = prores::decode::decode_frame_entropy_into(data, opts, &mut entropy) {
            self.prores_entropy = Some(entropy);
            return Err(e.to_string());
        }
        if entropy.needs_cpu_fallback {
            let cpu = prores::decode_frame_with(data, opts).map_err(|e| e.to_string())?;
            self.prores_entropy = Some(entropy);
            return upload_prores_cpu_to_pool(gpu, pool, &cpu);
        }

        let width = u32::from(entropy.header.width);
        let height = u32::from(entropy.header.height);
        let cw = entropy.header.chroma.chroma_width(width);
        let plane_spec = PlanePackSpec::tex_256_aligned(width, height, cw, height);
        let h_y = pool
            .acquire(
                gpu,
                TextureKey::plane(width, height, wgpu::TextureFormat::R16Unorm),
                "prores-gpu-y",
            )
            .map_err(|e| e.to_string())?;
        let h_cb = pool
            .acquire(
                gpu,
                TextureKey::plane(cw, height, wgpu::TextureFormat::R16Unorm),
                "prores-gpu-cb",
            )
            .map_err(|e| e.to_string())?;
        let h_cr = pool
            .acquire(
                gpu,
                TextureKey::plane(cw, height, wgpu::TextureFormat::R16Unorm),
                "prores-gpu-cr",
            )
            .map_err(|e| e.to_string())?;

        let textures = [
            pool.get(h_y).ok_or("missing Y pool texture")?.texture.clone(),
            pool.get(h_cb).ok_or("missing Cb pool texture")?.texture.clone(),
            pool.get(h_cr).ok_or("missing Cr pool texture")?.texture.clone(),
        ];

        let run_res = self.run_prores_dequant_idct(
            gpu,
            shaders,
            &entropy,
            &plane_spec,
            Some(&textures),
            None,
        );
        let depth = entropy.depth;
        let color = entropy.header.color;
        self.prores_entropy = Some(entropy);
        run_res?;

        Ok(DecodedCodecGpuPlanes {
            y: h_y,
            cb: h_cb,
            cr: h_cr,
            width,
            height,
            chroma_width: cw,
            chroma_height: height,
            bit_depth: depth,
            primaries: color.primaries,
            transfer: color.transfer,
            matrix: color.matrix,
        })
    }

    /// Decode a DNxHD/DNxHR compressed frame directly into pooled GPU `R16Unorm` textures (ZERO
    /// CPU decoded pixel readback!) for `--decode-bench` and timeline playback (`M2-13`).
    pub fn decode_dnx_to_gpu_planes(
        &mut self,
        gpu: &GpuDevice,
        pool: &mut TexturePool,
        shaders: &mut ShaderCache,
        data: &[u8],
        opts: &dnx::DecodeOptions,
    ) -> Result<DecodedCodecGpuPlanes, String> {
        let parsed = dnx::decode_frame_entropy(data, opts).map_err(|e| e.to_string())?;
        let entropy = self.dnx_entropy.insert(parsed);
        if entropy.needs_cpu_fallback || entropy.total_blocks == 0 {
            let cpu = dnx::decode_frame_with(data, opts).map_err(|e| e.to_string())?;
            let cw = cpu.chroma_width();
            let ch = cpu.chroma_height();
            return upload_raw_planes_to_pool(
                gpu,
                pool,
                &cpu.y,
                &cpu.cb,
                &cpu.cr,
                cpu.width,
                cpu.height,
                cw,
                ch,
                cpu.bit_depth,
                "dnx-cpu",
            );
        }

        let width = entropy.width;
        let height = entropy.height;
        let cw = entropy.chroma.chroma_width(width);
        let ch = entropy.chroma.chroma_height(height);
        let plane_spec = PlanePackSpec::tex_256_aligned(width, height, cw, ch);

        let h_y = pool
            .acquire(
                gpu,
                TextureKey::plane(width, height, wgpu::TextureFormat::R16Unorm),
                "dnx-gpu-y",
            )
            .map_err(|e| e.to_string())?;
        let h_cb = pool
            .acquire(gpu, TextureKey::plane(cw, ch, wgpu::TextureFormat::R16Unorm), "dnx-gpu-cb")
            .map_err(|e| e.to_string())?;
        let h_cr = pool
            .acquire(gpu, TextureKey::plane(cw, ch, wgpu::TextureFormat::R16Unorm), "dnx-gpu-cr")
            .map_err(|e| e.to_string())?;

        let textures = [
            pool.get(h_y).ok_or("missing Y pool texture")?.texture.clone(),
            pool.get(h_cb).ok_or("missing Cb pool texture")?.texture.clone(),
            pool.get(h_cr).ok_or("missing Cr pool texture")?.texture.clone(),
        ];

        let entropy_owned = self.dnx_entropy.take().ok_or("missing dnx entropy")?;
        let run_res = self.run_dnx_dequant_idct(
            gpu,
            shaders,
            &entropy_owned,
            &plane_spec,
            Some(&textures),
            None,
        );
        let bit_depth = entropy_owned.bit_depth;
        let vol = entropy_owned.header.color_volume;
        self.dnx_entropy = Some(entropy_owned);
        run_res?;

        let (primaries, transfer, matrix) = match vol {
            dnx::ColorVolume::Bt2020Ncl => (9, 14, 9),
            dnx::ColorVolume::Bt2020Cl => (9, 14, 10),
            _ => (1, 1, 1),
        };
        Ok(DecodedCodecGpuPlanes {
            y: h_y,
            cb: h_cb,
            cr: h_cr,
            width,
            height,
            chroma_width: cw,
            chroma_height: ch,
            bit_depth,
            primaries,
            transfer,
            matrix,
        })
    }

    /// Decode a DNxHD/DNxHR frame using T4 entropy + GPU `dnx_dequant.wgsl` + `idct8x8.wgsl`.
    pub fn decode_dnx_frame(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        data: &[u8],
        opts: &dnx::DecodeOptions,
    ) -> Result<dnx::Frame, String> {
        let parsed = dnx::decode_frame_entropy(data, opts).map_err(|e| e.to_string())?;
        let entropy = self.dnx_entropy.insert(parsed);
        if entropy.needs_cpu_fallback || entropy.total_blocks == 0 {
            return dnx::decode_frame_with(data, opts).map_err(|e| e.to_string());
        }

        let width = entropy.width;
        let height = entropy.height;
        let cw = entropy.chroma.chroma_width(width);
        let ch = entropy.chroma.chroma_height(height);
        let plane_spec = PlanePackSpec::unpadded_even(width, height, cw, ch);
        let out_bytes = (plane_spec.total_u32 as u64) * 4;

        let entropy_owned = self.dnx_entropy.take().ok_or("missing dnx entropy")?;
        let read_res = self.run_dnx_dequant_idct(
            gpu,
            shaders,
            &entropy_owned,
            &plane_spec,
            None,
            Some(out_bytes),
        );
        let bit_depth = entropy_owned.bit_depth;
        let chroma = entropy_owned.chroma;
        let rgb = entropy_owned.rgb;
        let header = entropy_owned.header.clone();
        let alpha = entropy_owned.alpha.clone();
        self.dnx_entropy = Some(entropy_owned);
        let read_bytes = read_res?.ok_or_else(|| "missing DNx readback".to_owned())?;

        let y = unpack_u16_plane(
            &read_bytes,
            plane_spec.base_u32[0],
            plane_spec.row_u32[0],
            width,
            height,
        );
        let cb =
            unpack_u16_plane(&read_bytes, plane_spec.base_u32[1], plane_spec.row_u32[1], cw, ch);
        let cr =
            unpack_u16_plane(&read_bytes, plane_spec.base_u32[2], plane_spec.row_u32[2], cw, ch);

        Ok(dnx::Frame {
            width,
            height,
            chroma,
            rgb,
            bit_depth,
            y,
            cb,
            cr,
            alpha,
            interlace: if header.interlaced {
                dnx::Interlace::TopFieldFirst
            } else {
                dnx::Interlace::Progressive
            },
            color_volume: header.color_volume,
            cid: header.cid,
            par: header.par,
        })
    }

    /// Encode a ProRes frame using GPU `fdct8x8.wgsl` + T4 slice rate control & entropy writer.
    pub fn encode_prores_frame(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        frame: &prores::Frame,
        cfg: &prores::EncoderConfig,
    ) -> Result<Vec<u8>, String> {
        let (total_blocks, plan) = self.prores_gpu_stage(gpu, shaders, frame, cfg)?;
        prores::write_from_dct_blocks(
            cfg,
            &self.encode_dct_host[..total_blocks],
            frame.alpha.as_deref(),
            frame.bit_depth,
            plan,
        )
        .map_err(|e| e.to_string())
    }

    /// Encode a sequence of ProRes frames with the T4 slice writer of frame N running while the
    /// GPU transforms and rate-controls frame N + 1. Packets reach `sink` in frame order; the
    /// bitstream of every frame equals [`Self::encode_prores_frame`]'s. Returns the frame count.
    pub fn encode_prores_frames<'f, I>(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        frames: I,
        cfg: &prores::EncoderConfig,
        sink: &mut dyn FnMut(Vec<u8>),
    ) -> Result<usize, String>
    where
        I: IntoIterator<Item = &'f prores::Frame>,
    {
        let mut iter = frames.into_iter().map(|f| Ok(ProresFrameInput::Borrowed(f)));
        self.encode_prores_impl(gpu, shaders, &mut || iter.next().transpose(), cfg, &mut |pkt| {
            sink(pkt);
            Ok(())
        })
    }

    /// Streaming variant of [`Self::encode_prores_frames`] that acquires one owned
    /// [`prores::Frame`] at a time so multi-second 1080p/4K Deliver runs stay bounded in memory
    /// while preserving full GPU + T4 frame pipelining.
    pub fn encode_prores_stream<F, S>(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        mut next_frame: F,
        cfg: &prores::EncoderConfig,
        mut sink: S,
    ) -> Result<usize, String>
    where
        F: FnMut() -> Result<Option<prores::Frame>, String>,
        S: FnMut(Vec<u8>) -> Result<(), String>,
    {
        self.encode_prores_impl(
            gpu,
            shaders,
            &mut || next_frame().map(|opt| opt.map(ProresFrameInput::Owned)),
            cfg,
            &mut sink,
        )
    }

    fn encode_prores_impl<'f>(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        next_frame: &mut dyn FnMut() -> Result<Option<ProresFrameInput<'f>>, String>,
        cfg: &prores::EncoderConfig,
        sink: &mut dyn FnMut(Vec<u8>) -> Result<(), String>,
    ) -> Result<usize, String> {
        type Written = (Result<Vec<u8>, String>, Vec<[f32; 64]>);
        std::thread::scope(|scope| {
            let mut in_flight: Option<std::thread::ScopedJoinHandle<'_, Written>> = None;
            let mut count = 0usize;
            let mut finish = |handle: std::thread::ScopedJoinHandle<'_, Written>,
                              ctx: &mut Self|
             -> Result<(), String> {
                let (packet, blocks) =
                    handle.join().map_err(|_| "ProRes slice writer panicked".to_string())?;
                ctx.encode_dct_host = blocks;
                sink(packet?)?;
                Ok(())
            };
            while let Some(frame_in) = next_frame()? {
                // While the previous frame is written, its blocks are away: the GPU stage fills
                // the spare buffer.
                std::mem::swap(&mut self.encode_dct_host, &mut self.encode_dct_spare);
                let stage = self.prores_gpu_stage(gpu, shaders, frame_in.as_ref(), cfg);
                let blocks = std::mem::take(&mut self.encode_dct_host);
                self.encode_dct_host = std::mem::take(&mut self.encode_dct_spare);
                if let Some(handle) = in_flight.take() {
                    // `finish` returns the written frame's blocks to `encode_dct_host`.
                    let spare = std::mem::take(&mut self.encode_dct_host);
                    finish(handle, self)?;
                    self.encode_dct_spare = std::mem::replace(&mut self.encode_dct_host, spare);
                }
                let (total_blocks, plan) = stage?;
                let depth = frame_in.as_ref().bit_depth;
                in_flight = Some(scope.spawn(move || {
                    let alpha_owned;
                    let alpha = match frame_in {
                        ProresFrameInput::Borrowed(f) => f.alpha.as_deref(),
                        ProresFrameInput::Owned(f) => {
                            alpha_owned = f.alpha;
                            alpha_owned.as_deref()
                        }
                    };
                    let packet = prores::write_from_dct_blocks(
                        cfg,
                        &blocks[..total_blocks],
                        alpha,
                        depth,
                        plan,
                    )
                    .map_err(|e| e.to_string());
                    (packet, blocks)
                }));
                count += 1;
            }
            if let Some(handle) = in_flight.take() {
                let spare = std::mem::take(&mut self.encode_dct_host);
                finish(handle, self)?;
                self.encode_dct_spare = std::mem::replace(&mut self.encode_dct_host, spare);
            }
            Ok(count)
        })
    }

    /// Zero-readback GPU half of a ProRes encode directly from a rendered `Rgba32Float` display
    /// texture view (`M7-15`). Packs BT.709 10-bit Y/Cb/Cr on GPU, runs `fdct8x8`, and runs GPU
    /// slice bit counting without copying RGBA pixels back to the host.
    pub fn prores_gpu_stage_from_rgba_view(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        view: &wgpu::TextureView,
        cfg: &prores::EncoderConfig,
    ) -> Result<(usize, Option<prores::SlicePlan>), String> {
        let (total_blocks, plane_spec) = self.prepare_prores_encode_layout(cfg);
        self.finish_prores_gpu_stage(
            gpu,
            shaders,
            cfg,
            total_blocks,
            &plane_spec,
            10,
            true,
            Some(view),
        )
    }

    /// Take ownership of the most recent GPU FDCT block buffer for background T4 slice coding.
    pub fn take_encode_dct_host(&mut self) -> Vec<[f32; 64]> {
        std::mem::take(&mut self.encode_dct_host)
    }

    /// Return a recycled FDCT block buffer so subsequent GPU readbacks avoid allocation (`ME-8`).
    pub fn return_encode_dct_host(&mut self, buf: Vec<[f32; 64]>) {
        if self.encode_dct_host.capacity() < buf.capacity() {
            self.encode_dct_host = buf;
        }
    }

    fn prepare_prores_encode_layout(
        &mut self,
        cfg: &prores::EncoderConfig,
    ) -> (usize, PlanePackSpec) {
        let chroma = cfg.profile.chroma();
        let w = cfg.width;
        let h = cfg.height;
        let chroma444 = chroma == ChromaFormat::Yuv444;
        let cw = chroma.chroma_width(w);
        let mb_w = (w as usize).div_ceil(16);
        let mb_h = (h as usize).div_ceil(16);
        let widths = row_slice_widths(mb_w, cfg.log2_slice_mbs);
        let c_per_mb = if chroma444 { 4usize } else { 2usize };
        let total_blocks = mb_w * mb_h * (4 + 2 * c_per_mb);

        let key =
            CachedEncodeLayoutKey::ProRes { w, h, chroma444, log2_slice_mbs: cfg.log2_slice_mbs };
        if self.encode_layout_key.as_ref() != Some(&key) {
            self.encode_metas_host.clear();
            self.encode_metas_host.reserve(total_blocks);
            for row in 0..mb_h {
                let mut mb_x = 0usize;
                for &sw in &widths {
                    let x0 = (mb_x * 16) as u32;
                    let y0 = (row * 16) as u32;
                    for mb in 0..sw {
                        for i in 0..4u32 {
                            self.encode_metas_host.push(FdctBlockMeta {
                                unused: 0,
                                plane_and_flags: 0,
                                x0: x0 + (mb as u32) * 16 + (i & 1) * 8,
                                y0: y0 + (i >> 1) * 8,
                            });
                        }
                    }
                    for plane in [1u32, 2u32] {
                        for mb in 0..sw {
                            if chroma444 {
                                for i in 0..4u32 {
                                    self.encode_metas_host.push(FdctBlockMeta {
                                        unused: 0,
                                        plane_and_flags: plane,
                                        x0: x0 + (mb as u32) * 16 + (i >> 1) * 8,
                                        y0: y0 + (i & 1) * 8,
                                    });
                                }
                            } else {
                                for i in 0..2u32 {
                                    self.encode_metas_host.push(FdctBlockMeta {
                                        unused: 0,
                                        plane_and_flags: plane,
                                        x0: (mb_x * 8 + mb * 8) as u32,
                                        y0: y0 + i * 8,
                                    });
                                }
                            }
                        }
                    }
                    mb_x += sw;
                }
            }
            self.encode_layout_key = Some(key);
        }
        (total_blocks, PlanePackSpec::unpadded_even(w, h, cw, h))
    }

    /// GPU half of a ProRes encode: pack the planes, run `fdct8x8` (FDCT blocks land in
    /// `encode_dct_host`) and, when the frame fits one chunk, choose the slice quantisers from
    /// GPU slice bit counts. Returns the block count and the quantiser plan.
    fn prores_gpu_stage(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        frame: &prores::Frame,
        cfg: &prores::EncoderConfig,
    ) -> Result<(usize, Option<prores::SlicePlan>), String> {
        let chroma = cfg.profile.chroma();
        if frame.chroma != chroma {
            return Err(format!("chroma mismatch: expected {chroma:?}, got {:?}", frame.chroma));
        }
        let w = cfg.width;
        let cw = chroma.chroma_width(w);
        let (total_blocks, plane_spec) = self.prepare_prores_encode_layout(cfg);
        pack_three_planes_u16(
            &plane_spec,
            width_and_slice(w, &frame.y),
            width_and_slice(cw, &frame.cb),
            width_and_slice(cw, &frame.cr),
            &mut self.encode_packed_host,
        );
        self.finish_prores_gpu_stage(
            gpu,
            shaders,
            cfg,
            total_blocks,
            &plane_spec,
            frame.bit_depth,
            frame.alpha.is_none(),
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_prores_gpu_stage(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        cfg: &prores::EncoderConfig,
        total_blocks: usize,
        plane_spec: &PlanePackSpec,
        bit_depth: u8,
        no_alpha: bool,
        rgba_view: Option<&wgpu::TextureView>,
    ) -> Result<(usize, Option<prores::SlicePlan>), String> {
        let scale = 2f32.powi(12 - i32::from(bit_depth));
        let gpu_counting =
            no_alpha && total_blocks <= CHUNK_BLOCKS && self.upload_slice_ranges(gpu, cfg);
        self.slice_bits_precount = None;
        self.slice_bits_pending = gpu_counting.then(prores::first_counter_candidates);
        self.run_fdct_with_rgba_view(
            gpu, shaders, plane_spec, 0, scale, 2048.0, 0, cfg, rgba_view,
        )?;
        if !gpu_counting {
            return Ok((total_blocks, None));
        }
        let blocks = std::mem::take(&mut self.encode_dct_host);
        let n = self.slice_count;
        let mut counter = |qs: &[u8]| self.count_prores_slice_bits(gpu, shaders, n, qs);
        let plan = prores::plan_from_dct_blocks(cfg, &blocks[..total_blocks], &mut counter);
        self.encode_dct_host = blocks;
        Ok((total_blocks, plan.map_err(|e| e.to_string())?))
    }

    /// Encode a DNxHR frame using GPU `fdct8x8.wgsl` + T4 rate control & bitstream writer.
    pub fn encode_dnx_frame(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        frame: &dnx::Frame,
        enc: &mut dnx::Encoder,
    ) -> Result<Vec<u8>, String> {
        let cfg = enc.config().clone();
        let w = cfg.width;
        let h = cfg.height;
        let chroma = cfg.chroma();
        let chroma444 = chroma == dnx::ChromaFormat::Yuv444;
        let chroma420 = chroma == dnx::ChromaFormat::Yuv420;
        let cw = chroma.chroma_width(w);
        let ch = chroma.chroma_height(h);
        let nw = (w as usize).div_ceil(16);
        let ns = (h as usize).div_ceil(16);
        let layout: &[(u8, u8, u8)] = if chroma444 {
            &[
                (0, 0, 0),
                (0, 8, 0),
                (1, 0, 0),
                (1, 8, 0),
                (2, 0, 0),
                (2, 8, 0),
                (0, 0, 8),
                (0, 8, 8),
                (1, 0, 8),
                (1, 8, 8),
                (2, 0, 8),
                (2, 8, 8),
            ]
        } else {
            &[
                (0, 0, 0),
                (0, 8, 0),
                (1, 0, 0),
                (2, 0, 0),
                (0, 0, 8),
                (0, 8, 8),
                (1, 0, 8),
                (2, 0, 8),
            ]
        };
        let total_blocks = nw * ns * layout.len();

        let key = CachedEncodeLayoutKey::Dnx { w, h, chroma444, chroma420 };
        if self.encode_layout_key.as_ref() != Some(&key) {
            self.encode_metas_host.clear();
            self.encode_metas_host.reserve(total_blocks);
            let cmbw = if chroma444 { 16usize } else { 8usize };
            let strides_mb = [16usize, cmbw, cmbw];
            for s in 0..ns {
                for mb in 0..nw {
                    for &(pl, xo, yo) in layout {
                        let p = pl as usize;
                        self.encode_metas_host.push(FdctBlockMeta {
                            unused: 0,
                            plane_and_flags: u32::from(pl),
                            x0: (mb * strides_mb[p] + xo as usize) as u32,
                            y0: (s * 16 + yo as usize) as u32,
                        });
                    }
                }
            }
            self.encode_layout_key = Some(key);
        }

        let plane_spec = PlanePackSpec::unpadded_even(w, h, cw, ch);
        pack_three_planes_u16(
            &plane_spec,
            width_and_slice(w, &frame.y),
            width_and_slice(cw, &frame.cb),
            width_and_slice(cw, &frame.cr),
            &mut self.encode_packed_host,
        );

        let enc_depth = i32::from(cfg.bit_depth);
        let shift = enc_depth - i32::from(frame.bit_depth);
        let mid = (1i32 << (enc_depth - 1)) as f32;
        let max_code = ((1u32 << enc_depth) - 1).max(1);
        self.run_fdct(gpu, shaders, &plane_spec, shift as u32, 1.0, mid, max_code)?;

        enc.encode_from_dct_blocks(&self.encode_dct_host[..total_blocks], frame.rgb)
            .map_err(|e| e.to_string())
    }

    fn run_prores_dequant_idct(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        entropy: &ProResEntropyData,
        plane_spec: &PlanePackSpec,
        copy_to_textures: Option<&[wgpu::Texture; 3]>,
        readback_bytes: Option<u64>,
    ) -> Result<Option<Vec<u8>>, String> {
        let total_blocks = entropy.total_blocks;
        if total_blocks == 0 {
            return Err("empty block list".to_owned());
        }
        let device = gpu.device();
        self.ensure_uniform_bufs(gpu);
        let levels_bytes = (entropy.packed_levels.len() * 4) as u64;
        let metas_bytes = std::mem::size_of_val(entropy.blocks.as_slice()) as u64;
        let chunk_cap_blocks = total_blocks.min(CHUNK_BLOCKS);
        let coeffs_bytes = (chunk_cap_blocks * 64 * 4) as u64;
        let out_bytes = (plane_spec.total_u32 as u64) * 4;

        Self::ensure_storage_buf(
            &mut self.packed_levels_buf,
            gpu,
            "umbra-prores-levels",
            levels_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        Self::ensure_storage_buf(
            &mut self.metas_buf,
            gpu,
            "umbra-prores-metas",
            metas_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        Self::ensure_storage_buf(
            &mut self.coeffs_buf,
            gpu,
            "umbra-prores-coeffs",
            coeffs_bytes,
            wgpu::BufferUsages::STORAGE,
        );
        Self::ensure_storage_buf(
            &mut self.planes_io_buf,
            gpu,
            "umbra-prores-out-planes",
            out_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        if let Some(rb_bytes) = readback_bytes {
            Self::ensure_storage_buf(
                &mut self.readback_buf,
                gpu,
                "umbra-codec-readback",
                rb_bytes,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            );
        }

        let _ = self.ensure_pipelines(device, shaders).map_err(|e| e.to_string())?;
        let pipelines = self.pipelines.as_ref().ok_or("missing codec pipelines")?;
        let u_deq = self.uniform_dequant.as_ref().ok_or("missing deq uniform")?;
        let u_dct = self.uniform_dct.as_ref().ok_or("missing dct uniform")?;
        let (_, levels_buf) = self.packed_levels_buf.as_ref().ok_or("missing levels buf")?;
        let (_, metas_buf) = self.metas_buf.as_ref().ok_or("missing metas buf")?;
        let (_, coeffs_buf) = self.coeffs_buf.as_ref().ok_or("missing coeffs buf")?;
        let (_, out_buf) = self.planes_io_buf.as_ref().ok_or("missing out buf")?;

        gpu.queue().write_buffer(levels_buf, 0, bytemuck::cast_slice(&entropy.packed_levels));
        gpu.queue().write_buffer(metas_buf, 0, bytemuck::cast_slice(&entropy.blocks));

        let bg_deq = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-prores-deq-bg"),
            layout: &pipelines.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_deq.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: levels_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: metas_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: coeffs_buf.as_entire_binding() },
            ],
        });
        let bg_idct = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-prores-idct-bg"),
            layout: &pipelines.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_dct.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: coeffs_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: metas_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: out_buf.as_entire_binding() },
            ],
        });

        let qmat_luma = pack_64_u8_to_vec4(&entropy.header.qmat_luma);
        let qmat_chroma = pack_64_u8_to_vec4(&entropy.header.qmat_chroma);
        let depth = entropy.depth;
        let scale = 2f32.powi(i32::from(depth) - 12);
        let bias = (1u32 << (depth - 1)) as f32 + 0.5;
        let reserved = if depth >= 10 { 4 } else { 1 };
        let clamp_min = reserved as f32;
        let clamp_max = ((1i32 << depth) - 1 - reserved) as f32;

        // If >1 chunk, record a Staging/Update+Dispatch sequence per chunk (`encode` chunked submits),
        // for <=262144 blocks (<=4K 4:2:2) everything executes in a single command encoder + submit!
        let mut chunk_start = 0usize;
        let num_chunks = total_blocks.div_ceil(CHUNK_BLOCKS);
        let mut idx = 0usize;
        while chunk_start < total_blocks {
            let chunk_blocks = (total_blocks - chunk_start).min(CHUNK_BLOCKS);
            let deq_u = ProResDequantUniform {
                block_count: chunk_blocks as u32,
                block_offset: chunk_start as u32,
                grid_stride: GRID_STRIDE,
                _pad0: 0,
                qmat_luma,
                qmat_chroma,
            };
            let idct_u = IdctUniform {
                block_count: chunk_blocks as u32,
                block_offset: chunk_start as u32,
                grid_stride: GRID_STRIDE,
                mode_flags: 0,
                scale,
                bias,
                clamp_min,
                clamp_max,
                plane_w: plane_spec.w,
                plane_h: plane_spec.h,
                plane_row_u32: plane_spec.row_u32,
                plane_base_u32: plane_spec.base_u32,
            };
            gpu.queue().write_buffer(u_deq, 0, bytemuck::bytes_of(&deq_u));
            gpu.queue().write_buffer(u_dct, 0, bytemuck::bytes_of(&idct_u));

            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("umbra-prores-decode"),
            });
            let wg_x = (chunk_blocks as u32).min(GRID_STRIDE);
            let wg_y = (chunk_blocks as u32).div_ceil(GRID_STRIDE);
            {
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("prores_dequant"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&pipelines.prores_dequant);
                cp.set_bind_group(0, &bg_deq, &[]);
                cp.dispatch_workgroups(wg_x, wg_y, 1);
            }
            {
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("idct8x8"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&pipelines.idct8x8);
                cp.set_bind_group(0, &bg_idct, &[]);
                cp.dispatch_workgroups(wg_x, wg_y, 1);
            }

            let is_last = idx + 1 == num_chunks;
            if is_last {
                if let Some(texs) = copy_to_textures {
                    copy_packed_planes_to_textures(&mut encoder, out_buf, plane_spec, texs);
                }
                if let Some(rb_bytes) = readback_bytes
                    && let Some((_, rb)) = &self.readback_buf
                {
                    encoder.copy_buffer_to_buffer(out_buf, 0, rb, 0, rb_bytes);
                }
            }
            gpu.queue().submit(std::iter::once(encoder.finish()));
            chunk_start += chunk_blocks;
            idx += 1;
        }

        if let Some(rb_bytes) = readback_bytes {
            let (_, rb) = self.readback_buf.as_ref().ok_or("missing readback buf")?;
            let data = readback_buffer_blocking(device, rb, rb_bytes).map_err(|e| e.to_string())?;
            gpu.check_health().map_err(|e| e.to_string())?;
            return Ok(Some(data));
        }
        gpu.check_health().map_err(|e| e.to_string())?;
        Ok(None)
    }

    fn run_dnx_dequant_idct(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        entropy: &DnxEntropyData,
        plane_spec: &PlanePackSpec,
        copy_to_textures: Option<&[wgpu::Texture; 3]>,
        readback_bytes: Option<u64>,
    ) -> Result<Option<Vec<u8>>, String> {
        let total_blocks = entropy.total_blocks;
        if total_blocks == 0 {
            return Err("empty block list".to_owned());
        }
        let device = gpu.device();
        self.ensure_uniform_bufs(gpu);
        let levels_bytes = (entropy.packed_levels.len() * 4) as u64;
        let metas_bytes = std::mem::size_of_val(entropy.blocks.as_slice()) as u64;
        let chunk_cap_blocks = total_blocks.min(CHUNK_BLOCKS);
        let coeffs_bytes = (chunk_cap_blocks * 64 * 4) as u64;
        let out_bytes = (plane_spec.total_u32 as u64) * 4;

        Self::ensure_storage_buf(
            &mut self.packed_levels_buf,
            gpu,
            "umbra-dnx-levels",
            levels_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        Self::ensure_storage_buf(
            &mut self.metas_buf,
            gpu,
            "umbra-dnx-metas",
            metas_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        Self::ensure_storage_buf(
            &mut self.coeffs_buf,
            gpu,
            "umbra-dnx-coeffs",
            coeffs_bytes,
            wgpu::BufferUsages::STORAGE,
        );
        Self::ensure_storage_buf(
            &mut self.planes_io_buf,
            gpu,
            "umbra-dnx-out-planes",
            out_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        if let Some(rb_bytes) = readback_bytes {
            Self::ensure_storage_buf(
                &mut self.readback_buf,
                gpu,
                "umbra-codec-readback",
                rb_bytes,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            );
        }

        let _ = self.ensure_pipelines(device, shaders).map_err(|e| e.to_string())?;
        let pipelines = self.pipelines.as_ref().ok_or("missing codec pipelines")?;
        let u_deq = self.uniform_dequant.as_ref().ok_or("missing deq uniform")?;
        let u_dct = self.uniform_dct.as_ref().ok_or("missing dct uniform")?;
        let (_, levels_buf) = self.packed_levels_buf.as_ref().ok_or("missing levels buf")?;
        let (_, metas_buf) = self.metas_buf.as_ref().ok_or("missing metas buf")?;
        let (_, coeffs_buf) = self.coeffs_buf.as_ref().ok_or("missing coeffs buf")?;
        let (_, out_buf) = self.planes_io_buf.as_ref().ok_or("missing out buf")?;

        gpu.queue().write_buffer(levels_buf, 0, bytemuck::cast_slice(&entropy.packed_levels));
        gpu.queue().write_buffer(metas_buf, 0, bytemuck::cast_slice(&entropy.blocks));

        let bg_deq = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-dnx-deq-bg"),
            layout: &pipelines.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_deq.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: levels_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: metas_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: coeffs_buf.as_entire_binding() },
            ],
        });
        let bg_idct = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-dnx-idct-bg"),
            layout: &pipelines.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_dct.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: coeffs_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: metas_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: out_buf.as_entire_binding() },
            ],
        });

        let weight_luma = pack_64_u32_bytes_to_vec4(&entropy.weights[0]);
        let weight_chroma = pack_64_u32_bytes_to_vec4(&entropy.weights[1]);
        let p = entropy.p;
        let p_shift = p.trailing_zeros();
        let flags = (p & 0xff) | ((p_shift & 0xff) << 8) | (u32::from(entropy.spec_dequant) << 16);
        let depth = entropy.bit_depth;
        let scale = if depth == 12 { 4.0f32 } else { 1.0f32 };
        let bias = (1u32 << (depth - 1)) as f32 + 0.5;
        let max_code = ((1u32 << depth) - 1) as f32;

        let mut chunk_start = 0usize;
        let num_chunks = total_blocks.div_ceil(CHUNK_BLOCKS);
        let mut idx = 0usize;
        while chunk_start < total_blocks {
            let chunk_blocks = (total_blocks - chunk_start).min(CHUNK_BLOCKS);
            let deq_u = DnxDequantUniform {
                block_count: chunk_blocks as u32,
                block_offset: chunk_start as u32,
                grid_stride: GRID_STRIDE,
                flags,
                inv_4p: 1.0 / (4 * p) as f32,
                p_half: p / 2,
                _pad0: 0,
                _pad1: 0,
                weight_luma,
                weight_chroma,
            };
            let idct_u = IdctUniform {
                block_count: chunk_blocks as u32,
                block_offset: chunk_start as u32,
                grid_stride: GRID_STRIDE,
                mode_flags: 1u32 | if copy_to_textures.is_some() && depth <= 8 { 2 } else { 0 },
                scale,
                bias,
                clamp_min: 0.0,
                clamp_max: max_code,
                plane_w: plane_spec.w,
                plane_h: plane_spec.h,
                plane_row_u32: plane_spec.row_u32,
                plane_base_u32: plane_spec.base_u32,
            };
            gpu.queue().write_buffer(u_deq, 0, bytemuck::bytes_of(&deq_u));
            gpu.queue().write_buffer(u_dct, 0, bytemuck::bytes_of(&idct_u));

            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("umbra-dnx-decode"),
            });
            let wg_x = (chunk_blocks as u32).min(GRID_STRIDE);
            let wg_y = (chunk_blocks as u32).div_ceil(GRID_STRIDE);
            {
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("dnx_dequant"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&pipelines.dnx_dequant);
                cp.set_bind_group(0, &bg_deq, &[]);
                cp.dispatch_workgroups(wg_x, wg_y, 1);
            }
            {
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("idct8x8"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&pipelines.idct8x8);
                cp.set_bind_group(0, &bg_idct, &[]);
                cp.dispatch_workgroups(wg_x, wg_y, 1);
            }

            let is_last = idx + 1 == num_chunks;
            if is_last {
                if let Some(texs) = copy_to_textures {
                    copy_packed_planes_to_textures(&mut encoder, out_buf, plane_spec, texs);
                }
                if let Some(rb_bytes) = readback_bytes
                    && let Some((_, rb)) = &self.readback_buf
                {
                    encoder.copy_buffer_to_buffer(out_buf, 0, rb, 0, rb_bytes);
                }
            }
            gpu.queue().submit(std::iter::once(encoder.finish()));
            chunk_start += chunk_blocks;
            idx += 1;
        }

        if let Some(rb_bytes) = readback_bytes {
            let (_, rb) = self.readback_buf.as_ref().ok_or("missing readback buf")?;
            let data = readback_buffer_blocking(device, rb, rb_bytes).map_err(|e| e.to_string())?;
            gpu.check_health().map_err(|e| e.to_string())?;
            return Ok(Some(data));
        }
        gpu.check_health().map_err(|e| e.to_string())?;
        Ok(None)
    }

    /// Upload the ProRes slice block ranges of `cfg` for `prores_slice_bits.wgsl`.
    fn upload_slice_ranges(&mut self, gpu: &GpuDevice, cfg: &prores::EncoderConfig) -> bool {
        let Ok(ranges) = prores::slice_block_ranges(cfg) else {
            return false;
        };
        let bytes = std::mem::size_of_val(ranges.as_slice()) as u64;
        Self::ensure_storage_buf(
            &mut self.slice_ranges_buf,
            gpu,
            "umbra-prores-slice-ranges",
            bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        let Some((_, buf)) = self.slice_ranges_buf.as_ref() else {
            return false;
        };
        gpu.queue().write_buffer(buf, 0, bytemuck::cast_slice(&ranges));
        self.slice_count = ranges.len();
        true
    }

    /// FDCT blocks of the last ProRes or DNx frame encoded through this context (test access).
    #[must_use]
    pub fn last_encode_dct_blocks(&self) -> &[[f32; 64]] {
        &self.encode_dct_host
    }

    /// Count the bits of every slice for each candidate quantiser on the GPU (see
    /// [`prores::SliceBitCounter`]) from the coefficients of the last ProRes frame encoded through
    /// this context. `None` on any GPU error, which selects the CPU rate control.
    pub fn count_prores_slice_bits(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        slice_count: usize,
        qs: &[u8],
    ) -> Option<Vec<u64>> {
        // The first round of every frame was counted in the FDCT submission.
        if let Some((pq, counts)) = self.slice_bits_precount.take()
            && pq == qs
        {
            return Some(counts);
        }
        let (bg, out_bytes) = self.prepare_slice_bits(gpu, shaders, slice_count, qs)?;
        let mut encoder = gpu.device().create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("umbra-prores-slice-bits"),
        });
        self.record_slice_bits(&mut encoder, &bg, slice_count, out_bytes)?;
        gpu.queue().submit(std::iter::once(encoder.finish()));
        self.read_slice_bits(gpu, out_bytes)
    }

    /// Size the slice-bit buffers, write the candidate uniform and build the bind group.
    fn prepare_slice_bits(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        slice_count: usize,
        qs: &[u8],
    ) -> Option<(wgpu::BindGroup, u64)> {
        if qs.is_empty() || qs.len() > prores::COUNTER_MAX_CANDIDATES || slice_count == 0 {
            return None;
        }
        let device = gpu.device();
        if self.uniform_bits.is_none() {
            self.uniform_bits = Some(gpu.alloc_buffer(
                MemPool::Codec,
                &wgpu::BufferDescriptor {
                    label: Some("umbra-codec-u-slice-bits"),
                    size: std::mem::size_of::<SliceBitsUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            ));
        }
        let out_bytes = (slice_count * qs.len() * 4) as u64;
        Self::ensure_storage_buf(
            &mut self.slice_bits_buf,
            gpu,
            "umbra-prores-slice-bits",
            out_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        Self::ensure_storage_buf(
            &mut self.slice_bits_readback,
            gpu,
            "umbra-prores-slice-bits-readback",
            out_bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );
        self.ensure_pipelines(device, shaders).ok()?;
        let pipelines = self.pipelines.as_ref()?;
        let u_bits = self.uniform_bits.as_ref()?;
        let (_, coeffs_buf) = self.coeffs_buf.as_ref()?;
        let (_, ranges_buf) = self.slice_ranges_buf.as_ref()?;
        let (_, bits_buf) = self.slice_bits_buf.as_ref()?;

        let mut q_inv = [[0f32; 4]; 4];
        for (i, &q) in qs.iter().enumerate() {
            q_inv[i / 4][i % 4] = prores::quantiser_reciprocal(q);
        }
        let uniform = SliceBitsUniform {
            slice_count: slice_count as u32,
            cand_count: qs.len() as u32,
            _pad0: 0,
            _pad1: 0,
            q_inv,
        };
        gpu.queue().write_buffer(u_bits, 0, bytemuck::bytes_of(&uniform));
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-prores-slice-bits-bg"),
            layout: &pipelines.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_bits.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: coeffs_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: ranges_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: bits_buf.as_entire_binding() },
            ],
        });
        Some((bg, out_bytes))
    }

    /// Record the slice-bit dispatch and its copy to the readback buffer.
    fn record_slice_bits(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        bg: &wgpu::BindGroup,
        slice_count: usize,
        out_bytes: u64,
    ) -> Option<()> {
        let pipelines = self.pipelines.as_ref()?;
        let (_, bits_buf) = self.slice_bits_buf.as_ref()?;
        let (_, rb_buf) = self.slice_bits_readback.as_ref()?;
        {
            let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("prores_slice_bits"),
                timestamp_writes: None,
            });
            cp.set_pipeline(&pipelines.prores_slice_bits);
            cp.set_bind_group(0, bg, &[]);
            cp.dispatch_workgroups(slice_count as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(bits_buf, 0, rb_buf, 0, out_bytes);
        Some(())
    }

    /// Map the slice-bit readback buffer after its submission.
    fn read_slice_bits(&self, gpu: &GpuDevice, out_bytes: u64) -> Option<Vec<u64>> {
        let (_, rb_buf) = self.slice_bits_readback.as_ref()?;
        let (tx, rx) = mpsc::channel();
        rb_buf.slice(..out_bytes).map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        gpu.device().poll(wgpu::PollType::wait_indefinitely()).ok()?;
        rx.recv().ok()?.ok()?;
        let counts = {
            let mapped = rb_buf.slice(..out_bytes).get_mapped_range().ok()?;
            let words: &[u32] = bytemuck::cast_slice(&mapped);
            words.iter().map(|&b| u64::from(b)).collect::<Vec<u64>>()
        };
        rb_buf.unmap();
        gpu.check_health().ok()?;
        Some(counts)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_fdct(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        plane_spec: &PlanePackSpec,
        bit_shift: u32,
        in_scale: f32,
        in_bias: f32,
        max_code: u32,
    ) -> Result<(), String> {
        let dummy =
            prores::EncoderConfig::new(prores::Profile::Hq, plane_spec.w[0], plane_spec.h[0]);
        self.run_fdct_with_rgba_view(
            gpu, shaders, plane_spec, bit_shift, in_scale, in_bias, max_code, &dummy, None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn run_fdct_with_rgba_view(
        &mut self,
        gpu: &GpuDevice,
        shaders: &mut ShaderCache,
        plane_spec: &PlanePackSpec,
        bit_shift: u32,
        in_scale: f32,
        in_bias: f32,
        max_code: u32,
        cfg: &prores::EncoderConfig,
        rgba_view: Option<&wgpu::TextureView>,
    ) -> Result<(), String> {
        let total_blocks = self.encode_metas_host.len();
        if total_blocks == 0 {
            return Err("empty FDCT block list".to_owned());
        }
        let device = gpu.device();
        self.ensure_uniform_bufs(gpu);

        let in_bytes = (plane_spec.total_u32 as u64) * 4;
        let metas_bytes = std::mem::size_of_val(self.encode_metas_host.as_slice()) as u64;
        let chunk_cap = total_blocks.min(CHUNK_BLOCKS);
        let coeffs_bytes = (chunk_cap * 64 * 4) as u64;

        Self::ensure_storage_buf(
            &mut self.planes_io_buf,
            gpu,
            "umbra-fdct-in-planes",
            in_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        Self::ensure_storage_buf(
            &mut self.metas_buf,
            gpu,
            "umbra-fdct-metas",
            metas_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        Self::ensure_storage_buf(
            &mut self.coeffs_buf,
            gpu,
            "umbra-fdct-coeffs",
            coeffs_bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        Self::ensure_storage_buf(
            &mut self.readback_buf,
            gpu,
            "umbra-fdct-readback",
            coeffs_bytes,
            wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        );

        let _ = self.ensure_pipelines(device, shaders).map_err(|e| e.to_string())?;
        let precount = match self.slice_bits_pending.take() {
            Some(qs) if total_blocks <= CHUNK_BLOCKS => {
                let n = self.slice_count;
                self.prepare_slice_bits(gpu, shaders, n, &qs).map(|(bg, bytes)| (qs, bg, bytes, n))
            }
            _ => None,
        };
        let pipelines = self.pipelines.as_ref().ok_or("missing codec pipelines")?;
        let u_dct = self.uniform_dct.as_ref().ok_or("missing dct uniform")?;
        let u_pack = self.uniform_pack.as_ref().ok_or("missing pack uniform")?;
        let (_, in_buf) = self.planes_io_buf.as_ref().ok_or("missing in buf")?;
        let (_, metas_buf) = self.metas_buf.as_ref().ok_or("missing metas buf")?;
        let (_, coeffs_buf) = self.coeffs_buf.as_ref().ok_or("missing coeffs buf")?;
        let (_, rb_buf) = self.readback_buf.as_ref().ok_or("missing rb buf")?;

        let pack_dispatch = if let Some(view) = rgba_view {
            let is_444 = cfg.profile.chroma() == ChromaFormat::Yuv444;
            let pack_u = PackRgbaUniform {
                dst_w: plane_spec.w[0],
                dst_h: plane_spec.h[0],
                cw: plane_spec.w[1],
                is_444: u32::from(is_444),
                base_y_u32: plane_spec.base_u32[0],
                base_cb_u32: plane_spec.base_u32[1],
                base_cr_u32: plane_spec.base_u32[2],
                row_y_u32: plane_spec.row_u32[0],
                row_c_u32: plane_spec.row_u32[1],
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
            };
            gpu.queue().write_buffer(u_pack, 0, bytemuck::bytes_of(&pack_u));
            let bg_pack = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("umbra-prores-pack-bg"),
                layout: &pipelines.pack_bgl,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: u_pack.as_entire_binding() },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry { binding: 2, resource: in_buf.as_entire_binding() },
                ],
            });
            Some((bg_pack, plane_spec.row_u32[1].div_ceil(8), plane_spec.h[0].div_ceil(8)))
        } else {
            gpu.queue().write_buffer(in_buf, 0, bytemuck::cast_slice(&self.encode_packed_host));
            None
        };
        gpu.queue().write_buffer(metas_buf, 0, bytemuck::cast_slice(&self.encode_metas_host));

        let bg_fdct = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("umbra-fdct-bg"),
            layout: &pipelines.bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: u_dct.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: in_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: metas_buf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: coeffs_buf.as_entire_binding() },
            ],
        });

        self.encode_dct_host.resize(total_blocks, [0f32; 64]);
        let mut chunk_start = 0usize;
        while chunk_start < total_blocks {
            let chunk_blocks = (total_blocks - chunk_start).min(CHUNK_BLOCKS);
            let chunk_bytes = (chunk_blocks * 64 * 4) as u64;
            let fdct_u = FdctUniform {
                block_count: chunk_blocks as u32,
                block_offset: chunk_start as u32,
                grid_stride: GRID_STRIDE,
                bit_shift,
                in_scale,
                in_bias,
                max_code,
                _pad0: 0,
                plane_w: plane_spec.w,
                plane_h: plane_spec.h,
                plane_row_u32: plane_spec.row_u32,
                plane_base_u32: plane_spec.base_u32,
            };
            gpu.queue().write_buffer(u_dct, 0, bytemuck::bytes_of(&fdct_u));

            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("umbra-fdct-encode"),
            });
            if chunk_start == 0
                && let Some((ref bg_pack, pw_wg, ph_wg)) = pack_dispatch
            {
                let mut pp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("prores_pack_rgba"),
                    timestamp_writes: None,
                });
                pp.set_pipeline(&pipelines.prores_pack_rgba);
                pp.set_bind_group(0, bg_pack, &[]);
                pp.dispatch_workgroups(pw_wg, ph_wg, 1);
            }
            let wg_x = (chunk_blocks as u32).min(GRID_STRIDE);
            let wg_y = (chunk_blocks as u32).div_ceil(GRID_STRIDE);
            {
                let mut cp = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("fdct8x8"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&pipelines.fdct8x8);
                cp.set_bind_group(0, &bg_fdct, &[]);
                cp.dispatch_workgroups(wg_x, wg_y, 1);
            }
            encoder.copy_buffer_to_buffer(coeffs_buf, 0, rb_buf, 0, chunk_bytes);
            let precount_recorded = match &precount {
                Some((_, bg, bytes, n)) => {
                    self.record_slice_bits(&mut encoder, bg, *n, *bytes).is_some()
                }
                None => false,
            };
            gpu.queue().submit(std::iter::once(encoder.finish()));

            readback_f32_blocks_into(
                device,
                rb_buf,
                chunk_bytes,
                &mut self.encode_dct_host[chunk_start..chunk_start + chunk_blocks],
            )
            .map_err(|e| e.to_string())?;
            if precount_recorded && let Some((qs, _, bytes, _)) = &precount {
                self.slice_bits_precount =
                    self.read_slice_bits(gpu, *bytes).map(|c| (qs.clone(), c));
            }

            chunk_start += chunk_blocks;
        }
        gpu.check_health().map_err(|e| e.to_string())?;
        Ok(())
    }
}

struct PlanePackSpec {
    w: [u32; 4],
    h: [u32; 4],
    row_u32: [u32; 4],
    base_u32: [u32; 4],
    total_u32: usize,
}

impl PlanePackSpec {
    fn unpadded_even(w: u32, h: u32, cw: u32, ch: u32) -> Self {
        let r0 = w.div_ceil(2);
        let r1 = cw.div_ceil(2);
        let r2 = cw.div_ceil(2);
        let b0 = 0u32;
        let b1 = b0 + r0 * h;
        let b2 = b1 + r1 * ch;
        let total = (b2 + r2 * ch) as usize;
        Self {
            w: [w, cw, cw, 0],
            h: [h, ch, ch, 0],
            row_u32: [r0, r1, r2, 0],
            base_u32: [b0, b1, b2, 0],
            total_u32: total,
        }
    }

    fn tex_256_aligned(w: u32, h: u32, cw: u32, ch: u32) -> Self {
        let r0 = (aligned_row_bytes((w as usize) * 2) / 4) as u32;
        let r1 = (aligned_row_bytes((cw as usize) * 2) / 4) as u32;
        let r2 = r1;
        let b0 = 0u32;
        let b1 = b0 + r0 * h;
        let b2 = b1 + r1 * ch;
        let total = (b2 + r2 * ch) as usize;
        Self {
            w: [w, cw, cw, 0],
            h: [h, ch, ch, 0],
            row_u32: [r0, r1, r2, 0],
            base_u32: [b0, b1, b2, 0],
            total_u32: total,
        }
    }
}

fn width_and_slice(w: u32, s: &[u16]) -> (u32, &[u16]) {
    (w, s)
}

fn pack_three_planes_u16(
    spec: &PlanePackSpec,
    y: (u32, &[u16]),
    cb: (u32, &[u16]),
    cr: (u32, &[u16]),
    dst: &mut Vec<u32>,
) {
    dst.resize(spec.total_u32, 0u32);
    for (plane_idx, (pw, src)) in [y, cb, cr].into_iter().enumerate() {
        let w = pw as usize;
        let h = spec.h[plane_idx] as usize;
        let row_u32 = spec.row_u32[plane_idx] as usize;
        let base_u32 = spec.base_u32[plane_idx] as usize;
        if cfg!(target_endian = "little")
            && w.is_multiple_of(2)
            && row_u32 * 2 == w
            && src.len() >= w * h
        {
            // Even rows without padding: the packed words are the little-endian u16 samples.
            let dst_bytes: &mut [u8] =
                bytemuck::cast_slice_mut(&mut dst[base_u32..base_u32 + row_u32 * h]);
            dst_bytes.copy_from_slice(bytemuck::cast_slice(&src[..w * h]));
            continue;
        }
        for row in 0..h {
            let src_row = &src[row * w..row * w + w];
            let dst_row = &mut dst[base_u32 + row * row_u32..base_u32 + row * row_u32 + row_u32];
            for (pair_idx, d) in dst_row.iter_mut().enumerate() {
                let x = pair_idx * 2;
                let lo = u32::from(src_row.get(x).copied().unwrap_or(0));
                let hi = u32::from(src_row.get(x + 1).copied().unwrap_or(0));
                *d = lo | (hi << 16);
            }
        }
    }
}

fn unpack_u16_plane(bytes: &[u8], base_u32: u32, row_u32: u32, w: u32, h: u32) -> Vec<u16> {
    let words: &[u32] = bytemuck::cast_slice(bytes);
    let mut out = Vec::with_capacity((w as usize) * (h as usize));
    let w_usize = w as usize;
    for row in 0..h as usize {
        let start = base_u32 as usize + row * row_u32 as usize;
        for pair_idx in 0..w_usize.div_ceil(2) {
            let word = words[start + pair_idx];
            out.push((word & 0xffff) as u16);
            if pair_idx * 2 + 1 < w_usize {
                out.push((word >> 16) as u16);
            }
        }
    }
    out
}

fn copy_packed_planes_to_textures(
    encoder: &mut wgpu::CommandEncoder,
    src_buf: &wgpu::Buffer,
    spec: &PlanePackSpec,
    textures: &[wgpu::Texture; 3],
) {
    for (p, tex) in textures.iter().enumerate() {
        encoder.copy_buffer_to_texture(
            wgpu::TexelCopyBufferInfo {
                buffer: src_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: u64::from(spec.base_u32[p]) * 4,
                    bytes_per_row: Some(spec.row_u32[p] * 4),
                    rows_per_image: Some(spec.h[p]),
                },
            },
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d { width: spec.w[p], height: spec.h[p], depth_or_array_layers: 1 },
        );
    }
}

fn upload_prores_cpu_to_pool(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    frame: &prores::Frame,
) -> Result<DecodedCodecGpuPlanes, String> {
    let mut planes = upload_raw_planes_to_pool(
        gpu,
        pool,
        &frame.y,
        &frame.cb,
        &frame.cr,
        frame.width,
        frame.height,
        frame.chroma_width(),
        frame.height,
        frame.bit_depth,
        "prores-cpu",
    )?;
    planes.primaries = frame.color.primaries;
    planes.transfer = frame.color.transfer;
    planes.matrix = frame.color.matrix;
    Ok(planes)
}

#[allow(clippy::too_many_arguments)]
fn upload_raw_planes_to_pool(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    y: &[u16],
    cb: &[u16],
    cr: &[u16],
    w: u32,
    h: u32,
    cw: u32,
    ch: u32,
    bit_depth: u8,
    prefix: &str,
) -> Result<DecodedCodecGpuPlanes, String> {
    let h_y = pool
        .acquire(
            gpu,
            TextureKey::plane(w, h, wgpu::TextureFormat::R16Unorm),
            &format!("{prefix}-y"),
        )
        .map_err(|e| e.to_string())?;
    let h_cb = pool
        .acquire(
            gpu,
            TextureKey::plane(cw, ch, wgpu::TextureFormat::R16Unorm),
            &format!("{prefix}-cb"),
        )
        .map_err(|e| e.to_string())?;
    let h_cr = pool
        .acquire(
            gpu,
            TextureKey::plane(cw, ch, wgpu::TextureFormat::R16Unorm),
            &format!("{prefix}-cr"),
        )
        .map_err(|e| e.to_string())?;

    for (hdl, pw, ph, data) in [(h_y, w, h, y), (h_cb, cw, ch, cb), (h_cr, cw, ch, cr)] {
        let tex = pool.get(hdl).ok_or("missing cpu fallback texture")?;
        let scaled_8bit: Vec<u16>;
        let src_words: &[u16] = if bit_depth <= 8 {
            scaled_8bit = data.iter().map(|&v| (v & 0xff) * 257).collect();
            &scaled_8bit
        } else {
            data
        };
        gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(src_words),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pw * 2),
                rows_per_image: Some(ph),
            },
            wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: 1 },
        );
    }
    Ok(DecodedCodecGpuPlanes {
        y: h_y,
        cb: h_cb,
        cr: h_cr,
        width: w,
        height: h,
        chroma_width: cw,
        chroma_height: ch,
        bit_depth,
        primaries: 1,
        transfer: 1,
        matrix: 1,
    })
}

fn pack_64_u8_to_vec4(arr: &[u8; 64]) -> [[u32; 4]; 4] {
    let mut out = [[0u32; 4]; 4];
    for i in 0..16 {
        let b = &arr[i * 4..i * 4 + 4];
        out[i >> 2][i & 3] = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    }
    out
}

fn pack_64_u32_bytes_to_vec4(arr: &[u32; 64]) -> [[u32; 4]; 4] {
    let mut bytes = [0u8; 64];
    for (dst, &src) in bytes.iter_mut().zip(arr.iter()) {
        *dst = src as u8;
    }
    pack_64_u8_to_vec4(&bytes)
}

fn readback_buffer_blocking(
    device: &wgpu::Device,
    buf: &wgpu::Buffer,
    bytes: u64,
) -> Result<Vec<u8>, GpuError> {
    let (tx, rx) = mpsc::channel();
    buf.slice(..bytes).map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| GpuError::Readback(format!("device poll failed: {e}")))?;
    rx.recv()
        .map_err(|e| GpuError::Readback(format!("map channel closed: {e}")))?
        .map_err(|e| GpuError::Readback(format!("buffer map failed: {e}")))?;
    let mapped = buf
        .slice(..bytes)
        .get_mapped_range()
        .map_err(|e| GpuError::Readback(format!("get_mapped_range failed: {e}")))?;
    let out = mapped.to_vec();
    drop(mapped);
    buf.unmap();
    Ok(out)
}

fn readback_f32_blocks_into(
    device: &wgpu::Device,
    buf: &wgpu::Buffer,
    bytes: u64,
    dst: &mut [[f32; 64]],
) -> Result<(), GpuError> {
    let (tx, rx) = mpsc::channel();
    buf.slice(..bytes).map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| GpuError::Readback(format!("device poll failed: {e}")))?;
    rx.recv()
        .map_err(|e| GpuError::Readback(format!("map channel closed: {e}")))?
        .map_err(|e| GpuError::Readback(format!("buffer map failed: {e}")))?;
    let mapped = buf
        .slice(..bytes)
        .get_mapped_range()
        .map_err(|e| GpuError::Readback(format!("get_mapped_range failed: {e}")))?;
    let dst_bytes: &mut [u8] = bytemuck::cast_slice_mut(dst);
    dst_bytes.copy_from_slice(&mapped);
    drop(mapped);
    buf.unmap();
    Ok(())
}

enum ProresFrameInput<'f> {
    Borrowed(&'f prores::Frame),
    Owned(prores::Frame),
}

impl ProresFrameInput<'_> {
    fn as_ref(&self) -> &prores::Frame {
        match self {
            Self::Borrowed(f) => f,
            Self::Owned(f) => f,
        }
    }
}
