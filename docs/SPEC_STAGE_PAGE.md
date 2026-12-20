# UMBRA-SPEC-STAGE — Stage Page Specification

| Field | Value |
|---|---|
| Document ID | UMBRA-SPEC-STAGE |
| Version | 1.0 |
| Date | 2026-12-10 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative spec; live implementation status is tracked only in `docs/STATUS.md` (R-20) |
| Extends | UMBRA-ARCH-001 (`docs/ARCHITECTURE.md`) |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

The Stage page is the Umbra counterpart of Resolve's Fusion page position in the pipeline
(ARCHITECTURE section 2): it produces a clip image in scene-linear Umbra Wide Gamut that the Edit
timeline then sizes, grades and composites. Unlike Fusion it is a **layer and scene** tool, not a node
compositor: a Stage clip is a 3D scene of planar layers, lights, a diffuser screen, a camera,
atmosphere, 2D rigs and Flattened 3D models, rendered through a fixed, physically motivated pipeline.

Typical productions: Javanese wayang kulit and other shadow-puppet theatre, paper cut-out animation,
multiplane camera animation in the style of classic cel animation, anime background and atmosphere
passes, motion graphics with depth.

---

## Table of contents

1. [Concepts and units](#1-concepts-and-units)
2. [Scene model and the multiplane camera](#2-scene-model-and-the-multiplane-camera)
3. [Shadow-puppet optics](#3-shadow-puppet-optics)
4. [Screen and diffuser image formation](#4-screen-and-diffuser-image-formation)
5. [Camera](#5-camera)
6. [Atmosphere](#6-atmosphere)
7. [Anime look: bloom, halation, glow](#7-anime-look-bloom-halation-glow)
8. [Keying and mattes](#8-keying-and-mattes)
9. [Flattened 3D layers](#9-flattened-3d-layers)
10. [2D rigging: mesh, bones, IK](#10-2d-rigging-mesh-bones-ik)
11. [Animation and the graph editor](#11-animation-and-the-graph-editor)
12. [Render pipeline order](#12-render-pipeline-order)
13. [Page UI and keyboard](#13-page-ui-and-keyboard)
14. [Verification](#14-verification)

---

## 1. Concepts and units

| Quantity | Unit | Convention |
|---|---|---|
| Length, position | centimetres (cm) | world space, right-handed, **+Y up**, camera looks down **-Z** |
| Angles in the UI | degrees | stored in degrees, converted to radians only inside math functions |
| Time | frames of the Stage clip's rate | curves evaluated at `frame / fps` seconds |
| Light | relative scene-linear radiance | 1.0 = diffuse white under the reference lamp at the reference distance |
| Colour | scene-linear Umbra Wide Gamut | gels and leather transmittance are linear RGB multipliers in 0..1 |
| Sensor | millimetres | default Super 35, 24.89 mm wide |

Centimetres are chosen because a shadow-puppet stage is measured in centimetres (lamp to screen
typically 100 to 300 cm, puppets 20 to 80 cm tall), so the numbers users type are the numbers they
measure on a real stage.

---

## 2. Scene model and the multiplane camera

### 2.1 Scene graph

Model: `umbra-core::scene` (`StageScene`, `SceneNode`, `SceneNodeKind`). Every node has a parent
(or none), a `Transform3` (position, rotation in degrees XYZ order, scale, anchor; each component an
`Anim` = constant or curve), visibility and lock flags.

| Kind | Purpose |
|---|---|
| `Group` | hierarchy only |
| `Layer` | a plane carrying media (image, image sequence, video clip, SVG/vector puppet) of `size_cm`, with composite mode, opacity, `casts_shadow`, `receives_light`, mattes (section 8) |
| `Light` | Point, Spot, Area (rectangle) or Directional; radius, temperature, gel, intensity, flicker (section 3) |
| `Diffuser` | the shadow screen: size, transmittance, scattering, weave, wrinkles (section 4) |
| `Camera` | physical camera (section 5), at most one active camera per scene (others selectable as views) |
| `Rig` | a 2D mesh with bones and IK (section 10), deforming one layer's media |
| `Flat3d` | an imported 3D model rendered flat into its own layer (section 9) |
| `Atmosphere` | fog / aerial perspective / god rays (section 6) |

World transforms are composed parent to child: `W = W_parent * T(position) * R(rotation) * S(scale) * T(-anchor)`.

### 2.2 Layer planes

A layer is a rectangle centred on its anchor in its local XY plane, facing +Z. Media pixels map
uniformly onto `size_cm`; if the media aspect differs from `size_cm`, the default `size_cm` is set from
media aspect at import (height 50 cm), and the user can change it (non-uniform scaling then stretches,
as in any compositor). Back faces show the mirrored front (puppets are double-sided like painted
leather) unless "Single sided" is set.

### 2.3 Multiplane camera model

Each layer is rendered by projecting its four corners with the camera's projection
`P = K * [R | t]` into screen space and resampling the layer media through the **inverse homography**
of that quad (`shaders/compositing/layer_transform.wgsl`, bicubic Catmull-Rom by default). This is
exact for planes and gives true parallax: a layer at distance `z` moves on screen by
`dx_px = f_px * dX_cm / z` for a camera translation `dX_cm`.

Layers are sorted **back to front by the camera-space depth of their centre**, ties broken by scene
order (later in the outliner is in front). Intersecting layers are not split (same as a classic
multiplane table); the outliner shows a warning icon when two layers intersect inside the frustum.

### 2.4 Multiplane helpers

* **Distance-locked scale**: optional per-layer toggle "Keep apparent size" that scales the layer by
  `z / z_ref` when its depth changes, so artists can move a layer in depth to change parallax without
  changing its framing (the multiplane-artist workflow).
* **Parallax preview**: in the Top view the camera frustum and each layer's footprint are drawn; dragging
  a layer in depth updates the scale live if the lock is on.

### 2.5 Views

Camera (render) view, Top (orthographic, looking down -Y), Side (orthographic, looking down -X), Front
(orthographic), and Quad view (`stage.toggle_quad_view`). Views other than Camera render with a cheap
preview path (no penumbra, no DOF, layers unlit) at interactive rates; the Camera view always renders
the full pipeline (section 12) at the viewer's resolution setting.

---

## 3. Shadow-puppet optics

CPU reference: `crates/umbra-stage/src/optics.rs`. All distances in cm, measured along the lamp
axis.

### 3.1 Geometry

```text
  lamp (emitter diameter D) ---- a ----> puppet layer ---- b ----> diffuser screen ---- c ----> camera
```

`a` = lamp to puppet, `b` = puppet to screen, `c` = screen to camera (camera on the audience side).
For each light and each shadow-casting layer, `a` and `b` are computed from world positions:
`a = |p_layer - p_lamp| projected on the lamp-to-screen axis`, `b = d_lamp_screen - a`. Layers behind the
lamp (`a <= 0`) or behind the screen (`b < 0`) do not cast a shadow on it (`magnification` returns
`None`).

### 3.2 Magnification

```text
M = (a + b) / a                (point or disk lamp)
M = 1                          (directional light)
```

The shadow of a layer is the layer's alpha (and colour, 3.6) projected from the lamp centre onto the
screen plane, i.e. scaled by `M` about the lamp axis intersection. Implemented as a layer transform
(projective, so tilted puppets keystone correctly) in lamp space, not in the penumbra shader.

### 3.3 Penumbra

For a disk emitter of diameter `D`:

```text
r_p = (D / 2) * b / a                       penumbra radius on the screen (cm)
```

For a directional light of angular diameter `theta` (sun-like): `r_p = b * tan(theta / 2)`.
For an area (rectangle) light `w x h`: independent radii `r_px = (w / 2) * b / a`, `r_py = (h / 2) * b / a`
(anisotropic blur aligned with the light's axes projected on the screen).

The umbra shrinks and the penumbra grows as a puppet moves from the screen toward the lamp: this is
the defining visual of shadow theatre and MUST be reproduced exactly. The shadow edge seen on the
screen is the puppet silhouette convolved with the emitter disk of radius `r_p`, then with the
diffuser's scattering `N(0, sigma_d^2)`. The GPU uses an equivalent Gaussian:

```text
sigma_eq = sqrt((r_p / 2)^2 + sigma_d^2)          (a uniform disk of radius r has per-axis variance r^2 / 4)
```

`shaders/stage/penumbra_blur.wgsl` runs a separable Gaussian with `sigma_eq` converted to pixels by
`optics::screen_cm_to_px(len_cm, screen_distance_cm, hfov, width_px)`. "Exact disk" quality mode
(final render only) replaces the Gaussian with a disk gather of radius `r_p` (Vogel spiral, 64 samples)
followed by the diffuser Gaussian; the difference to the Gaussian approximation is tested (14).

Multiple lights: each light renders its own shadow map pass and its contributions are summed on the
screen (two lamps give two overlapping shadows with different penumbrae, as on a real stage).

### 3.4 Illumination falloff

Irradiance at a screen point at distance `r` from a point/disk lamp with emitter radius `R_e`:

```text
E = I * cos^3(alpha) / (r^2 + R_e^2)         (optics::inverse_square includes R_e to avoid the singularity)
```

`alpha` is the angle between the lamp axis and the direction to the point; the `cos^3` term combines
the inverse square of the slant distance with the cosine of incidence on a plane. Spot lights multiply
by `smoothstep(cos(outer), cos(inner), cos(alpha))`. Colour temperature is converted with
`umbra-color::gamut::cct_to_xy` to a UWG linear RGB tint normalised to luminance 1; `gel_rgb`
multiplies it. The classic oil lamp (blencong) preset: 1800 K, `D` = 3 cm, flicker on.

### 3.5 Flicker and shake

Deterministic 1D fractal noise (`umbra-stage::noise`, identical to `shaders/common/noise.wgsl`, PCG
hash):

```text
gain(t)     = 1 + amount * fbm(t * frequency_hz, octaves, seed)          fbm in [-1, 1]
position(t) = base + position_jitter_cm * (fbm(t*f, o, seed+1), fbm(t*f, o, seed+2), 0)
```

Flicker modulates both intensity and lamp position, so penumbrae breathe and shadows sway slightly,
as with a real flame. Camera shake (5.3) uses the same function with its own seeds. Because the noise
is a pure function of time and seed, any frame renders identically in any order (ARCHITECTURE 11.4).

### 3.6 Coloured and perforated puppets

Wayang puppets are painted and perforated leather (or translucent rawhide). Each shadow-casting layer
contributes, per pixel of its media:

* `occ = alpha` (opacity of the leather; perforations have alpha 0 and let light through sharply),
* `T_puppet = rgb_transmittance`, derived from the media colour by the layer's "Translucency" control
  (0 = opaque black shadow, 1 = full colour transmission; default 0.35 for rawhide presets, 0 for
  card).

Layers are accumulated front-to-back from the lamp into a transmittance buffer
(`rgb = product of (1 - occ + occ * T_puppet)`, `a = 1 - product of (1 - occ)`), each already
penumbra-blurred with its own `sigma_eq`. This buffer is the input of section 4.

---

## 4. Screen and diffuser image formation

Shader `shaders/stage/shadow_screen.wgsl`; model `Diffuser`.

```text
L_out(x) = E_lamp(x) * T_screen * weave(x) * transmittance_buffer(x) + L_front(x)
```

| Term | Definition | Default |
|---|---|---|
| `E_lamp(x)` | sum over lights of 3.4, with flicker gain | |
| `T_screen` | diffuser transmittance (linear) | 0.55 (cotton cloth) |
| `weave(x)` | `1 - weave_strength * (0.5 + 0.5 * sin(2 pi u / pitch) * sin(2 pi v / pitch))` modulated by value noise to break regularity; `pitch = weave_pitch_mm` | strength 0.04, pitch 0.6 mm |
| `sigma_d` | scattering of the cloth (feeds 3.3) | 0.3 cm |
| `sss_tint` | tint of light scattered through the cloth | (1.0, 0.97, 0.92) |
| `wrinkle_cm` | low-frequency displacement of the screen surface (fbm), which slightly warps the shadow and adds shading `1 - 0.5 * slope` | 0 |
| `L_front(x)` | optional front light on the audience side (puppeteer side spill), scene-linear | 0 |

The camera sees the screen as a planar layer (`size_cm` of the diffuser) in the scene; it can be
framed, rotated and defocused like any layer, and other layers (foreground props, the puppeteer's
hands) can be placed in front of it between screen and camera.

"Shadow side" view: an option renders the puppeteer's side (lamp side) instead: then the puppets are
seen directly lit by the lamp (front-lit), and the screen shows the reverse of the shadow.

---

## 5. Camera

### 5.1 Model

Model `Camera`. Pinhole projection with focal length `f` (mm), sensor width `W_s` (mm, default
24.89), horizontal field of view `hfov = 2 atan(W_s / (2 f))` (`lens::hfov`). Pixel aspect 1. Film
offset (shift X/Y in mm) for architectural framing. Near/far planes 1 cm / 100 000 cm.

### 5.2 Depth of field

Thin-lens circle of confusion diameter on the sensor (`lens::coc_mm`):

```text
A = f / N                                (aperture diameter, N = f-stop)
c = | A * f * (s - z) | / ( z * (s - f) )      s = focus distance, z = object distance (both mm)
c_px = c / W_s * width_px                (lens::coc_px)
```

Planar layers have constant `z`, so CoC is computed per layer on the CPU and passed as a uniform;
Flattened 3D layers and tilted planes write a per-pixel CoC into a separate CoC texture. The gather
pass `shaders/stage/dof_bokeh.wgsl` samples a golden-angle (Vogel) disc of radius `c_px / 2` with
`N_s = clamp(round(c_px^2 / 4), 16, 128)` samples, weights by sample alpha to avoid dark halos, and
supports an anamorphic squeeze (default 1.0) and cat's-eye vignetting toward the frame edges (strength
0 by default). Layers are blurred independently before compositing (correct for planar multiplane
scenes, which have no partial occlusion inside a layer).

### 5.3 Camera shake

Position amplitude (cm), rotation amplitude (degrees) and frequency (Hz), from 3.5 noise with seeds
`seed`, `seed + 1`, `seed + 2`. Shake is applied after the animated camera transform, so animators keep
clean curves.

### 5.4 Motion blur

Shutter angle (default 180 degrees) and samples (default 8, final render 16). Each layer's homography
is evaluated at `samples` sub-frame times inside the shutter interval and the resampled images are
averaged (exact for planar layers, no velocity buffer artifacts). Disabled in preview by default.

---

## 6. Atmosphere

### 6.1 Height fog and aerial perspective

CPU reference `crates/umbra-stage/src/atmosphere.rs`, shader `shaders/stage/atmosphere_fog.wgsl`.

```text
density      rho(y) = rho0 * exp(-k * (y - y0))
optical depth along a view ray from the camera (height y_c) with unit direction v over distance d:
  tau = rho0 * exp(-k (y_c - y0)) * (1 - exp(-k v_y d)) / (k v_y)        v_y != 0
  tau = rho0 * exp(-k (y_c - y0)) * d                                    v_y == 0
transmittance T = exp(-tau)
L = L_layer * T + (1 - T) * (L_ambient + L_sun * HG(cos_theta, g))
HG(cos, g) = (1 - g^2) / (4 pi (1 + g^2 - 2 g cos)^(3/2))                Henyey-Greenstein phase
```

`d` per pixel comes from the plane equation of the layer being shaded (CPU passes the plane in camera
space); the sky / background (no layer) uses the far distance. Controls: density `rho0` (per cm),
height falloff `k`, base height `y0`, fog colour (ambient in-scatter), sun direction and colour,
anisotropy `g` (-0.9..0.9, default 0.6 forward scattering). This is the "aerial perspective" that
makes distant multiplane layers lighter and bluer, a staple of anime backgrounds.

### 6.2 God rays

Shader `shaders/stage/god_rays.wgsl`: screen-space radial blur toward the light's projected position
(Mitchell, GPU Gems 3, ch. 13) over a mask = bright, unoccluded pixels (sky and light sources, from
the transmittance/occlusion of layers in front):

```text
L(x) = exposure * sum_{i=0}^{N-1} decay^i * weight * mask(x_i),    x_i = x - i * (x - p) * density / N
```

Defaults: N = 96 (final 128), density 0.9, weight 0.05, decay 0.97, exposure 0.3. Rays fade out when the
light leaves the frame by more than 25 % of the frame width (with smooth falloff) to avoid popping.

---

## 7. Anime look: bloom, halation, glow

### 7.1 Bloom and halation

Shader `shaders/stage/bloom.wgsl`, dual-filter pyramid on the scene-linear image:

1. `cs_prefilter`: soft-knee threshold on brightness `b = max(r, g, b)`:
   `w = clamp((b - t + k)^2 / (4k), 0, b - t) / b` (threshold `t` default 1.0, knee `k` 0.5).
2. `cs_down`: 13-tap downsample (Jimenez 2014), 6 mips by default.
3. `cs_up`: 3x3 tent upsample accumulated into the next larger mip, radius scale per level.
4. `cs_halation`: composite `scene + bloom * intensity + halation`, where halation is a red-weighted
   (`(1.0, 0.35, 0.1)` default tint) wider bloom from mips 3..5 imitating film emulsion back-scatter.

Defaults: intensity 0.15, halation 0. Bloom is energy-adding (not normalised) because it models light
scattering in the lens and film, which adds light around highlights.

### 7.2 Anime atmosphere presets

Presets combine sections 6 and 7 with grading-independent parameters: "Summer haze" (fog k small,
warm sun, bloom 0.2), "Dusk god rays", "Night lantern" (warm point lights + flicker + halation 0.3),
"Rain diffusion" (bloom 0.3, threshold 0.6, mist). Presets are RON files in `assets/stage_presets/`.

---

## 8. Keying and mattes

Shader `shaders/compositing/keyer.wgsl`; model `Matte`.

### 8.1 Chroma key

Distance in normalised Y'CbCr between pixel and key colour, with separate inner and outer tolerance
(a 3D-keyer style ellipsoid weighted 0.5 on Y, 1.0 on chroma):

```text
d = sqrt(0.25 (Y - Yk)^2 + (Cb - Cbk)^2 + (Cr - Crk)^2)
matte = smoothstep(tolerance, tolerance + softness, d)
```

### 8.2 Luma key and difference key

Luma: `matte = smoothstep(low - soft, low, Y) * (1 - smoothstep(high, high + soft, Y))`, optional
invert. Difference: `d = |rgb - clean_plate_rgb|` (max over channels), `matte = smoothstep(threshold,
threshold + softness, d)`.

### 8.3 Spill suppression and Bezier masks

Spill methods (`SpillMethod`): Average (`g' = min(g, (r + b) / 2)` for green screens, analogous for
blue), DoubleAverage (`min(g, (2r + b)/3)` variant weighting the dominant neighbour), Limit
(`g' = min(g, max(r, b))`), Projection3d (remove the component of the pixel's chroma along the key
colour's chroma direction, then restore luma). Spill amount 0..1 blends original and suppressed.

Bezier masks: closed cubic Bezier paths (points with in and out tangents) rasterised by the CPU into
a coverage texture with analytic edge anti-aliasing, feathered by a Gaussian of `feather_px`;
combination modes Add, Subtract, Intersect, Difference, in list order.

Matte finesse controls (clip black/white, shrink/grow, blur) are shared with the Color page qualifier
(SPEC_COLOR_PAGE 8.2).

### 8.4 Light wrap

Shader `shaders/compositing/light_wrap.wgsl`: background light bleeding over foreground edges.

```text
wrap = blur(bg, r) * (1 - blur(fg.a, r)) * fg.a * amount
out  = fg + wrap  (premultiplied), then composited over bg
```

Defaults: radius 12 px at 1920 width (scaled with resolution), amount 0.3.

---

## 9. Flattened 3D layers

### 9.1 Import and runtime

Models: glTF 2.0 (`.gltf`, `.glb`), FBX, VRM 0.x/1.0 (glTF extension). Import through
`cpp/model_3d` (Assimp, M7-10) into an internal mesh + skeleton; animation runtime through
ozz-animation (M7-08, M7-09): skeleton, animation clips sampled per frame, local to model space, then
the joint palette (model-space skinning matrices, max 256 joints per mesh) is copied to a GPU storage
buffer. Vertex skinning is linear blend skinning with 4 influences per vertex (VRM spring bones are
post-v1).

The model is rendered with its own camera into its own `Rgba32Float` target of `buffer_size`
(default the timeline resolution), then placed in the scene as a planar layer ("flattened"), so it
interacts with multiplane parallax, penumbra (as a silhouette caster) and DOF like any layer. The 3D
camera can be linked to the Stage camera (M7-07) so the model's internal perspective matches the
layer's position.

### 9.2 Styles

Shader `shaders/stage/flat3d_toon.wgsl`:

| Style | Shading |
|---|---|
| Toon (default) | `n.l` quantised into `toon_bands` (default 3) with band softness 0.05, rim light `pow(1 - n.v, 4)`, shadow colour per material |
| Flat | unlit base colour (cel flat fill) |
| Silhouette | solid colour, alpha only: a 3D-animated puppet casting a shadow-theatre silhouette |

Materials: base colour (glTF baseColorFactor and texture), shade colour (VRM MToon `shadeColor` when
present), emissive. The fragment stage also writes a G-buffer (view-space normal and linear depth)
for outlines and the per-pixel CoC.

### 9.3 Outline

Shader `shaders/stage/outline.wgsl`: edge strength `e = max(sobel(depth) / depth * k_d, sobel(normal) * k_n)`,
thresholded with smoothstep, width `outline_px` (default 1.5 px at 1920 wide, scaled), colour and
opacity `outline_rgba`. Depth edges use relative depth so the outline width is stable across
distances.

### 9.4 Bone overrides

`bone_overrides` lets animators add keyframed rotations on top of the sampled clip for named bones
(additive in local space), edited in the graph editor like any other curve.

---

## 10. 2D rigging: mesh, bones, IK

Model `Rig2d`; tasks M7-01 to M7-04.

### 10.1 Mesh generation

From a layer's alpha: trace the outline (marching squares at alpha 0.5), simplify (Douglas-Peucker,
tolerance 1.5 px), add interior Steiner points on a grid (spacing user controlled, default 24 px), and
triangulate with constrained Delaunay (`spade` crate, M7-01) with the outline as constraint edges.
UVs are the vertex positions in media pixels / media size.

### 10.2 Weights

Up to 4 bone influences per vertex (`weights: [(bone, weight); 4]`), normalised to sum 1. Automatic
weights: bounded biharmonic weights are out of scope for v1; the default is heat-diffusion-like
inverse distance to bone segments: `w_b = 1 / (dist(v, segment_b) + eps)^p`, `p = 4`, keep the 4
largest, normalise; then smoothed by 3 iterations of Laplacian smoothing over the mesh. A weight paint
tool (add, subtract, smooth, with brush radius and falloff) edits them.

### 10.3 Bones and forward kinematics

Bones: name, parent, rest position and angle, length, animated angle and stretch. World transform
`B_i = B_parent * T(rest_pos) * R(rest_angle + angle) * S(stretch along the bone)`. Skinning:
`v' = sum_b w_b * (B_b * B_b_rest^-1) * v` (linear blend skinning in 2D, 3x3 matrices).

### 10.4 Inverse kinematics

IK chains (`IkChain2d`): ordered bones, target (animated), bend direction, FK/IK blend (0 = FK,
1 = IK). Two-bone chains use the analytic law-of-cosines solution (bend sign from `bend_positive`);
longer chains use FABRIK (max 16 iterations, tolerance 0.01 px). The blend interpolates angles, not
positions, so the chain never collapses.

### 10.5 Puppet joints (wayang)

Shadow puppets articulate at pins (shoulder, elbow, wrist) and are driven by rods. A "Rod" helper is a
bone with a handle at its tip; the rig editor offers a "Wayang arm" template: upper arm, forearm, hand
with a 2-bone IK chain whose target is the rod tip. Joints have optional angle limits (min, max).

---

## 11. Animation and the graph editor

* Every `Anim` is a constant or a reference to a `Curve` (`umbra-core::keyframe`): cubic Bezier
  keyframes with in/out tangents, interpolation Constant, Linear, Bezier (default), auto tangents
  (Catmull-Rom style, clamped to avoid overshoot), and extrapolation Constant, Linear, Cycle,
  Cycle with offset, Oscillate.
* Evaluation solves the Bezier x(t) = time with Newton iterations (max 8) falling back to bisection
  (implemented in `keyframe.rs`, M1-03).
* Expressions (M7-17): a curve MAY carry a Rhai expression (`Curve::expression`) evaluated after the
  keyed value, which it receives as `value`, with `time`, `frame` and read-only access to other
  channels by path (`node("Puppet").rotation.z`). Expressions run in the scripting sandbox
  (ARCHITECTURE section 14) with an operation limit of 100 000 per evaluation; an error makes the
  channel fall back to its keyed value and shows the message in the Inspector.
* The graph editor (M6-08) shows selected channels' curves with value and time zoom, frame all
  (F, PAR), tangent handles, box select, numeric entry, ease presets (ease in/out, linear, hold) and
  a dope sheet mode. It is a tear-off panel (preset `stage-animator` puts it on a second monitor).
* Add keyframe: `stage.add_keyframe` (DaVinci preset Ctrl+Alt+K); toggle graph editor
  `stage.graph_editor` (Ctrl+G).

---

## 12. Render pipeline order

Per Stage clip frame (all passes `Rgba32Float`, scene-linear UWG):

1. Evaluate the scene at time `t` (all `Anim`s, flicker, shake, rigs, ozz poses) on the CPU (M6-01).
2. Render Flattened 3D layers into their own targets (9).
3. Deform rigged layers (mesh draw into the layer's target) (10).
4. For each light: render the lamp-space shadow transmittance buffer: shadow-casting layers projected
   (3.2) and penumbra-blurred per layer (3.3), accumulated front-to-back (3.6).
5. Form the screen image (4).
6. For the camera: project every visible layer including the screen (2.3), per layer apply lighting
   for `receives_light` layers, mattes (8), DOF (5.2), motion blur (5.4), atmosphere (6.1).
7. Composite back to front with each layer's composite mode and opacity (Edit composite modes,
   SPEC_EDIT_MEDIA_AUDIO_DELIVER 4.6), light wrap where enabled (8.4).
8. God rays (6.2), bloom and halation (7.1).
9. Output: the Stage clip image, handed to Edit's timeline processing (ARCHITECTURE section 2).

---

## 13. Page UI and keyboard

Default layout (`assets/workspaces/umbra-default.toml`, page `stage`): Outliner (scene tree) left,
Viewer centre (Camera view; quad view toggle), Inspector right (properties of the selection), Top view
small panel, Timeline + Graph Editor bottom, Library (puppets, presets, lights) tab next to the
Outliner. Viewer gizmos: move/rotate/scale (W/E/R, PAR Blender-like in the Blender preset), light
cone, lamp-to-screen distance ruler showing `a`, `b`, `M` and `r_p` live for the selected layer and
light (the most useful readout for shadow-theatre staging).

| Command | DaVinci preset | Blender preset |
|---|---|---|
| `stage.toggle_quad_view` | Ctrl+Alt+Q | Ctrl+Alt+Q |
| `stage.add_keyframe` | Ctrl+Alt+K | I |
| `stage.graph_editor` | Ctrl+G | (see blender.toml) |

---

## 14. Verification

| Gate | Check | Tolerance | Task |
|---|---|---|---|
| VG-STG-001 | `optics`, `lens`, `atmosphere`, `noise` unit tests (closed forms, limits, monotonicity, determinism) | analytic 1e-6 | M1 (done) |
| VG-STG-002 | CPU noise vs WGSL noise bit-identical over 10 000 samples | exact `u32` hash, f32 1e-7 | M6-01 |
| VG-STG-003 | Penumbra: render a knife-edge puppet at a = 50, b = 20, D = 4 cm; measured 10-90 % edge width on screen vs `2 * 1.2816 * sigma_eq` (Gaussian) | 2 % | M6-04 |
| VG-STG-004 | Magnification: shadow width of a 10 cm puppet vs `10 * M` | 0.5 px | M6-04 |
| VG-STG-005 | Exact disk vs Gaussian quality mode on the knife edge | 10-90 width within 5 % | M6-04 |
| VG-STG-006 | Parallax: camera dolly of 10 cm moves layers at 100 and 400 cm by `f_px * 10 / z` | 0.25 px | M6-02 |
| VG-STG-007 | Golden scenes via `umbra-app --render-test`: `wayang_two_lamps_colored_f24.png` committed in `tests/golden/`; `wayang_single_lamp`, `multiplane_dolly`, `fog_godrays`, `toon_glb` still need golden fixtures generated and compared | 8-bit exact vs blessed, GPU vs CPU max 1 | M6, M7 |
| VG-STG-008 | IK two-bone: end effector reaches reachable targets | 0.01 px | M7-03 |
| VG-STG-009 | glTF sample models (Khronos `Fox`, `CesiumMan`) animate; joint palette vs reference poses | `<= 1e-5` vs direct `ozz::SamplingJob` + `LocalToModelJob`; `<= 1e-3` relative vs uncompressed `f32` TRS matrices (reflecting `ozz::animation::AnimationBuilder` `f16` `2^-11` ULP track compression on cm chains) | M7-09 |
