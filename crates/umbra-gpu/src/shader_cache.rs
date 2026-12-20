//! WGSL shader module and compute pipeline cache with `//!include` expansion
//! and naga validation (`docs/ARCHITECTURE.md` §6.4).

use crate::error::GpuError;
use crate::shader_lib;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Binding descriptor kind for a compute pass binding slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BindingKind {
    /// Non-filterable `texture_2d<f32>` (ARCHITECTURE §6.1, GV-5).
    SampledTexture2d,
    /// Non-filterable `texture_3d<f32>` for 3D LUTs (`lut3d.wgsl`, M4-01 / M4-05).
    SampledTexture3d,
    /// Write-only `texture_storage_2d<rgba32float, write>` (GV-2).
    StorageWriteRgba32f,
    /// Write-only `texture_storage_2d<rgba8unorm, write>` for final GUI viewer display.
    StorageWriteRgba8Unorm,
    /// Write-only `texture_storage_2d<rgba16float, write>` for frame cache entries (ME-2).
    StorageWriteRgba16Float,
    /// `var<uniform>` buffer binding.
    UniformBuffer,
    /// Read-only `var<storage, read>` buffer binding (`power_window.wgsl`, M5-03).
    StorageReadBuffer,
}

/// One entry in a [`BindGroupLayoutKey`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayoutEntryKey {
    pub binding: u32,
    pub kind: BindingKind,
}

/// Ordered bind group layout signature.
pub type BindGroupLayoutKey = Vec<LayoutEntryKey>;
/// Full pipeline layout signature across bind groups `0..N`.
pub type PipelineLayoutKey = Vec<BindGroupLayoutKey>;

/// Cache of validated WGSL [`wgpu::ShaderModule`]s, layouts, and [`wgpu::ComputePipeline`]s.
#[derive(Debug)]
pub struct ShaderCache {
    shaders_root: PathBuf,
    modules: HashMap<(String, u64), Arc<wgpu::ShaderModule>>,
    bind_group_layouts: HashMap<BindGroupLayoutKey, Arc<wgpu::BindGroupLayout>>,
    pipeline_layouts: HashMap<PipelineLayoutKey, Arc<wgpu::PipelineLayout>>,
    compute_pipelines:
        HashMap<(String, u64, String, PipelineLayoutKey), Arc<wgpu::ComputePipeline>>,
    module_compilations: u64,
    module_cache_hits: u64,
    pipeline_compilations: u64,
    pipeline_cache_hits: u64,
}

impl ShaderCache {
    /// Create a shader cache resolving `//!include` directives relative to `shaders_root`.
    #[must_use]
    pub fn new(shaders_root: impl Into<PathBuf>) -> Self {
        Self {
            shaders_root: shaders_root.into(),
            modules: HashMap::new(),
            bind_group_layouts: HashMap::new(),
            pipeline_layouts: HashMap::new(),
            compute_pipelines: HashMap::new(),
            module_compilations: 0,
            module_cache_hits: 0,
            pipeline_compilations: 0,
            pipeline_cache_hits: 0,
        }
    }

    #[must_use]
    pub fn shaders_root(&self) -> &std::path::Path {
        &self.shaders_root
    }

    #[must_use]
    pub fn module_compilations(&self) -> u64 {
        self.module_compilations
    }

    #[must_use]
    pub fn module_cache_hits(&self) -> u64 {
        self.module_cache_hits
    }

    #[must_use]
    pub fn pipeline_compilations(&self) -> u64 {
        self.pipeline_compilations
    }

    #[must_use]
    pub fn pipeline_cache_hits(&self) -> u64 {
        self.pipeline_cache_hits
    }

    /// Clear all cached GPU shader modules and pipelines (for device-loss recovery).
    pub fn clear(&mut self) {
        self.modules.clear();
        self.bind_group_layouts.clear();
        self.pipeline_layouts.clear();
        self.compute_pipelines.clear();
    }

    /// Preprocess `rel_path`, validate via naga, and return `(content_hash, module)`.
    pub fn get_or_compile_module(
        &mut self,
        device: &wgpu::Device,
        rel_path: &str,
    ) -> Result<(u64, Arc<wgpu::ShaderModule>), GpuError> {
        let full_path = self.shaders_root.join(rel_path);
        let expanded = shader_lib::preprocess(&self.shaders_root, &full_path)?;
        let hash = fnv1a_64(expanded.as_bytes());
        let key = (rel_path.to_owned(), hash);
        if let Some(module) = self.modules.get(&key) {
            self.module_cache_hits += 1;
            return Ok((hash, Arc::clone(module)));
        }

        // Validate through naga before handing to wgpu so invalid shaders become GpuError, never panics.
        let _validated = shader_lib::validate(&full_path, &expanded)?;
        let module = Arc::new(device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(rel_path),
            source: wgpu::ShaderSource::Wgsl(expanded.into()),
        }));
        self.module_compilations += 1;
        self.modules.insert(key, Arc::clone(&module));
        Ok((hash, module))
    }

    /// Get or create a cached [`wgpu::BindGroupLayout`] for a single bind group.
    pub fn get_or_create_bind_group_layout(
        &mut self,
        device: &wgpu::Device,
        key: &BindGroupLayoutKey,
    ) -> Arc<wgpu::BindGroupLayout> {
        if let Some(existing) = self.bind_group_layouts.get(key) {
            return Arc::clone(existing);
        }
        let entries: Vec<wgpu::BindGroupLayoutEntry> = key
            .iter()
            .map(|e| wgpu::BindGroupLayoutEntry {
                binding: e.binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: match e.kind {
                    BindingKind::SampledTexture2d => wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    BindingKind::SampledTexture3d => wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    BindingKind::StorageWriteRgba32f => wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba32Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    BindingKind::StorageWriteRgba8Unorm => wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    BindingKind::StorageWriteRgba16Float => wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba16Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    BindingKind::UniformBuffer => wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    BindingKind::StorageReadBuffer => wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                },
                count: None,
            })
            .collect();
        let layout = Arc::new(device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("umbra-compute-bgl"),
            entries: &entries,
        }));
        self.bind_group_layouts.insert(key.clone(), Arc::clone(&layout));
        layout
    }

    /// Get or create a cached compute pipeline and its bind group layouts.
    pub fn get_or_create_compute_pipeline(
        &mut self,
        device: &wgpu::Device,
        rel_path: &str,
        entry_point: &str,
        layout_key: &PipelineLayoutKey,
    ) -> Result<(Arc<wgpu::ComputePipeline>, Vec<Arc<wgpu::BindGroupLayout>>), GpuError> {
        let (hash, module) = self.get_or_compile_module(device, rel_path)?;
        let bg_layouts: Vec<Arc<wgpu::BindGroupLayout>> =
            layout_key.iter().map(|gk| self.get_or_create_bind_group_layout(device, gk)).collect();

        let p_key = (rel_path.to_owned(), hash, entry_point.to_owned(), layout_key.clone());
        if let Some(pipeline) = self.compute_pipelines.get(&p_key) {
            self.pipeline_cache_hits += 1;
            return Ok((Arc::clone(pipeline), bg_layouts));
        }

        let pipeline_layout = if let Some(pl) = self.pipeline_layouts.get(layout_key) {
            Arc::clone(pl)
        } else {
            let refs: Vec<Option<&wgpu::BindGroupLayout>> =
                bg_layouts.iter().map(|l| Some(l.as_ref())).collect();
            let pl = Arc::new(device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("umbra-compute-pl"),
                bind_group_layouts: &refs,
                immediate_size: 0,
            }));
            self.pipeline_layouts.insert(layout_key.clone(), Arc::clone(&pl));
            pl
        };

        let pipeline = Arc::new(device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(rel_path),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry_point),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        }));
        self.pipeline_compilations += 1;
        self.compute_pipelines.insert(p_key, Arc::clone(&pipeline));
        Ok((pipeline, bg_layouts))
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = OFFSET;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}
