# UMBRA-SPEC-STUDIO — DaVinci Resolve Studio Feature Parity

| Field | Value |
|---|---|
| Document ID | UMBRA-SPEC-STUDIO |
| Version | 1.0 |
| Date | 2026-12-11 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative scope. Every feature that Blackmagic marks "Studio Version Only" in [RM18] or [NF20] is in Umbra's scope, implemented in M8 (classical image, audio and delivery features) and M9 (neural features). |
| Extends | UMBRA-ARCH-001, UMBRA-SPEC-COLOR, UMBRA-SPEC-EMAD |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

The list below was extracted from the pinned manuals: every occurrence of "Studio Version Only"
(RM18, about 100 markers) and of the Studio markers in the Resolve 20 New Features Guide (NF20).
Page numbers are the printed pages of those documents (`docs/reference/MANIFEST.toml`). "Licence
gate" marks features that depend on a third party's proprietary technology: they are implemented only
if the Licensor obtains that licence, and until then they are listed in `docs/STATUS.md` as
"licence-gated", never faked.

Neural features (marked **NE**, the DaVinci Neural Engine equivalent) run on the Umbra Neural Engine
(section 3, ADR-0008): ONNX models executed on the GPU of any vendor. Model weights are downloaded at
first use into the user data folder, pinned by SHA-256, and never committed. A model is allowed only
when **both its code and its weights** carry a licence that permits commercial redistribution
(verified and recorded in `docs/REFERENCES.md` when the task starts).

---

## 1. Feature matrix

### 1.1 Platform, viewers, project

| Feature | Source | Umbra implementation | Task |
|---|---|---|---|
| Video clean feed to a second display | RM18 p.56 | Full-screen borderless output window on any monitor, display transform applied, no UI; also via the Remote Monitor stream | M8-01 |
| HDR mastering, HDR viewer output, HDR grading tools | RM18 p.236, p.245 | HDR palette (SPEC_COLOR 7.3), PQ/HLG output spaces, HDR10 metadata (ST 2086, MaxCLL/MaxFALL), HDR display on capable Windows monitors via a scRGB/HDR10 swapchain | M4-02, M4-08, M8-02 |
| HDR light level reports | NF20 p.79 | MaxCLL/MaxFALL and per-frame light level analysis over a range, exported as CSV/XML | M8-02 |
| Dolby Vision analysis and trims | (Studio tier) | **Licence gate** (Dolby Vision licence and SDK) | gated |
| Super Scale high-quality upscaling (2x, 3x, 4x) | RM18 p.276 | NE: super-resolution model, tiled inference | M9-04 |
| Speed Warp retiming | (Studio tier, Retime and Scaling palette) | NE: frame interpolation model for slow motion, alongside classical Optical Flow (M5-04) | M9-04 |
| External scripting (local, network) | RM18 p.102 | Lua/Rhai scripting (EMAD 12.5) plus a local JSON-RPC socket API, network mode opt-in with token | M7-17, M8-03 |
| Workflow integration plugins | RM18 p.4173 | Plugin API over the scripting interface (panels written in Rhai/Lua with UI bindings) | M8-03 |
| Remote grading monitor (DaVinci Remote Monitor) | RM18 p.4165 | Encoded low-latency viewer stream (hardware H.264/HEVC) over the network to a second Umbra or a browser client | M8-04 |
| Multiple GPUs | (Studio tier) | Render queue jobs and scopes may run on a second adapter; interactive viewer stays on one device (wgpu has no multi-adapter frames) | M8-05 |
| Resolutions above UHD (to 32K) and frame rates above 60 | (Studio tier) | No artificial limits: timeline up to 32768 px per side (tiled processing above `max_texture_dimension_2d`, ARCHITECTURE 9.5 ME-4), rates to 120 fps | M8-05 |
| Stereoscopic 3D, side-by-side stereo decode, MV-HEVC encode | NF20 p.101 | Stereo clip pairs, SBS/TAB decode, eye-specific grades, MV-HEVC encode where the hardware encoder supports it (NVENC) | M8-06 |
| Multi-layer EXR, PSD layers, Cryptomatte | NF20 p.59, p.64 | Multi-part EXR read with layer selection, Cryptomatte ID matte extraction (Cryptomatte spec, BSD-3) | M8-07 |
| Collaboration (multi-user projects) | (Studio tier) | Post-v1 (needs a server component; ADR when started) | post-v1 |

### 1.2 Media and Edit

| Feature | Source | Umbra implementation | Task |
|---|---|---|---|
| Audio classification of clips | RM18 p.405 | NE: audio tagging model (dialogue, music, effects, ambience), keywords in metadata | M9-07 |
| Face detection for people keywords | RM18 p.407 | NE: face detection + embedding clustering, user names clusters | M9-08 |
| Scene cut detection (timeline and media page) | RM18 p.445, p.521 | Classical histogram/edge difference detector with adaptive threshold (M8-08), NE shot boundary model as quality mode (M9-09) | M8-08, M9-09 |
| Create subtitles from audio | RM18 p.533, p.1033 | NE: speech recognition with word timestamps, subtitle segmentation rules (max chars, lines, duration) | M9-01 |
| Audio transcription and text-based editing | RM18 p.543, p.685 | Transcript panel: select text to set In/Out, delete text to ripple-delete, search | M9-02 |
| Smart Reframe | RM18 p.568, p.754 | NE: saliency/object tracking, smoothed reframing path to a target aspect | M9-10 |
| DCP/IMF CPL to timeline | RM18 p.647 | IMF/DCP CPL XML parser to timeline (SMPTE ST 2067, ST 429) | M8-09 |
| AI IntelliScript (timeline from a script) | NF20 p.24 | Transcript-to-script alignment (text alignment over transcripts of all takes), builds the assembly | M9-11 |
| AI Animated Subtitles | NF20 p.28 | Word-timed subtitle styles animated from transcript word timestamps | M9-12 |
| Beat detection for music | NF20 p.29 | Classical onset strength + dynamic-programming beat tracker (Ellis 2007), beat markers | M8-10 |
| AI IntelliCut (silence removal, dialogue checkerboard) | NF20 p.90 | Voice activity detection + speaker diarisation, generated edits as commands | M9-13 |
| AI Multicam SmartSwitch / speaker-based switching | NF20 (Edit) | Speaker diarisation + face/active speaker detection to pick angles | M9-13 |

### 1.3 Color page and Resolve FX

| Feature | Source | Umbra implementation | Task |
|---|---|---|---|
| Motion Effects palette: temporal and spatial noise reduction, motion blur | RM18 p.3263, p.3369 | Motion-compensated temporal NR (optical flow from M5-04), spatial NR (non-local means / wavelet), motion blur from flow vectors | M8-11 |
| Lens distortion correction (edit sizing) | RM18 p.3352 | Brown-Conrady radial/tangential model, analyse straight lines | M8-12 |
| Magic Mask (v1, v2) | RM18 p.3051, NF20 p.68 | NE: promptable segmentation with temporal propagation, refinement controls, mask as key input | M9-03 |
| Lens Blur | RM18 p.3384 | Physically based bokeh blur (shares Stage `dof_bokeh.wgsl`) | M8-13 |
| Color Compressor, Color Stabilizer, Contrast Pop, Dehaze, False Color, Gamut Mapping, Color Palette | RM18 p.3390 to p.3404 | GPU Resolve FX implementations from the manual's control descriptions | M8-13 |
| DCTL (DaVinci Color Transform Language) | RM18 p.3395 | DCTL source translated to WGSL (subset parser: `transform` and `transition` kernels, built-in functions mapped), plus native WGSL user FX | M8-14 |
| Alpha Matte Shrink and Grow | RM18 p.3412 | Morphological operations on keys | M8-13 |
| Aperture Diffraction, Halation, Lens Flare, Lens Reflections | RM18 p.3420 to p.3429 | GPU light effects (FFT-based diffraction from aperture shape, halation as red-shifted bloom) | M8-15 |
| Beauty, Face Refinement | RM18 p.3434, p.3444 | NE: face landmarks + skin segmentation, frequency-separation retouch | M9-08 |
| Depth Map (v1, v2), Relight | RM18 p.3440, p.3449, NF20 p.81 | NE: monocular depth; Relight uses depth-derived normals with virtual lights | M9-05 |
| Automatic Dirt Removal, Dust Buster, Dead Pixel Fixer, Chromatic Aberration Removal, Deband, Deflicker, Frame Replacer, Patch Replacer | RM18 p.3458 to p.3477 | Classical restoration filters (temporal median with flow, CA radial alignment, debanding with dithered smoothing) | M8-16 |
| Noise Reduction (Resolve FX) | RM18 p.3469 | Same engine as M8-11 | M8-11 |
| Object Removal | RM18 p.3474 | Clean-plate temporal fill (flow) plus NE inpainting for unseen areas | M9-06 |
| Sharpen, Sharpen Edges, Soften and Sharpen | RM18 p.3480, p.3481 | GPU filters | M8-13 |
| Abstraction, Pencil Sketch, Stylize, Tilt-Shift Blur, Watercolor | RM18 p.3484 to p.3502 | GPU stylisation filters | M8-15 |
| Motion Blur, Motion Trails, Smear | RM18 p.3504, p.3506 | Flow-based effects | M8-11 |
| Analog Damage, Detail Recovery, Film Grain, Texture Pop | RM18 p.3508 to p.3517 | GPU filters (film grain shares `film_grain.wgsl`) | M8-15 |
| Camera Shake, Match Move, Surface Tracker | RM18 p.3521, p.3522, p.3530 | Planar/mesh tracking (M5-04 extended to a deformable mesh tracker) | M8-17 |
| Lens Distortion, Warper (Resolve FX) | RM18 p.3561, p.3563, NF20 p.82 | Mesh warp with pins (shares rigging deform code, M7-02) | M8-12 |
| Vector warping toolset for patching, Fusion VR 180 | NF20 p.62, p.63 | Stage page: warp patch tool; VR 180 equirectangular viewer and reframing | M8-18 |

### 1.4 Audio (Fairlight equivalents)

| Feature | Source | Umbra implementation | Task |
|---|---|---|---|
| Voice Isolation, Dialogue Leveler | RM18 p.575, p.3587 | NE: speech/music source separation; leveler = VAD-gated loudness rider | M9-14 |
| Immersive formats, surround buses beyond 7.1, 22.2, SMPTE ST 2098 layouts | RM18 p.3627, p.3856 | Channel-based buses to 22.2 and 9.1.6; panning by VBAP | M8-19 |
| Dolby Atmos renderer and ADM export, Auro-3D | RM18 p.3856 | **Licence gate** (Dolby, Auro Technologies). Channel-based immersive mixing (M8-19) and ADM BWF metadata writing per ITU-R BS.2076 are allowed; the proprietary renderers are not. | gated |
| B-chain monitoring | RM18 p.3861 | Monitor path with room EQ and speaker delays | M8-19 |
| AI Voice Convert | NF20 p.4 | NE, only with consented voice models shipped by the Licensor; no cloning of third-party voices | M9-15 |
| AI Dialogue Matcher, AI Music Editor, AI Audio Assistant | NF20 p.25, p.26, p.97 | Dialogue matcher: EQ and reverb matching by spectral envelope analysis; music editor: beat-aware retiming of music to a duration (M8-10 beats + segment graph); audio assistant: rule-based mix suggestions from loudness and classification | M8-20, M9-07 |

### 1.5 Deliver

| Feature | Source | Umbra implementation | Task |
|---|---|---|---|
| Native IMF encode and decode | RM18 p.4036, p.4066 | IMF App 2E (JPEG 2000 in MXF, SMPTE ST 2067-21) | M8-21 |
| Native unencrypted DCP encode and decode | RM18 p.4068 | JPEG 2000 DCI profiles, XYZ conversion, SMPTE ST 429 packaging | M8-21 |
| Encrypted DCP (EasyDCP) | RM18 p.4076 | **Licence gate** (KDM key management requires certified tooling) | gated |
| Codec plugins (MainConcept) | RM18 p.4175 | Codec plugin interface only; no proprietary encoder shipped | M8-22 |
| GPU-accelerated 10-bit and 4:2:2 H.264/HEVC encode and decode | NF20 p.102 | Hardware codec matrix (EMAD 7.6) on all three vendors where the engine supports it; zero-copy (ADR-0007) | M2-11, M2-12 |
| ProRes encode on Windows and Linux | NF20 p.101 | All six ProRes profiles (EMAD 6.3) | M2-07 |

## 2. Out of scope or licence-gated summary

Dolby Vision, Dolby Atmos renderer, Auro-3D renderer, encrypted DCP, MainConcept, Blackmagic RAW,
RED R3D and ARRIRAW SDK decoding are licence-gated: Umbra implements every open part around them
(metadata, channel layouts, plugin interfaces) and states clearly in the UI that the proprietary part
is not available.

## 3. Umbra Neural Engine (ADR-0008)

* Runtime: ONNX models on the GPU of any vendor. Default execution: ONNX Runtime with the DirectML
  execution provider on Windows (NVIDIA, AMD and Intel), CPU provider as the reference oracle; optional
  vendor providers (TensorRT for NVIDIA, OpenVINO for Intel, MIGraphX for AMD) when installed. The
  spike task M9-00 also measures Burn with its wgpu backend (shares Umbra's device and textures, zero
  copy) and the ADR records the choice.
* Tiling: image models run on tiles with overlap and feathered blending so memory stays within the
  budget (ARCHITECTURE 9.5) at any resolution.
* Determinism: results are cached per clip and parameters (analysis caches on disk); the GPU result
  is compared with the CPU provider on fixed inputs (tolerance per model, recorded in the task).
* Model candidates (licences to be re-verified at task start, weights included): speech recognition
  Whisper (MIT); segmentation Segment Anything 2 (Apache-2.0); monocular depth Depth Anything V2
  Small (Apache-2.0; the larger variants are non-commercial and not allowed); frame interpolation
  RIFE (MIT); super resolution Real-ESRGAN (BSD-3-Clause); source separation Demucs (MIT); voice
  activity Silero VAD (MIT); face detection YuNet (MIT); inpainting LaMa (Apache-2.0); shot boundary
  TransNetV2 (MIT); audio tagging PANNs (MIT).

## 4. Verification

Each feature task defines its acceptance test in `TASKS.md` (M8, M9). Common gates:

| Gate | Check |
|---|---|
| VG-STU-001 | Every row of section 1 maps to a task or to "licence gate"; `tools/check_gates.py` verifies that every task id cited in `docs/` exists in `TASKS.md` |
| VG-STU-002 | Every GPU filter of M8 has a CPU reference and passes GPU vs CPU within ARCHITECTURE 11.3 on all vendors (GV-10) |
| VG-STU-003 | Every NE model: GPU provider vs CPU provider on the fixed test set within its recorded tolerance; peak memory within budget at 4K and 8K (tiled) |
| VG-STU-PAR | Side-by-side comparison against Resolve Studio 20 on the PAR clip set, recorded in the milestone report |
