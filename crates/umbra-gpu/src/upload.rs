//! Staging buffer upload for decoded CPU video/image planes (`ARCH §9.1`, `EMAD §7.3`).
//!
//! Writes rows directly into a mapped `wgpu::Buffer` with `COPY_BYTES_PER_ROW_ALIGNMENT` (256)
//! row pitch, acquires the destination plane texture from [`TexturePool`], and schedules
//! `copy_buffer_to_texture` onto [`RenderGraph`] so upload + colour conversion share one submit.

use crate::device::GpuDevice;
use crate::error::GpuError;
use crate::graph::{BufferToTextureUpload, RenderGraph};
use crate::pool::{TextureHandle, TextureKey, TexturePool};

/// Required row pitch alignment in bytes (`wgpu::COPY_BYTES_PER_ROW_ALIGNMENT = 256`).
pub const STAGING_ROW_ALIGN: usize = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;

/// Align `row_bytes` up to `256` bytes.
#[must_use]
pub const fn aligned_row_bytes(row_bytes: usize) -> usize {
    row_bytes.div_ceil(STAGING_ROW_ALIGN) * STAGING_ROW_ALIGN
}

/// How source bytes map into the destination texture's texel layout inside the mapped staging buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanePacking {
    /// Direct row copy (each row has `src_row_bytes` copied into a 256-aligned staging stride).
    Direct { src_row_bytes: usize },
    /// Packed `rgb24` -> `Rgba8Unorm` expansion directly inside the mapped staging slice.
    ExpandRgb8ToRgba8 { src_row_bytes: usize },
    /// Packed `rgb48le` -> `Rgba16Unorm` expansion directly inside the mapped staging slice.
    ExpandRgb16ToRgba16 { src_row_bytes: usize },
}

/// Parameters for staging a single decoded plane upload onto the frame's [`RenderGraph`].
#[derive(Debug, Clone, Copy)]
pub struct PlaneUploadSpec<'a> {
    pub width: u32,
    pub height: u32,
    pub format: wgpu::TextureFormat,
    pub packing: PlanePacking,
    pub src_data: &'a [u8],
    pub label: &'a str,
}

/// Stage a single decoded plane into a 256-aligned mapped buffer and enqueue `copy_buffer_to_texture`.
pub fn stage_plane_upload(
    gpu: &GpuDevice,
    pool: &mut TexturePool,
    graph: &mut RenderGraph,
    spec: PlaneUploadSpec<'_>,
) -> Result<TextureHandle, GpuError> {
    let PlaneUploadSpec { width, height, format, packing, src_data, label } = spec;
    if width == 0 || height == 0 {
        return Err(GpuError::InvalidGraph(format!(
            "plane '{label}' has zero dimension {width}x{height}"
        )));
    }
    let needs_norm16 = matches!(
        format,
        wgpu::TextureFormat::R16Unorm
            | wgpu::TextureFormat::Rg16Unorm
            | wgpu::TextureFormat::Rgba16Unorm
    );
    if needs_norm16 && !gpu.enabled_features().contains(wgpu::Features::TEXTURE_FORMAT_16BIT_NORM) {
        return Err(GpuError::InvalidGraph(format!(
            "plane '{label}' requires TEXTURE_FORMAT_16BIT_NORM on adapter '{}'",
            gpu.info().name
        )));
    }

    let bpp = format.block_copy_size(None).ok_or_else(|| {
        GpuError::InvalidGraph(format!("unsupported staging texture format {format:?}"))
    })? as usize;
    let dst_unpadded = (width as usize) * bpp;
    let dst_pitch = aligned_row_bytes(dst_unpadded);
    let h = height as usize;

    let src_row_bytes = match packing {
        PlanePacking::Direct { src_row_bytes }
        | PlanePacking::ExpandRgb8ToRgba8 { src_row_bytes }
        | PlanePacking::ExpandRgb16ToRgba16 { src_row_bytes } => src_row_bytes,
    };
    let min_src_needed = match packing {
        PlanePacking::Direct { .. } => (width as usize) * bpp,
        PlanePacking::ExpandRgb8ToRgba8 { .. } => (width as usize) * 3,
        PlanePacking::ExpandRgb16ToRgba16 { .. } => (width as usize) * 6,
    };
    if src_row_bytes < min_src_needed || src_data.len() < src_row_bytes * h {
        return Err(GpuError::InvalidGraph(format!(
            "plane '{label}' buffer truncated: need {} bytes ({} rows * {src_row_bytes}), have {}",
            src_row_bytes * h,
            h,
            src_data.len()
        )));
    }

    let handle = pool.acquire(gpu, TextureKey::plane(width, height, format), label)?;
    let staging_bytes = (dst_pitch * h) as u64;
    let buffer = gpu.alloc_buffer(
        crate::memory::MemPool::Staging,
        &wgpu::BufferDescriptor {
            label: Some("umbra-plane-staging"),
            size: staging_bytes,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        },
    );

    {
        let mut mapped = buffer.slice(..).get_mapped_range_mut().map_err(|e| {
            GpuError::InvalidGraph(format!("failed to map staging buffer '{label}': {e}"))
        })?;
        let mut expanded_row = match packing {
            PlanePacking::Direct { .. } => Vec::new(),
            PlanePacking::ExpandRgb8ToRgba8 { .. } | PlanePacking::ExpandRgb16ToRgba16 { .. } => {
                vec![0_u8; dst_unpadded]
            }
        };
        for y in 0..h {
            let src_row = &src_data[y * src_row_bytes..y * src_row_bytes + min_src_needed];
            let mut dst_row = mapped.slice(y * dst_pitch..y * dst_pitch + dst_unpadded);
            match packing {
                PlanePacking::Direct { .. } => {
                    dst_row.copy_from_slice(src_row);
                }
                PlanePacking::ExpandRgb8ToRgba8 { .. } => {
                    for x in 0..width as usize {
                        let s = x * 3;
                        let d = x * 4;
                        expanded_row[d] = src_row[s];
                        expanded_row[d + 1] = src_row[s + 1];
                        expanded_row[d + 2] = src_row[s + 2];
                        expanded_row[d + 3] = 255;
                    }
                    dst_row.copy_from_slice(&expanded_row);
                }
                PlanePacking::ExpandRgb16ToRgba16 { .. } => {
                    for x in 0..width as usize {
                        let s = x * 6;
                        let d = x * 8;
                        expanded_row[d..d + 6].copy_from_slice(&src_row[s..s + 6]);
                        expanded_row[d + 6] = 0xFF;
                        expanded_row[d + 7] = 0xFF;
                    }
                    dst_row.copy_from_slice(&expanded_row);
                }
            }
        }
    }
    buffer.unmap();

    let pitch_u32 = u32::try_from(dst_pitch)
        .map_err(|_| GpuError::InvalidGraph("staging pitch overflow".to_owned()))?;
    graph.add_texture_upload(BufferToTextureUpload {
        buffer,
        bytes_per_row: pitch_u32,
        rows_per_image: height,
        dst: handle,
        width,
        height,
    });
    Ok(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_pitch_is_always_multiple_of_256() {
        assert_eq!(aligned_row_bytes(1), 256);
        assert_eq!(aligned_row_bytes(256), 256);
        assert_eq!(aligned_row_bytes(257), 512);
        assert_eq!(aligned_row_bytes(1920 * 2), 3840);
    }
}
