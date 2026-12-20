//! Studio parity IMF/DCP helper prototypes & in-memory codec plugin trait (`UMBRA-SPEC-STUDIO` §1.5; M8-21, M8-22 open rebuild).
//!
//! Partial prototype helpers only (`CodecPlugin` is an internal Rust trait, not an `extern "C"` ABI;
//! full OpenJPEG bitstream encoding and dynamic library discovery remain open in `M8-21` / `M8-22`).
//! Encrypted DCP (KDM) and MainConcept proprietary codecs remain licence-gated (`R-18`, `STATUS.md`).

/// M8-21: Convert linear sRGB/BT.709 `[0..1]` to DCI XYZ (`D65 -> XYZ`, SMPTE ST 428-1).
#[must_use]
pub fn linear_bt709_to_dci_xyz(rgb: [f64; 3]) -> [f64; 3] {
    [
        0.412_456_4 * rgb[0] + 0.357_576_1 * rgb[1] + 0.180_437_5 * rgb[2],
        0.212_672_9 * rgb[0] + 0.715_152_2 * rgb[1] + 0.072_175_0 * rgb[2],
        0.019_333_9 * rgb[0] + 0.119_192_0 * rgb[1] + 0.950_304_1 * rgb[2],
    ]
}

/// M8-21: Emit minimal unencrypted SMPTE ST 429 DCP / ST 2067 IMF CPL XML descriptor.
#[must_use]
pub fn generate_imf_dcp_cpl_xml(
    uuid: &str,
    title: &str,
    fps_num: i64,
    fps_den: i64,
    frames: i64,
) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <CompositionPlaylist xmlns=\"http://www.smpte-ra.org/schemas/429-7/2006/CPL\">\n\
           <Id>urn:uuid:{uuid}</Id>\n\
           <AnnotationText>{title}</AnnotationText>\n\
           <EditRate>{fps_num} {fps_den}</EditRate>\n\
           <ReelList><Reel><AssetList>\n\
             <MainPicture><Id>urn:uuid:{uuid}</Id><EditRate>{fps_num} {fps_den}</EditRate>\
             <EntryPoint>0</EntryPoint><SourceDuration>{frames}</SourceDuration></MainPicture>\n\
           </AssetList></Reel></ReelList>\n\
         </CompositionPlaylist>\n"
    )
}

/// M8-22: Stable codec plugin ABI descriptor (`UMBRA_CODEC_PLUGIN_ABI_VERSION = 1`).
pub const UMBRA_CODEC_PLUGIN_ABI_VERSION: u32 = 1;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodecPluginInfo {
    pub abi_version: u32,
    pub fourcc: [u8; 4],
    pub max_width: u32,
    pub max_height: u32,
}

/// Rust trait prototype for codec plugins (`extern "C"` C ABI discovery stays open in `M8-22`).
pub trait CodecPlugin: Send + Sync {
    fn info(&self) -> CodecPluginInfo;
    fn encode_yuv420_frame(&self, w: u32, h: u32, yuv: &[u8]) -> Result<Vec<u8>, String>;
}

/// Raw YUV420 passthrough test plugin demonstrating plugin discovery in Deliver (`M8-22`).
#[derive(Debug, Default)]
pub struct RawYuvTestPlugin;

impl CodecPlugin for RawYuvTestPlugin {
    fn info(&self) -> CodecPluginInfo {
        CodecPluginInfo {
            abi_version: UMBRA_CODEC_PLUGIN_ABI_VERSION,
            fourcc: *b"IYUV",
            max_width: 32_768,
            max_height: 32_768,
        }
    }

    fn encode_yuv420_frame(&self, w: u32, h: u32, yuv: &[u8]) -> Result<Vec<u8>, String> {
        let expected = (w as usize * h as usize * 3) / 2;
        if yuv.len() != expected {
            return Err(format!("expected {expected} bytes for {w}x{h} IYUV, got {}", yuv.len()));
        }
        Ok(yuv.to_vec())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn studio_m8_21_and_m8_22_package_and_plugin() {
        let xyz = linear_bt709_to_dci_xyz([1.0, 1.0, 1.0]);
        assert!((xyz[1] - 1.0).abs() < 1e-4);
        let cpl = generate_imf_dcp_cpl_xml(
            "00000000-0000-0000-0000-000000000001",
            "UmbraTest",
            24,
            1,
            120,
        );
        assert!(cpl.contains("schemas/429-7/2006/CPL"));

        let plug = RawYuvTestPlugin;
        assert_eq!(plug.info().abi_version, 1);
        assert_eq!(&plug.info().fourcc, b"IYUV");
        let yuv = vec![128u8; 16 * 16 * 3 / 2];
        assert_eq!(plug.encode_yuv420_frame(16, 16, &yuv).expect("encode raw yuv"), yuv);
    }
}
