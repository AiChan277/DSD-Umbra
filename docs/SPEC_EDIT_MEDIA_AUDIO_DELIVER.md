# UMBRA-SPEC-EMAD — Media, Edit, Audio and Deliver Pages, Shared UI and Customisation

| Field | Value |
|---|---|
| Document ID | UMBRA-SPEC-EMAD |
| Version | 1.0 |
| Date | 2026-12-10 |
| Owner / Licensor | Rachel (AiChan277) |
| Status | Normative spec; live implementation status is tracked only in `docs/STATUS.md` (R-20) |
| Extends | UMBRA-ARCH-001 (`docs/ARCHITECTURE.md`) |
| Parity target | DaVinci Resolve Media, Edit, Fairlight (as Audio) and Deliver pages ([RM18], [EG20], [BG20]) |
| Licence | DSD Umbra Source-Available, No-Derivatives, No-AI License v1.0 |

Citations [RM18 p.N] point to `docs/reference/MANIFEST.toml`. **PAR** marks values verified later by
the parity task named in `TASKS.md` (M3-PAR for Edit and keyboard).

---

## Table of contents

1. [Application shell and pages](#1-application-shell-and-pages)
2. [Project, time and media model](#2-project-time-and-media-model)
3. [Media page](#3-media-page)
4. [Edit page](#4-edit-page)
5. [Audio page](#5-audio-page)
6. [Deliver page](#6-deliver-page)
7. [Media I/O backend](#7-media-io-backend)
8. [Proxies and caches](#8-proxies-and-caches)
9. [Interchange](#9-interchange)
10. [Playback and A/V sync](#10-playback-and-av-sync)
11. [Text and generators](#11-text-and-generators)
12. [Customisation](#12-customisation)
13. [Verification](#13-verification)

---

## 1. Application shell and pages

### 1.1 Main window

```text
+--------------------------------------------------------------------------------------+
| Menu: File Edit Trim Timeline Clip Mark View Playback Stage Color Audio Workspace Help |
+--------------------------------------------------------------------------------------+
| Toolbar: [Umbra lamp + DSD Umbra]    Project / Timeline     [Workspace: <preset>]    |
+--------------------------------------------------------------------------------------+
| Page content: dock tree of panels for the current page (section 12.1)                 |
|                                                                                      |
+--------------------------------------------------------------------------------------+
| Project name | Media  Photo  Cut  Edit  Composite  Stage  Color  Audio  Deliver | Home Settings |
+--------------------------------------------------------------------------------------+
```

CLI entry modes (`umbra-app`):
* Default (no headless flag): opens the GUI shell (`winit` + `dear-imgui-rs` docking + multi-viewport
  tear-off on the shared `wgpu` device).
* `--gui-smoke`: scripted verification walking every page of section 1.2, measuring idle frame times, tearing
  `Scopes` off into a standalone OS viewport and re-docking it cleanly; `--offscreen` runs without
  showing the main OS window (for headless/CI automation), `--screenshot-dir <DIR>` captures each
  visited page to PNG, `--window-size WxH` sets window dimensions, `--workspace <ID>` selects a
  workspace preset, and `--theme <ID>` selects a theme. `--script <FILE>` then runs a Rhai script
  through the command dispatcher (section 12.5) and fails the smoke test on any script error.

### 1.2 Page switcher

A bar fixed at the bottom of the main window, like Resolve's page navigation. Each page button has an
icon (`docs/design/icons/pages/page-*.svg`) and a label, the current page is highlighted with the
accent colour (`accent` token, `docs/UI_TOKENS.md`). Pages and default shortcuts (`umbra-ui::pages`):

| Page | Command | DaVinci preset | Resolve equivalent |
|---|---|---|---|
| Media | `page.media` | Shift+2 | Media (Shift+2) |
| Photo | `page.photo` | none (Resolve 21 lists page keys only as Shift-2 to 8 for the other pages [RM21 p.21] and no page key for Photo [NF21 p.35]) | Photo (new in Resolve 21), section 3.5 |
| Cut | `page.cut` | Shift+3 | Cut (Shift+3), section 4.9 |
| Edit | `page.edit` | Shift+4 | Edit (Shift+4) |
| Composite | `page.composite` | Shift+5 | Fusion (Shift+5) |
| Stage | `page.stage` | none (Umbra page) | none |
| Color | `page.color` | Shift+6 | Color (Shift+6) |
| Audio | `page.audio` | Shift+7 | Fairlight (Shift+7) |
| Deliver | `page.deliver` | Shift+8 | Deliver (Shift+8) |

All Resolve 21 pages are reproduced and Stage is an additional Umbra page placed after Composite
(ADR-0009). Stage never takes a shortcut that a Resolve page uses; in the Umbra keymap preset it may
have one. Page shortcuts checked with M3-PAR against [RM21 p.21] and [EG20]: Shift+1 Project
Manager, Shift+2 to Shift+8 the pages above, Shift+9 Project Settings; Resolve 21 gives the Photo
page no shortcut.
Umbra extension: the switcher can be hidden (`View > Show Page Navigation`), and pages can be
reordered or hidden per workspace preset; shortcuts follow the command, not the position.

Switching pages keeps the playhead, the current timeline and the selection; each page restores its
own dock layout from the active workspace preset. Torn-off windows that belong to a page are hidden
while another page is active, floating windows that belong to no page stay visible (section 12.1).

### 1.3 Shared panels

Every page uses the same viewer widget (`umbra-ui::viewer::render_viewer_panel` backed on GPU by
`umbra-app::render_gpu::ViewerGpuSession`, shaders `color/csc.wgsl` + `color/viewer_blit.wgsl` into
an `Rgba8UnormSrgb` view): zoom (`Fit`, `100%`, `200%`, scroll-wheel, `Ctrl+0`), pan (middle-drag /
Alt+drag), alpha checkerboard (`checkerboard`), SMPTE action/title safe-area guides (`safe_area`),
working/display transform selectors (`UWG Lin`, `UWG/UI`, `ACEScct` to `Rec.709 2.4` or `sRGB` per
ARCHITECTURE §7), and live pixel picker reporting both scene-linear `Rgba32Float` and 8-bit display
code values. Timeline and Inspector panels are identified by `umbra-ui::pages::Panel`.

---

## 2. Project, time and media model

### 2.1 Time

`umbra-core::time` (implemented, M1-04): `Rational` frame rates (23.976 = 24000/1001, 29.97 =
30000/1001, 59.94 = 60000/1001, plus 24, 25, 30, 48, 50, 60, 120), `FrameRange`, SMPTE ST 12-1
timecode including drop-frame for 29.97 and 59.94, `rescale` between rates with exact 128-bit
arithmetic and round-half-to-even. A timeline's rate is fixed once a clip has been edited into it
(Resolve behaviour); mixed-rate media is conformed by `rescale` (nearest frame) or retimed (4.4).

### 2.2 Project settings

`umbra-core::project::ProjectSettings`: timeline resolution (default 1920x1080), pixel aspect, frame
rate (default 24), audio sample rate (48 000 Hz), colour science (SPEC_COLOR_PAGE 4.1), output space,
OCIO config (`builtin://umbra-studio-v1`), proxy preset, cache location. Autosave interval and count are user
preferences (section 2.6, Project Save and Load), as in Resolve. Settings that change pixels (resolution, colour science) invalidate the render caches.

### 2.3 Media items

`MediaItem`: id, absolute path and project-relative path, fingerprint (size, mtime, SHA-256 of the
first and last MiB), probed `MediaInfo` (7.1), clip colour, user metadata (name, scene, shot, take,
camera, comments, keywords, flags, rating 0..5), proxy path, input colour space override, and audio
channel mapping. Image sequences are one media item (`name_%0Nd.ext` or `name_####.ext` pattern, trailing digits before extension grouped by prefix/suffix, sorted numerically by frame index, with missing-frame `gap_ranges` and human-readable gap report).

### 2.4 Project file

`.umbra` (RON, magic `"UMBRA"`, `format_version`), atomic save and migrations per ARCHITECTURE 5.3,
implemented in `umbra-core::io` (M1-03). The Media pool, bins, timelines, Stage scenes, grades,
gallery references and workspace selection are all inside the file; caches, proxies and stills are
outside it (paths are relative to the project folder when possible).

### 2.5 Project Manager and project library

Behaviour follows the Resolve 21.1.1 Project Manager (survey section 2, [RM21] Project Manager
chapter); the layout and visuals are Umbra's own (UI-M7). Implemented in
`umbra-core::library` (model) and `umbra-ui::project_manager` (window), task M3-00a.

**Boot.** The Project Manager window is the first screen at start, unless the user preference
"Reload last project at startup" (Preferences > User > UI Settings, M3-00b) is on, which
is off by default as in Resolve. It opens at any time with `Shift+1` (command
`app.project_manager`) and from File > Project Manager. Double-click on a project, or Open, loads
the project and closes the window. The window cannot be closed while no project is loaded.

**Library.** One local library per user at `<data>/projects/`. Each project is a folder named by a
stable ULID key holding `project.umbra`; `library.ron` (RON, magic `"UMBRA-LIBRARY"`, version 1)
holds the entries and the recent list. Renaming never moves files. Index and project writes are
atomic. Network (shared database) libraries are out of scope for v1; cloud libraries are a vendor
service and are not provided (PAR-PM-1).

**Entries.** Each entry carries the list-view columns: name, date modified, timeline count,
timeline resolution, frame rate, date created, notes. The grid view shows a card per project with
name and resolution; project thumbnails arrive with the viewer still capture (M3-00d).

**Operations.**

| Operation | Rule |
|---|---|
| New Project | Name is trimmed, must not be empty or contain control characters, and must be unique among live projects ignoring ASCII case; a duplicate is refused with a message (Resolve refuses it too). The new project uses the default `ProjectSettings` (2.2). |
| Open | Loads `project.umbra`, records the open time and moves the entry to the front of the recent list (at most 10 entries, most recent first). |
| Rename | Same name rules as New; changes the index entry and the `name` inside `project.umbra`. |
| Move to Trash | Moves the folder to `<data>/projects/.trash/`; the entry leaves the grid, list and recent list and can be restored. Resolve deletes immediately after a confirmation; Umbra keeps a restorable trash instead (PAR-PM-2). |
| Restore | Moves the folder back; if a live project took the name meanwhile, the restored project becomes `name 2`, `name 3`, ... (first free). |
| Export | Writes a project archive `<name>.umbraproj`: RON, magic `"UMBRA-ARCHIVE"`, version 1, holding name, notes, creation time and the exact `.umbra` text. Media, caches, proxies and stills are referenced, not embedded. |
| Import | Validates magic, version and the embedded project (migrations run), then adds a new entry with the `.umbra` text unchanged, so export followed by import yields an equal project file. A name collision gives the `name 2` suffix rule of Restore and rewrites the `name` field. |
| Sort | Name (case-insensitive), Date Modified, Date Created; ascending or descending; ties by key. |
| Search | Case-insensitive substring of name or notes. |

PAR-PM-1: Resolve offers network and cloud project libraries; Umbra v1 has local libraries only.
PAR-PM-2: Resolve's Delete removes a project after a confirmation; Umbra moves it to a library
trash first. Decision pending with the Licensor; both behaviours satisfy the M3-00a Accept.

### 2.6 Preferences and Project Settings

Category dialogs following Resolve 21.1.1 (survey section 5, [RM21] Preferences and Project
Settings chapters), task M3-00b. Model: `umbra-ui::preferences` (user preferences) and
`umbra-core::project::ProjectSettings` (2.2, project values). Both dialogs edit a draft copy:
**Save** validates the draft, writes it and closes; **Cancel** (or the window close button) drops
the draft and writes nothing, so the files stay byte-identical.

**Preferences** (`Ctrl+,`, `app.preferences`) are per user in `<data>/preferences.toml` (TOML,
written atomically; a missing file means defaults; unknown keys are ignored and missing keys take
their defaults). Two tabs with Resolve's category names:

| Tab | Category | Fields (default) |
|---|---|---|
| System | Memory and GPU | RAM cache limit in GiB (0 = automatic, 50 % of RAM; at most 4096), GPU processing mode Auto / DX12 / Vulkan (Auto), GPU selection (empty = automatic, else a `--gpu-adapter` selector); the live adapter list and Apply Hardware Selection of `M1-13` sit below |
| System | Media Storage | cache locations in priority order (empty = beside the project), show mounted volumes (off) |
| System | Decode Options | hardware decode H.264/H.265 (on), hardware decode AV1 (on), GPU ProRes and DNxHR (on) |
| System | Audio I/O | output device (empty = system default), buffer size in frames (0 = device default) |
| User | UI Settings | language (`en`), reload last project at startup (off, 2.5), theme (`umbra-dark`), show focus indicators (on) |
| User | Project Save and Load | autosave (on), interval 1..60 min (2), copies 1..100 (10) |
| User | Playback | performance mode Auto / Off (Auto), hide UI overlays (off), show all video frames (off), minimize interface updates during playback (off) |
| User | Keyboard | keymap preset `davinci` / `premiere` / `blender` (`davinci`); Keyboard Customization opens from here |

Resolve categories not listed (Video plugins, Control Panels, accounts, Fairlight, Metadata and
others) arrive with the tasks that own the feature; the dialog shows only categories with fields.

**Project Settings** (`Shift+9`, `app.project_settings`, needs a loaded project) save into the
project file through the library (2.5):

| Category | Fields |
|---|---|
| Master Settings | timeline width and height (16..32768), pixel aspect ratio, timeline frame rate, audio sample rate (44.1, 48, 96 or 192 kHz) |
| Image Scaling | mismatched resolution: scale entire image to fit (default), scale full frame with crop, centre crop with no resizing, stretch frame to all corners; resize filter: Sharper (default, Catmull-Rom), Smoother, Bicubic, Bilinear |
| Color Management | colour science, output colour space, OCIO config (SPEC_COLOR_PAGE 4.1) |
| General Options | timeline start timecode (`01:00:00:00`, `HH:MM:SS:FF` or drop-frame `;`), use timecode embedded in the source clip (on), assist using reel names (off) |
| Capture and Playback | render cache None / Smart / User (Smart), show all frames during playback (off), proxy preset |

The new fields default when absent, so older `.umbra` files load unchanged (no format version
bump). Settings that change pixels invalidate the render caches (2.2). The image scaling and resize
filter values are consumed by the compositor of M3-07; until then they are stored only.

---

## 3. Media page

Panels: Media Storage (file browser), Media Pool (bins), Source Viewer, Metadata, Audio waveform
(for the selected clip), Clone tool (post-v1).

### 3.1 Media Storage

Tree of volumes and favourite folders; thumbnail and list views; hover scrub (moving the mouse over a
thumbnail scrubs through the clip, Resolve parity); import by drag to the pool or `app.import_media`
(Ctrl+I). Image sequences are detected and shown as one clip. Probing runs on T6 (I/O thread) with a
per-file timeout of 10 s; unreadable files are listed with the FFmpeg error.

### 3.2 Media Pool

Bins (nested), Smart Bins (rules over metadata: field, operator, value; all/any), Power Bins (shared
across projects, stored in `<data>/powerbins.ron`). Views: thumbnails, list with sortable metadata
columns, filmstrip. Clip colour labels: the sixteen Resolve 21 colours (Orange, Apricot, Yellow,
Lime, Olive, Green, Teal, Navy, Blue, Purple, Violet, Pink, Tan, Beige, Brown, Chocolate; PAR-MED-1:
checked against the Resolve 21.1.1 clip context menu with M3-PAR) plus Umbra Amber. Relink
(`media.relink`): offline clips are searched under the folder selected in Media Storage, matched by
file name then fingerprint. Every pool change (import, new bin, move, colour, metadata field, relink)
is one undo step. Import (`app.import_media`, Ctrl+I) takes the files picked in Media Storage, else
the selected folder (recursively); files already in the pool are skipped and unreadable files are
reported with the probe error. Items outside manual bins belong to the Master bin. Media management: copy, move or
transcode used media with handles (M3-01, post-M3 for transcode).

### 3.3 Metadata

Metadata panel shows container and stream metadata (read-only) and editable user fields. Keywords
autocomplete. Metadata presets are TOML. Changes are commands (undoable).

### 3.4 Source viewer

JKL shuttle (J reverse, K stop, L forward; repeated presses double the speed up to 64x [EG20 p.53]; K+J / K+L
step one frame; K held + L slow forward at 1/4 speed), I/O marks, markers (M), audio waveform overlay
for audio-only clips, source timecode display. Dual viewer mode on the Edit page (source + timeline).

Transport rules (`umbra-core::transport`, M3-02): the key opposite to the playing direction starts
that direction at 1x (PAR-MED-2, checked with M3-PAR); with K down, a J or L press steps one frame
and slow play (1/4 speed, K held + J gives slow reverse) starts once the key has been held for
0.25 s; releasing K or the held key stops. Space plays at 1x or stops; Left/Right step one frame;
playback stops at the first and last frame. Up/Down in the source viewer go to the previous/next of
start, In, Out and end. Setting In after Out (or Out before In) clears the other mark; a marker is
unique per frame. The source viewer loads the first clip selected in the Media Pool and shows its
name, source timecode (start timecode plus position), shuttle speed and marks.

### 3.5 Photo page

Stills from the Media Pool (kinds `Image` and `Vector`) are graded and tagged on the Photo page
(`umbra-ui::photo_page`, M3-17). Default layout, measured on Resolve 21.1.1
(`resolve21-detail/c01_photo_default.png`): Photo Viewer (left) and Photo Inspector (right) over the
Album strip with its filter column; the layout PAR test holds every edge within 5 % (UI_TOKENS 8.4).

| Area | Behaviour |
|---|---|
| Filters | Flagged only, minimum rating (0 to 5), colour tag; the album lists the pool stills that pass, in pool order. |
| Album | One tile per still with name, rating and flag; a click selects the still for the viewer and the Inspector. |
| Viewer | Shows the graded still at its own size (one-frame preview project, rotation swaps width and height); toolbar with Quick Export. |
| Inspector, RAW | No camera raw controls (PAR-PHO-2: camera raw decode is not in M3; stills decode through the image path). |
| Inspector, Photo | Histogram (64 bins per channel of the display-encoded grade, refreshed when the mouse is up), Source Transform (Rotate 90, Flip H, Flip V), Crop (left, right, top, bottom as fractions), Temp, Tint, Lift, Gamma, Gain, Contrast, Pivot, Midtone Detail, Shadows, Highlights, Saturation, Hue, Reset Adjustments. |
| Inspector, Effects | Filter effects render from M6-09. |
| Inspector, File | Rating, Flag, Colour Tag (the clip colour of the pool item), Keywords (add, remove). |
| Quick Export | PNG 8-bit (display-encoded) or OpenEXR half (scene-linear), written next to the source as `<name>_umbra.<ext>`; JPEG and TIFF 16-bit presets follow (Licensor 2026-12-18). |

The histogram and Quick Export grade on the CPU reference renderer. Licensor decision 2026-12-18:
they move to the GPU (viewer readback) when the Color page scopes land (M4-10), and the CPU path
stays as the fallback for machines without a discrete GPU.

Photo page shortcuts ([NF21 p.35], Command on macOS is Ctrl on Windows; implemented with M3-PAR):

| Function | Key | Condition |
|---|---|---|
| Star rating | 1 to 5; 0 clears | Photo Album and Media Pool |
| Good / Rejected tag | S / X (again clears) | |
| Rotate left / right | Ctrl+[ / Ctrl+] | |
| Flip horizontal / vertical | Shift+[ / Shift+] | |
| Reset photo | Ctrl+R | Inspector focused |
| Remove all photo effects | Shift+R | Inspector focused |
| Reset and remove all | Ctrl+Shift+R | Inspector focused |
| Effects search | Shift+Space | |
| Select next / previous photo | Up or Left / Down or Right | [RM21 p.580] |
| Image capture | C | capture panel active (tethering is not in scope) |

The shortcuts are commands `photo.*` (Remove all photo effects and Effects search wait for M6-09;
until then Reset and Remove All resets like Reset photo). Good and Rejected exclude each other.
PAR-PHO-3: the manual gives no menu for these commands; Umbra lists them under Clip > Photo.

Settings live in `MediaPool::photos` (`PhotoSettings`: rating, good and rejected tags, keywords, rotate, flips, crop
and a `Primaries` grade), saved in `.umbra` and omitted while empty. Every change is one undoable
pool edit; a slider drag is one step (gesture group, M3-11).

Pipeline (`umbra_color::photo`, GPU `shaders/color/photo_{pre,blur,post}.wgsl`): orientation and
crop as an integer pixel map, unpremultiply, white balance in linear light (SPEC_COLOR 7.1.4), encode
to the grading space, Primaries (SPEC_COLOR 7.1), Midtone Detail and Shadows/Highlights on the graded
luma (SPEC_COLOR 7.1.5, 7.1.6, two separable Gaussian passes only when one of them is set), decode,
premultiply. PAR-PHO-1: stills are display-referred, so the grading space of the Photo page is
Rec.709 Gamma 2.4 code values (sign-preserving power) instead of Umbra Intermediate; settle against
Resolve 21 with M4-PAR. Neutral settings render the still unchanged. Goldens:
`tests/golden/expected/photo/<adjustment>_<0..2>.png`, CPU exact, GPU within 1 code value.

### 3.6 Licence-gated camera formats (M3-18)

Some camera formats can only be decoded with the camera maker's SDK under a licence the Licensor
accepts (R-18, STUDIO 2). Umbra recognises them from public container information only, never by
decoding their essence, and tells the user instead of failing silently (R-16).

Detection (`umbra_core::licence_gate::detect`, run by import before the FFmpeg probe):

| Format | Owner and SDK | Signature | Source |
|---|---|---|---|
| Blackmagic RAW | Blackmagic Design, Blackmagic RAW SDK | extension `.braw`; or a QuickTime file whose video sample entry (`stsd`) has the FourCC `brvo`, `brlt` or `brpx` (one per compression setting; others are caught by the extension) | five Blackmagic sample clips (2026-12-19) |
| ARRIRAW | ARRI, ARRI Image SDK | MXF header partition lists an essence container label `06.0E.2B.34.04.01.01.xx.0D.01.03.01.02.22.xx.xx`; extension `.ari` | SMPTE RDD 54:2022 Table 2; ALEXA 35 sample (2026-12-19) |
| ARRICORE | ARRI, ARRI Image SDK | MXF essence container label `06.0E.2B.34.04.01.01.xx.0D.01.03.01.02.27.xx.xx` | SMPTE RDD 61:2025 Table 2 |
| REDCODE RAW | RED Digital Cinema, R3D SDK | extension `.r3d` | extension only, no sample |
| Nikon N-RAW | Nikon, N-RAW SDK | extension `.nev` | extension only, no sample |
| Canon Cinema RAW Light | Canon, Cinema RAW Development SDK | extension `.crm` | extension only, no sample |

Byte 8 of a label (the registry version) is not compared. Sony X-OCN and Sony RAW (MXF) and Z CAM
ZRAW are not detected until a sample or a public label is available; such files fall through to
the FFmpeg probe and its error (STATUS).

Behaviour of a gated clip:

* Import keeps it in the Media Pool (`MediaMetadata::licence_required`, saved in `.umbra` and
  omitted when empty), so bins, names, colours and user metadata work and the clip relinks as usual.
  Container fields the FFmpeg probe can read are kept; a probe failure is not an import error.
  The pool shows "Licence required" in place of the media kind.
* Rendering a frame that uses the clip fails with `RenderError::LicenceRequired`; the viewer shows
  the message below as its notice, and every render (viewer, GPU, Deliver from M7-15) stops on it
  instead of drawing black or substituting a frame.
* The message, for a file `A001_C003.braw`:

  > Cannot open "A001_C003.braw". This clip is Blackmagic RAW. Decoding it needs the Blackmagic
  > RAW SDK, licensed from Blackmagic Design, and this copy of DSD Umbra has no licensed SDK
  > installed. Support the creator of DSD Umbra to help license this format for a future version.
  > Until then, convert the clip to ProRes or DNxHR with the camera maker's own software and relink
  > it.

  The wording says "licensed", never "paid" (several SDKs are free downloads). No link is shown
  until the Licensor names a support page.

---

## 4. Edit page

### 4.1 Timeline model

`umbra-core::timeline`: a timeline has video tracks (V1 bottom) and audio tracks (A1 top), each with
enable, lock, mute/solo (audio), auto-select, and output bus (audio). Clips on a track MUST NOT
overlap (invariant I-TL-1, enforced by every edit command and by a property test). Clip fields:
source (media, compound, Stage scene, generator, adjustment, transition), timeline range, source in,
speed, retime interpolation, enabled, opacity, composite mode, transform, gain (audio), link group,
grade flag, effects.

### 4.2 Editing functions

The four-letter edit set and its keys are Resolve's: Insert F9, Overwrite F10, Replace F11, Place on
Top F12 [RM18 p.704], Append to End Shift+F12. Semantics (source In/Out and timeline In/Out with
three-point rules: any three points define the edit; if all four are set the source Out is ignored
except for Fit to Fill):

| Edit | Timeline effect |
|---|---|
| Insert | splits clips at the timeline In on all auto-selected tracks and moves everything after it right by the source duration |
| Overwrite | replaces whatever is in the range on the destination tracks; nothing moves |
| Replace | replaces the clip under the playhead, aligning the source frame at the source playhead with the timeline playhead, keeping the target clip's duration |
| Place on Top | puts the clip on the first track above the destination with free space for the range (creates a track if needed) |
| Append to End | inserts after the last clip of the timeline |
| Fit to Fill | Shift+F11 PAR: retimes the source range to fill the timeline range |
| Ripple Overwrite | Shift+F10 [RM18 p.704]: overwrite, then ripple the difference in duration |

Destination (source track patching) controls choose which source channels go to which timeline
tracks. Every edit is one undo step (`UndoStack` grouping).

Implementation rules (`umbra-core::edit`, M3-04):

* Missing source points default to the first and last media frame; a missing timeline In is the
  timeline playhead, or is back-timed from the timeline Out. With timeline In and Out set and only
  a source Out, the source In is back-timed from the source Out.
* An edit longer than the source media is rejected, except for generators and still images (any
  length) and for Fit to Fill, which sets a constant speed of source duration / timeline duration.
* Clips cut by Insert or Overwrite keep their source alignment (the right part continues the
  source). Video and audio placed by one edit share a new link group.
* Destination: clicking a track header patches the source video (or audio) to that track or
  unpatches it; a source without audio places no audio. A locked destination rejects the edit.
* Auto Track Selector: Insert and Ripple Overwrite move only auto-selected, unlocked tracks.
  `timeline.auto_select_toggle` toggles it on the patched destination tracks (PAR-EDT-1: Resolve
  toggles per track header; per-track buttons come with the track header controls).
* Replace fails when the source has not enough frames around its playhead to cover the target clip.
* Timeline In/Out are set with the mark commands while the Timeline panel or Timeline Viewer has
  focus and are saved in the timeline.

### 4.3 Trimming

Tools: Selection (A), Trim (T), Blade (B) [RM18 p.633], Dynamic trim (W toggles, PAR), Slip/Slide in
Trim mode depending on where the clip is grabbed.

| Operation | Pointer | Effect |
|---|---|---|
| Ripple trim | Trim tool on an edit side | changes one clip's duration and moves everything after it on the auto-selected tracks |
| Roll | Trim tool on the edit point centre (or `edit.roll`, U cycles the side, RM21 p.902) | moves the edit point; total duration unchanged |
| Slip | Trim tool in the clip's lower half | changes source in/out, timeline position unchanged |
| Slide | Trim tool on the clip's name bar | moves the clip, adjusting neighbours' durations |
| Dynamic trim | JKL while an edit is selected in dynamic mode | trims by playback |
| Ripple trim start/end to playhead | Shift+[ / Shift+] PAR | |

Trims are limited by media handles (a trim never extends a clip beyond its source media unless the
source is a generator or still image) and by locked tracks. The trim viewer shows the two frames of
the edit side by side while trimming (Resolve trim display).

Implementation rules (`umbra-core::trim`, M3-05):

* Trim tool zones on a clip: within 6 px of an edge = ripple that side; within 2.5 px of a cut
  between two adjacent clips = roll; top third (name bar) = slide; the rest = slip. Dragging right
  in slip shows earlier source frames. In Selection mode an edge click selects the edit and a body
  drag moves the clip (rejected if it would overlap).
* Every trim acts on the clip and its linked clips and is one undo step per drag or command. A trim
  that would overlap a clip, shorten a clip below one frame or pass the media handles changes
  nothing and reports why.
* Ripple head keeps the clip start and moves its first frame; everything after the clip's end on
  the auto-selected, unlocked tracks moves by the duration change.
* `,` / `.` nudge the selected edit by one frame (roll when the edit is a roll, else ripple), or the
  selected clips (move, or slip / slide after `edit.slip` / `edit.slide`). U cycles the selected
  edit (or the cut nearest the playhead) from the outgoing half to the incoming half to the whole
  edit (roll) and back [RM21 p.902]; an edge with no adjacent clip stays put. Extend Edit (E) moves the selected edit to the
  playhead. Shift+[ / Shift+] ripple-trim the clip under the playhead on the patched track so it
  starts / ends at the playhead.
* Dynamic trim (W): while it is on and an edit is selected, the distance played between a JKL start
  and stop becomes one trim of that edit.
* The trim display currently shows the operation and the frame offset; the two edit frames need the
  decoded-frame path of M3-10 (STATUS).

### 4.4 Other editing

* Blade at playhead (`edit.blade`, Ctrl+\\, matches Resolve Split Clip "Command-Backslash"
  [RM18 p.558]); Blade tool (B) cuts at the click.
* Delete (Backspace; lift, leaves a gap) and Ripple Delete (Delete, the Windows key of Resolve's
  Forward Delete, plus Shift+Backspace / Shift+Delete) [RM21 p.889].
* Lift / Extract of a marked range (; and '). PAR-EDT-10: the Resolve 21.1 manual documents no
  default key for Lift or Extract; Umbra keeps ; and ' (the Avid convention) until a Resolve
  keyboard customization export shows otherwise.
* Implementation rules (`umbra-core::edit`, M3-06): Blade cuts the selected clips under the
  playhead, or every auto-selected unlocked track when nothing is selected. Delete and Ripple
  Delete act on the selection (with linked clips when linked selection is on) and fall back to Lift
  and Extract of the marked In/Out range. Ripple Delete closes each gap on the auto-selected
  unlocked tracks and is rejected when a clip on such a track lies inside the gap (PAR-EDT-2:
  check Resolve's behaviour in M3-PAR). Cut copies then lifts; Paste overwrites at the playhead on
  the original tracks (created if missing) with new clip ids. Clip Enable (D) toggles the selected
  clips. Clips created by any edit (split parts, pasted clips) get new link groups, so the right
  half of a cut linked clip links to the right half of its partner.
* Selection: click, Shift-range, Ctrl-toggle, Select Clips Forward on all tracks (Alt+Y) and on the
  patched track (Y; the patched audio track when no video track is patched): the clip under the
  playhead and every clip to its right [RM21 p.889, p.900]. RM21 settles the RM18 p.694 conflict:
  forward is Option-Y, backward is Command-Option-Y (backward is not implemented). The Color page also binds Alt+Y (Add
  Splitter/Combiner); bindings resolve by page context, section 12.4. Deselect All
  (`edit.deselect_all`) clears both the clip selection and the selected edit point, as a click on
  empty timeline space does; Shift+Command-A deselects all edit points [RM21 p.902] (PAR-EDT-9
  closed by M3-PAR).
* Linked selection (`edit.link_toggle`, Ctrl+Shift+L), snapping (`edit.snapping_toggle`, N).
* Compound clips (nested timelines), adjustment clips (grades and effects apply to all tracks below).
* Markers: timeline and clip markers with colour, name, note, duration; marker index panel.
* Retime: constant speed (rational, reverse allowed), retime controls (Ctrl+R) with speed points and
  ramp curves (`Speed::Remap` is a time-remap curve output frame to source frame), interpolation
  Nearest, Frame Blend (M3-15), Optical Flow (M5-04, shares the tracker's image pyramid).
  Rules (`umbra-core::retime`, M3-15):
  * Constant speed reads `source_in + offset x speed`; reverse reads backwards from `source_in`, and
    Change Clip Speed (R) keeps the same source frames when the direction flips (reverse starts on
    the last frame used). The clip keeps its timeline length (PAR-EDT-7: Resolve's dialog can
    ripple the timeline).
  * Speed points turn the speed into `Speed::Remap`: a curve on the clip named `retime` from clip
    frame to source frame offset, linear between points, so each segment has one speed. A segment
    speed change moves the source frames after it. A ramp at a point makes both adjacent segments
    Bezier with the mean speed at the point; the other ends keep their segment speed.
  * Nearest shows the frame the position has reached, counted from `source_in` in the playing
    direction (50 % shows each frame twice). Frame Blend mixes the two source frames around the
    position, `(1 - w) a + w b`, on premultiplied working RGBA (`shaders/compositing/frame_blend.wgsl`,
    CPU twin in `render_ref`). Optical Flow renders as Nearest until M5-04.
  * Retime controls (Ctrl+R) show the speed points in the Inspector Retime section: a speed per
    segment, Ramp per inner point, Add Speed Point at the playhead, Reset to 100 % (PAR-EDT-6:
    Resolve shows and drags them on the timeline clip).
  * Audio of speed-ramped clips is muted; constant-speed audio plays as before (no pitch
    correction).
* Transitions (M3-08): Cross Dissolve (default, Ctrl+T adds the standard transition [RM18 p.582]),
  Dip to Colour, Wipe (angle, softness), Push, Slide, Iris, Smooth Cut (post-v1). Default duration 1 s,
  centred on the cut, requiring handles (if handles are missing the user is asked to shorten or use
  the available frames). Transitions are curves of progress with ease presets.

  Implementation rules (`umbra-core::transition`, M3-08):

  * A transition belongs to a track and names its outgoing and incoming clips, so ripples and moves
    keep it on its edit; it is dropped after any edit that parts the two clips, pushes the
    transition outside their frames or overlaps another transition on the track. Clips never
    overlap (I-TL-1): the outgoing clip plays its handle frames after its out point and the
    incoming clip its frames before its in point.
  * Ctrl+T adds a Cross Dissolve of 1 s (rounded timeline rate) centred on the selected edit, on
    its track and the linked clips' tracks; with no edit selected, on every auto-selected track
    with a boundary at the cut nearest the playhead. At a clip end with no neighbour the
    transition lies inside the clip (fade from or to transparent).
  * Missing handles shorten the transition, still centred, to the frames available; with none it
    is rejected (PAR-EDT-3: Resolve asks whether to trim the clips instead).
  * Progress is `(frame - start) / duration` through the ease preset (Linear, In = t^2,
    Out = 1 - (1 - t)^2, In-Out = smoothstep): 0 on the first frame, 0.5 at the cut of a centred
    transition, 1 on the first frame after it.
  * Video (`shaders/compositing/transition.wgsl`, CPU mirror `umbra-app::transitions`) on the two
    premultiplied clip layers, each at its clip opacity: Cross Dissolve mixes; Dip to Colour mixes
    to the colour by 0.5 and from it after; Wipe reveals the incoming clip where the position along
    the angle's direction (+Y up, 0 deg = from the left) is below the progress, with softness as
    a fraction of the frame; Iris does the same with the distance from the centre over the half
    diagonal; Push moves both clips and Slide moves the incoming clip over the outgoing one, by
    whole pixels along the angle. The result is composited Normal at opacity 1.
  * Audio: equal-power crossfade, gains `cos(p x pi/2)` and `sin(p x pi/2)` (-3 dB each at the
    midpoint); played by the M3-10 audio engine.

### 4.5 Clip transform, crop and sizing

Inspector Transform (Resolve parity): Zoom X/Y (linked), Position X/Y (pixels at timeline
resolution), Rotation (degrees), Anchor Point X/Y, Pitch and Yaw (post-v1), Flip H/V; Cropping
Left/Right/Top/Bottom (pixels) with Softness; Dynamic Zoom (post-v1); Composite mode and Opacity; Lens
correction (post-v1). Every numeric field is keyframeable.

Resampling: `shaders/compositing/layer_transform.wgsl` with an inverse-mapped affine (or homography
for Stage layers), bicubic Catmull-Rom by default, bilinear for preview at high zoom-out, sharper
(Lanczos-2, post-v1). Image scaling input settings (Project: "Mismatched resolution files": Scale
full frame with crop, Scale entire image to fit (default), Stretch, Center crop with no resizing) are
Resolve's options.

Edit sizing then Input sizing then effects is the order of ARCHITECTURE section 2.

Implementation rules (`umbra-app::layers`, M3-07; the CPU reference and `layer_transform.wgsl`
share one inverse homography):

* Input sizing scales the source about its centre into the timeline frame by the project's
  Mismatched Resolution setting; generators and compound clips are rendered at timeline size.
* Then, about the anchor point: flip, zoom, counter-clockwise rotation, and the position offset.
  Position and anchor are timeline pixels with +Y up (Resolve's Inspector axes).
* Resize filter: Sharper and Bicubic use Catmull-Rom, Smoother and Bilinear use bilinear. The
  Catmull-Rom result is clamped (alpha to [0, 1], colour to >= 0) so its overshoot at a
  transparent edge cannot produce negative coverage.
* Crop Left/Right/Top/Bottom are source pixels; Softness fades the premultiplied layer linearly
  over that many source pixels inside the crop edges.
* Layers are premultiplied and combined bottom to top with the Normal composite at the clip
  opacity over opaque black (the top level) or transparent black (inside a compound clip).
* A compound clip renders its timeline at `source_in + offset x speed`; nesting deeper than 8 or a
  compound that contains itself is reported as unsupported, never recursed.
* An adjustment clip without effects re-composites the layers below it, so its transform and
  opacity apply to them (effects and grades on adjustment clips come with M5-01 and M6-09).

Inspector rules (`umbra-core::params`, `umbra-ui::inspector`, M3-13):

* Sections Transform, Cropping, Composite, Retime, Audio and Effects show the selected clip of the
  active timeline. Units: Zoom as a factor (1.0 = 100 %), Position, Anchor and Crop in pixels,
  Rotation in degrees, Opacity and Speed in percent, Volume in dB; the ids, defaults and ranges are
  `umbra_core::params::CLIP_PARAMS`. Zoom X and Y are edited separately (the link toggle is
  PAR-EDT-4).
* Drag scrubs a field at its step per pixel, Ctrl-drag at a tenth; double-click on the field types a
  value; double-click on its label resets it to the default and removes its keyframes.
* The diamond before a field adds a key at the playhead with the current value, or removes the key
  there. Keys live on the clip as one curve per parameter (`Clip::keyframes`), in frames from the
  clip start, with linear segments; while a parameter has keys an edit sets (or adds) the key at the
  playhead. Removing the last key keeps its value as the static value. Speed is not keyframeable
  (speed ramps are M3-15). Renderers and the audio mixer evaluate the curves per frame (volume per
  512-sample block, linear in between).
* Every change is one `ClipEdit` undo step; a drag is one step through the M3-11 gesture group.
* Paste Attributes (`edit.paste_attributes`) copies every Inspector attribute (transform, opacity,
  composite, speed, retime, volume, effects, keyframes) of the first copied clip onto the selected
  clips as one step (PAR-EDT-4: Resolve's dialog picks which attributes).

### 4.6 Composite modes

29 modes in the order of `umbra_core::timeline::CompositeMode`, which is also the integer id used by
`shaders/compositing/blend_modes.wgsl`:

| Id | Mode | Id | Mode | Id | Mode |
|---|---|---|---|---|---|
| 0 | Normal | 10 | Linear Light | 20 | Linear Burn |
| 1 | Add | 11 | Pin Light | 21 | Exclusion |
| 2 | Subtract | 12 | Hard Mix | 22 | Divide |
| 3 | Difference | 13 | Darken | 23 | Hue |
| 4 | Multiply | 14 | Lighten | 24 | Saturation |
| 5 | Screen | 15 | Darker Color | 25 | Color |
| 6 | Overlay | 16 | Lighter Color | 26 | Luminosity |
| 7 | Soft Light | 17 | Color Dodge | 27 | Luma Matte (Umbra extension) |
| 8 | Hard Light | 18 | Color Burn | 28 | Alpha Matte (Umbra extension) |
| 9 | Vivid Light | 19 | Linear Dodge | | |

Rules:

* Inputs are premultiplied, scene-linear `Rgba32Float`. Separable modes are evaluated on
  un-premultiplied colour (`c / a`, `a > 0`), the result is re-premultiplied and combined with
  Porter-Duff "over" using `opacity * alpha`.
* Formulas follow the W3C Compositing and Blending Level 1 definitions (Soft Light uses the W3C
  `D(x)` form; Hue/Saturation/Color/Luminosity use `SetLum`, `SetSat`, `ClipColor` with the timeline's
  luma weights) for modes defined there; Vivid Light, Linear Light, Pin Light, Hard Mix, Linear Dodge,
  Linear Burn, Divide, Darker/Lighter Color use the standard Photoshop definitions.
* Scene-linear values above 1 are legal. Modes whose definitions assume 0..1 (Screen, Overlay, Soft
  Light, Dodge/Burn, Vivid, Pin, Hard Mix, Exclusion) evaluate on values clamped to 0..1 **only inside
  the blend function** for the clamped channels and pass the excess through additively (`out = blend(min(b,1),
  min(s,1)) + max(b - 1, 0)` for the base), so highlights are not destroyed. This is a documented
  Umbra choice (PAR: M3-09 compares against Resolve on 0..1 inputs, where results MUST match within
  the 8-bit tolerance).
* Luma Matte: the layer's luminance becomes the alpha of the result of the layers below
  (track matte); Alpha Matte: the layer's alpha is used.
* The CPU twin `crates/umbra-app/src/blend.rs` implements the same formulas in the same f32
  operation order; VG-EDT-002 compares it with the shader on 1 000 random premultiplied pairs per
  mode (values up to 1.5) at 1e-5, relative for results above 1 (f32 spacing grows with the value,
  Divide reaches large results). A transition's combined layer composites Normal.

### 4.7 Effects

Edit page effects are Umbra user FX (12.2) and built-ins written with the same contract: Gaussian
Blur, Glow, Sharpen, Film Grain, Vignette, Lens Blur, Transform, Crop, Letterbox, Text (11). Effects
appear in the Effects Library panel (search, favourites) and are dragged onto clips or added via the
Inspector. Each effect instance stores its parameter values or curves.

### 4.8 Timeline view

Track headers (name, lock, enable, auto-select, mute/solo, height), timecode ruler with zoom (Ctrl+=
/ Ctrl+- keep the playhead in place on screen; Shift+Z fits the timeline and a second press returns
to the previous zoom [RM21 p.852]), clip appearance (thumbnails: none, filmstrip, head and tail; audio
waveforms), playhead in the `playhead` colour token, In/Out range overlay, snapping indicators,
linked clip indicators, retime and composite badges.

Widget rules (`umbra-ui::timeline_view`, M3-03): video tracks are listed top-down from the highest,
audio tracks below; each track draws only the clips overlapping the visible frame range (binary
search in the sorted clip list), so a frame costs the same for 100 or 10 000 clips (budget 2 ms CPU,
checked by `--gui-smoke --bench-timeline`). Ctrl+wheel zooms around the pointer, the wheel scrolls;
`timeline.zoom_in` / `zoom_out` step by x1.25, `timeline.zoom_fit` shows the whole timeline. Ruler
ticks use the smallest of 1 frame, 1 s, 5 s, 10 s, 30 s, 1, 5, 10, 30 min, 1 h that keeps 80 px
between labels. Clicking or dragging in the ruler moves the playhead; with snapping on, it snaps to
clip edges and In/Out within 8 px and draws the snap line. New timelines (`timeline.new_timeline`)
use the project frame rate and the project's timeline start timecode and start with V1 and A1;
Timeline Settings edits the name and start timecode (one undo step).

### 4.9 Cut page

The Cut page (ADR-0009, M3-16, [RM21 chapter 35]) is a second view of the active timeline. Every
edit goes through the same `umbra_core::edit` commands as the Edit page and is one undo step.

Layout (`umbra-ui::cut_page`, default dock measured on Resolve 21.1.1, UI_TOKENS 8.4): Media Pool
with Sync Bin, Effects library and Inspector as tabs top left, the viewer top right (Source Viewer
and Timeline Viewer tabs stand for Resolve's single Cut viewer, switched with Q there), the Cut
Timeline across the bottom. The Cut Timeline draws an upper strip that always fits the whole
programme and a lower detail strip that keeps the playhead in the middle; both seek, trim and blade
like the Edit timeline.

Edit buttons, left to right, with the source viewer clip and its marks as the source and the
patched tracks filtered by the insert mode (Video and Audio, Video Only, Audio Only):

| Button | Command | Rule |
|---|---|---|
| Smart Insert | `cut.smart_insert` | insert at the edit point (timeline start, clip start or end) of the destination track nearest the playhead; ties go to the earlier point; the timeline marks are ignored |
| Append | `cut.append` | after the last clip, playhead ignored |
| Ripple Overwrite | `cut.ripple_overwrite` | as EMAD 4.2 Ripple Overwrite |
| Close Up | `cut.close_up` | three-point placement (playhead, timeline In, or back-timed from Out) on the first free track above the highest track that holds a clip, video only, Zoom X and Y 1.5 (PAR-EDT-8: no face reframing) |
| Place On Top | `cut.place_on_top` | as Close Up at 100 % with audio; without timeline marks the clip snaps to the edit point of any track within 5 frames of the playhead (Smart Indicator) |
| Source Overwrite | `cut.source_overwrite` | with timeline In and Out: the source frames whose timecode matches that range under the topmost media clip; else the marked source range placed where its timecode falls; placed as Place On Top; no overlapping timecode is an error |

Source Tape (`cut.source_tape`): the clips of the current bin (with the pool search) back to back;
the tape slider in the Cut Timeline toolbar loads the clip under the tape position into the source
viewer at the matching frame. Sync Bin: media clips whose timecode range contains the timecode of
the topmost media clip under the playhead, up to nine, in a 1, 2x2 or 3x3 grid; a click loads the
angle at the synced frame. `cut.multiview` shows the same grid over the whole window. The Effects
library lists Transitions (Cross Dissolve, `edit.add_transition`), Titles (Text, `edit.add_title`)
and Generators (Solid Color, `edit.add_solid`); library items go on the first free track above V1
at the playhead for five seconds. Filter effects render from M6-09.

---

## 5. Audio page

Resolve's Fairlight page is the reference for terminology. v1 scope: mixing, EQ, dynamics, buses,
automation, metering, loudness. Out of scope v1: ADR, Foley sampler, 3D/immersive panning, VST/AU
hosting (post-v1 ADR; hosting VST3 requires a licence review).

### 5.1 Signal flow

```text
clip (decoded, resampled to the project rate, clip gain, clip fades)
  -> track: input trim -> EQ (6 bands) -> dynamics (gate/expander, compressor, limiter)
     -> pan -> fader -> mute/solo -> sends (pre/post fader) -> output bus assignment
  -> buses: Main 1 (default stereo), additional Mains, Submixes, Aux
  -> Main -> loudness metering, monitor output (device), Deliver
```

All processing is 32-bit float at the project sample rate (48 kHz default; 44.1, 96 kHz allowed),
block size = device buffer (default 480 samples, 10 ms). Track processing order and plugin slots are
fixed in v1.

### 5.2 Mixer

Channel strip per track and bus: input format (mono, stereo, 5.1 layouts per ITU-R BS.775), EQ
thumbnail, dynamics thumbnail, pan control, fader (-inf to +10 dB, 0 dB unity, scale per Resolve:
markings at +10, +5, 0, -5, -10, -15, -20, -30, -40, -50, -inf), mute, solo, record arm (post-v1), bus
assignment, peak meters with hold (2 s) and clip indicators. Gain conversions use
`umbra-audio::units::db_to_gain` (`10^(dB/20)`).

Pan law (`units::PanLaw`): constant power -3 dB (default, `L = cos((p+1) pi/4)`, `R = sin((p+1) pi/4)`),
linear -6 dB, 0 dB (balance). Selectable per project.

### 5.3 Equaliser

Six bands per strip (Fairlight layout): Band 1 high-pass or low shelf, Bands 2 to 5 bell (peaking),
Band 6 low-pass or high shelf; Bands 1 and 6 can be switched to shelf. Ranges: frequency 20 Hz..20 kHz,
gain -20..+20 dB, Q 0.3..10 (default 0.7 for bells, 0.707 for filters). Coefficients from the RBJ
Audio EQ Cookbook (`umbra-audio::biquad::design`, implemented), processed in transposed direct form II
in f64 (`Tdf2`) for numerical robustness at low frequencies. Coefficient changes are interpolated
over one block (per-sample linear interpolation of the coefficients is not stable in general, so
Umbra crossfades the outputs of the old and new filter over the block instead).

### 5.4 Dynamics

Static curves and ballistics from Giannoulis, Massberg and Reiss (JAES 2012) (`umbra-audio::dynamics`,
implemented):

```text
compressor gain computer (log domain, threshold T, ratio R, knee W):
  y = x                                    if 2 (x - T) < -W
  y = x + (1/R - 1) (x - T + W/2)^2 / (2W)  if |2 (x - T)| <= W
  y = T + (x - T) / R                      if 2 (x - T) > W
gate / expander below threshold: y = T + (x - T) * R, floored at x - range
ballistics: smooth decoupled peak detector on gain reduction, coefficients exp(-1 / (t_ms * fs / 1000))
```

| Processor | Controls | Defaults |
|---|---|---|
| Expander / Gate | threshold, range, ratio, attack, hold, release, hysteresis | -50 dB, 60 dB, 1:2 (expander) |
| Compressor | threshold, ratio, knee, attack, release, make-up gain, sidechain (key) input | -20 dB, 2:1, 6 dB, 10 ms, 100 ms, 0 dB |
| Limiter | threshold (ceiling), release, true-peak mode | -1 dBTP, 50 ms, on |

Sidechain keys come from another track or bus. Look-ahead (limiter) is 1.5 ms with matching latency
compensation across all tracks.

### 5.5 Buses, sends and routing

Main buses (mono, stereo, 5.1, 7.1), Submix buses, Aux buses fed by sends. Sends: level, pan, pre or
post fader, on/off. Patch matrix (Fairlight Patch Input/Output) maps device inputs and bus outputs to
device channels. Delay compensation: every path is aligned to the longest latency (limiter
look-ahead, resampler delay) automatically.

### 5.6 Automation

Modes per track: Off, Read, Touch (writes while a control is touched, returns to the previous curve on
release with a 250 ms glide), Latch (keeps the last value until stop), Write (writes continuously).
Automatable: fader, pan, mute, send levels, EQ and dynamics parameters. Automation is stored as
`Curve`s in timeline time; the audio thread receives pre-sampled per-block values (no curve evaluation
in the callback, HR-02).

### 5.7 Metering and loudness

* Peak meters: sample peak, hold 2 s, decay 20 dB/s (PAR M7-13 against Fairlight ballistics).
* Loudness (`umbra-audio::loudness`, ITU-R BS.1770-5 / EBU R128): K-weighting (stage 1 high shelf,
  stage 2 RLB high-pass; derived per sample rate as in libebur128 and checked against the Annex 1
  coefficients at 48 kHz), channel weights (L, R, C = 1.0; Ls, Rs = 1.41; LFE excluded), momentary
  (400 ms window), short-term (3 s), integrated with absolute gate -70 LUFS and relative gate -10 LU,
  loudness range (LRA, EBU Tech 3342: 10th to 95th percentile of short-term values gated at -20 LU),
  true peak with 4x oversampling (BS.1770 Annex 2 polyphase filter).
* Targets: EBU R128 -23 LUFS (+/-0.5), ATSC A/85 -24 LKFS, streaming -14 LUFS (user-defined allowed);
  max true peak -1 dBTP default.
* The Loudness panel shows integrated, short-term, momentary, LRA, true peak, a loudness history graph
  and "Normalize to target" for a clip, selection or the whole timeline (computes gain offline on T6).
* Cross-check (M7-13): integrated loudness of the EBU Tech 3341 test signals within +/-0.1 LU and of
  the same files analysed with libebur128 (MIT, test-only dependency `ebur128` crate) within 0.05 LU.

### 5.8 Clip-level audio

Clip gain (dB), fade in/out handles with curve shapes (linear, equal power, S-curve), crossfades on
audio transitions (equal power by default, -3 dB at the midpoint), normalise clip (peak or loudness),
channel mapping per clip (which source channels feed which track channels), audio sync by timecode or
waveform (cross-correlation of envelopes, M3 optional).

---

## 6. Deliver page

### 6.1 Layout

Render Settings (left, presets on top), Viewer (centre), Render Queue (right), Timeline (bottom)
with In/Out range, as in Resolve.

### 6.2 Render settings

| Group | Settings |
|---|---|
| Location | file name (with tokens `%{Timeline}`, `%{Date}`, `%{Version}`, `%{Clip}`), folder |
| Mode | Single clip (whole timeline or In/Out) or Individual clips (one file per clip with handles) |
| Video | format, codec, codec profile, resolution, frame rate (timeline rate only in v1), quality (constant quality value or bitrate), key frame interval, pixel format/bit depth, data levels (auto, video, full), colour space tag (from output space), field order (progressive only v1) |
| Audio | codec, sample rate, bit depth, channels and mapping from the Main bus |
| File | use proxies (off), cache (use render cache), embed timecode, metadata |
| Subtitles | burn-in or sidecar SRT (post-v1 burn-in) |

### 6.3 Formats and codecs

All encoders are LGPL-compatible FFmpeg encoders, hardware encoders, or permissively licensed libraries
(ADR-0005). **libx264 and libx265 are excluded** (GPL).

| Container | Video codecs | Audio codecs |
|---|---|---|
| MP4 | H.264 (NVENC `h264_nvenc`, AMF `h264_amf`, QSV `h264_qsv`, Media Foundation `h264_mf`; software fallback OpenH264, BSD-2-Clause), HEVC 8/10-bit (NVENC, AMF, QSV, MF; no software fallback in v1), AV1 (NVENC on Ada+, AMF, QSV; software SVT-AV1, BSD-3-Clause-Clear) | AAC-LC (FFmpeg native `aac`), PCM not allowed in MP4 |
| MOV | ProRes 422 Proxy / LT / 422 / HQ / 4444 / 4444 XQ (GPU-accelerated, 7.6; software twin FFmpeg `prores_ks`, FourCC apco / apcs / apcn / apch / ap4h / ap4x), DNxHR LB / SQ / HQ / HQX / 444 (FFmpeg `dnxhd`), H.264/HEVC (hardware) | PCM 16/24-bit, AAC |
| MKV | H.264/HEVC/AV1 (as MP4), VP9 (Intel QSV / software `libvpx-vp9`), FFV1 (lossless archival) | PCM, FLAC, Opus, AAC |
| MXF OP1a | DNxHR | PCM 24-bit (M2-07 optional) |
| Image sequence | PNG 8/16-bit RGB(A) (`png` crate; big-endian 16-bit samples normalized to host `u16`), OpenEXR half (`f16`) / float (`f32`) RGBA with `Uncompressed`, `PIZ`, `ZIP16` or `DWAA` compression (`exr` crate or OpenEXR through C++), atomic temp rename | sidecar WAV/BWF |

Encoded files carry colour tags (primaries, transfer, matrix, range) matching the output space; HDR
PQ outputs carry mastering display metadata (SMPTE ST 2086) and MaxCLL/MaxFALL when the user provides
them. EXR files carry `chromaticities` for UWG or the output gamut.

### 6.4 Presets

Built-in presets (TOML in `assets/render_presets/`): YouTube 1080p/2160p (H.264/HEVC, AAC 320 kbps,
-14 LUFS reminder), Vimeo, ProRes 422 HQ master, ProRes 4444 with alpha, DNxHR HQX master, H.264
review, EXR half sequence (VFX pull), PNG sequence with alpha, Audio only WAV. Users save their own.

### 6.5 Render queue

Jobs are snapshots of the timeline and settings at the time they are added (later edits do not change
queued jobs unless the user re-adds them). Queue operations: render all, render selected, stop,
reorder, duplicate, remove. Progress shows frames, fps, remaining time. Rendering runs in the same
process on T1/T5; the UI stays responsive. A job writes to `<name>.part` and renames on success; a
failure removes partial files and keeps the job with its error. Background rendering while editing is
allowed (render requests have lower priority than viewer requests, ARCHITECTURE section 4).

### 6.6 Headless render (CLI)

`umbra-app --render <project.umbra> --timeline <name> --preset <name> --out <path>` (M7-15) renders
without GUI. `--render-test <scene.umbra> --frame N --out out.png [--backend gpu]` renders one frame for verification. Exit codes per ARCHITECTURE section 13.

---

## 7. Media I/O backend

`cpp/media_io` (C++20, FFmpeg). Current API (`umbra/media_io.hpp`): `backend_info()`, `probe(path)`.
`BackendInfo` reports `ffmpeg_enabled`, `ffmpeg_version`, `configure_line` (checked by `--info` and
native tests to verify neither `--enable-gpl` nor `--enable-nonfree` per `ADR-0005`), `hw_decoders`,
and `hw_encoders`. `probe(path)` returns `MediaInfo` (`width`, `height`, rational `fps_num`/`fps_den`,
`duration_frames`, `codec`, `profile`, `profile_fourcc` FourCC tag e.g. `apco`..`ap4x`/`avc1`/`hvc1`/`AVdn`,
`pixel_format`, `bit_depth`, `audio_channels`, `audio_sample_rate`, `audio_duration_samples`,
`color_range`, `color_primaries`, `color_transfer`, `color_matrix`, HDR metadata `has_mastering_display`/
`hdr_max_luminance`/`hdr_min_luminance`/`hdr_max_cll`/`hdr_max_fall`, SMPTE `start_timecode` string,
`start_timecode_frame`). Image sequences use printf
patterns (`frame_%04d.png`) opened with `libavformat`'s `image2` demuxer. `umbra-app --probe <file>`
prints those `MediaInfo` fields together with `path` and `ffmpeg_version` as pretty JSON (exiting
with code `3` / `EXIT_UNSUPPORTED` when built with `UMBRA_WITH_FFMPEG=OFF`). Built with
`UMBRA_WITH_FFMPEG`; when `UMBRA_WITH_FFMPEG=OFF`, every call returns `Status::Unsupported` (listed
in `docs/STATUS.md`). Synthetic deterministic fixtures (`h264_yuv420p_8bit.mp4`, `hevc_10bit.mov`,
`prores_hq_10bit.mov`, `dnxhr_hqx.mov`, `png_seq/frame_%04d.png`, `sine_48k.wav`, `sine_44k1.wav`)
are generated into `target/test-media/` by `tools/generate_test_media.ps1` using vcpkg's FFmpeg CLI (`VG-MED-001`).

### 7.1 Decode (M2-02)

* Frame-accurate seek: seek to the keyframe at or before the target PTS (`av_seek_frame` with
  `AVSEEK_FLAG_BACKWARD`), decode forward (skipping `AV_FRAME_FLAG_DISCARD` pre-roll frames) to
  the exact frame; PTS to frame mapping uses the stream time base and decoded frame-0 anchor
  `base_pts`, never wall clock. Variable frame rate files are detected by `probe()` (`MediaInfo::vfr`
  from rate mismatch or sorted packet PTS delta spread) and conformed by PTS to the nearest
  timeline frame (reported in the Media page and CLI `--probe` JSON `vfr` field).
* Per open reader (`VideoReader` in `cpp/media_io/src/video_reader.cpp`, `umbra_ffi::MediaReader`):
  one decoder context and an 8-frame decoded-frame look-ahead window (`DecodedFrame` packed
  plane bytes + `PlaneDesc[4]` metadata; pre-populated via `prefetch(start, count)`). Readers are
  pooled per `(path, target_fps)` media item (`ReaderPool` / `umbra_ffi::MediaReaderPool`, max 4
  concurrent leases per item for multicam / timeline reuse; 5th concurrent acquire returns
  `Status::OutOfMemory`, while released readers return to idle LRU keeping cursor/cache warm).
* Test: for each test file (including synthetic VFR `target/test-media/vfr_h264.mp4` conformed to
  24 fps and 30 fps), decoding frame N directly after a seek equals frame N obtained by
  sequential decode (bit-exact planes) for N in a random set of 200 frames (`VG-MED-002`).

### 7.2 Hardware decode (M2-03, M2-12)

Hardware decode is the default (HR-13). Order of preference per platform (`DecodePreference::HardwareAuto`):
Windows D3D12VA (DX12 backend) or Vulkan Video (`prefer_vulkan_video = true` on Vulkan backend),
then D3D11VA, then NVDEC (`cuda`) and QSV (`qsv`); Linux Vulkan Video, VAAPI, NVDEC behind
`#ifdef __linux__`; macOS VideoToolbox behind `#ifdef __APPLE__`. Software AV1 selects `libdav1d`
before generic decoders (`DecodeOptions` / `umbra_ffi::DecodeOptions`). Until M2-12 adds `wgpu-hal`
zero-copy surface import (Path A), `pack_av_frame()` transfers hardware surfaces via
`av_hwframe_transfer_data` preserving colorimetry and timestamps (`nv12`/`p010le`) and tests compare
code values across planar/semi-planar layouts (`max_plane_code_delta`, max error <= 1 code value per
plane). Fallback to software on init, `get_format` profile rejection, or mid-stream decode/transfer
error (`force_hw_failure_after_frames` test hook, `hw_fallbacks` counter) reopens cleanly and
records `Decode: hardware (<backend>)` or `Decode: software (<reason>)` in `ReaderStats::decode_notice`.

### 7.3 Upload and colour (M2-04)

Planes are written into mapped wgpu staging buffers (`COPY_BYTES_PER_ROW_ALIGNMENT = 256` bytes
row pitch), copied to pooled GPU textures (`R8Unorm`, `Rg8Unorm`, `R16Unorm`, `Rg16Unorm`, or
`Rgba8Unorm`/`Rgba16Unorm` for packed RGB expanded 3->4 into staging), and converted by
`shaders/color/yuv_to_rgb.wgsl` to signal-encoded `Rgba32Float` in one render graph submit
before an analytic `shaders/color/csc.wgsl` pass converts signal `R'G'B'` into the project
working space (`UmbraManaged`: UWG linear; `AcesCct`: ACES AP1 linear; `Unmanaged`:
display-referred passthrough):

* **Matrices (`YuvMatrix`)**: BT.601 (`Kr = 0.299`, `Kg = 0.587`, `Kb = 0.114` for `smpte170m` /
  `bt470bg` or unspecified `< 720p`), BT.709 (`Kr = 0.2126`, `Kg = 0.7152`, `Kb = 0.0722`), BT.2020
  NCL (`Kr = 0.2627`, `Kg = 0.6780`, `Kb = 0.0593`), and Identity RGB (`gbrp` planar or packed
  RGBA).
* **Bit depths and ranges (`ColorRange`)**: 8-bit, 10-bit LSB (`yuv420p10le`, `yuv422p10le`,
  `yuv444p10le`), 10-bit MSB (`p010le`, `p210le`), 12-bit and 16-bit planar/semi-planar. Video range
  maps luma `[16, 235] << (b - 8)` and chroma `[16, 240] << (b - 8)` (centred at `128 << (b - 8)`);
  full range maps luma `[0, 2^b - 1]` and chroma `(c - 2^(b - 1)) / (2^b - 1)`.
* **Chroma siting (`ChromaSiting`) and 4-tap upsampling**: `4:4:4` samples `1:1`; `4:2:2` runs 1D
  4-tap horizontal Catmull-Rom (`a = -0.5`, midpoint `[-1, 9, 9, -1]/16`, co-sited identity);
  `4:2:0` runs separable 4x4 Catmull-Rom with chroma coordinate `(cx, cy) = (x * step.x + origin.x,
  y * step.y + origin.y)` matching `left`, `center`, `topleft`, `top`, `bottomleft`, `bottom`.
* **Analytic input CSC (`csc.wgsl`)**: decodes `bt709`/`bt1886` (pure `2.4` EOTF per
  `SPEC_COLOR_PAGE` §3.3), `sRGB` (`iec61966-2-1`), `PQ` (`smpte2084`, `1.0` scene-linear = `100`
  nits), `HLG` (`arib-std-b67`), Umbra Intermediate, or ACEScct and applies the Bradford-adapted
  primaries 3x3 to the timeline working space (`VG-MED-003`, relative error `<= 1e-4`).
* **Timeline media clips (`M2-09`)**: `render_ref` (CPU reference oracle) and `GpuRenderer` /
  `ViewerGpuSession` (`compositing/layer_transform.wgsl` bilinear resample -> `blend_modes.wgsl`
  Normal over -> display `csc.wgsl`) evaluate `ClipSource::Media` across `MediaKind::Video`,
  `MediaKind::ImageSequence` (`%0Nd`, `####`), and still PNG/EXR frames with `clip.source_in`,
  constant `Speed`, and `clip.opacity`, converting decoded planes/pixels into working space before
  compositing and falling back to `Unsupported` only when FFmpeg is disabled (`UMBRA_WITH_FFMPEG=OFF`).
* **Cineon (`.cin`, M3-19)**: native reader `umbra_app::image_seq::read_cineon` after the Kodak
  Cineon 4.5 draft [CIN45]: magic `802A5FD7` (either byte order), image data offset (field 1.2),
  orientation (1.12), channels (1.13), bits per pixel, pixels per line and lines (1.14), interleave
  (1.28) and packing (1.29). Supported: orientation 0, pixel interleave, 10-bit samples with packing
  5 (three samples per 32-bit word, left justified), 3 channels (RGB); anything else returns
  `UnsupportedFormat` naming the field. Samples are 10-bit printing-density code values, widened to
  16 bits (`v << 6 | v >> 4`) and decoded through the same display-referred path as a 16-bit PNG,
  so an unmanaged project shows the log image as Resolve does without a LUT. Import reads the
  header natively (FFmpeg has no Cineon decoder). PAR-CIN-1: the "Cineon Film Log" input colour
  space arrives with the OCIO input spaces of M4-01; until then the clip input colour space
  override applies.

### 7.4 Audio (M2-05)

* `umbra::media::AudioReader` (`cpp/media_io/src/audio_reader.cpp`) decodes the stream at its
  native `sample_rate` through `libswresample` configured strictly as a sample-format converter
  to planar `AV_SAMPLE_FMT_FLTP` (`f32`, channel-major `[ch0[frames], ch1[frames], ...]`), with
  sample-accurate `read_frames(start_sample, num_frames)` seeking via keyframe backoff +
  pre-target sample trimming.
* `umbra-audio::resample::SincResampler` (`rubato` 5.1, `Async::<f32>::new_sinc`, `256` taps,
  `BlackmanHarris2` window, cubic sub-sample interpolation, initial `output_delay()` trimmed on
  prime/reset) resamples planar audio to the project sample rate (`48 000 Hz` default) so a
  `44.1 kHz` `1 kHz` sine resampled to `48 kHz` achieves `THD+N < -100 dB` and peak frequency
  within `0.01 Hz` (`M2-05`).
* `umbra-audio::cache::AudioReadAheadCache` maintains a pre-allocated `2 s` read-ahead ring window
  (`2 * project_sample_rate` frames per track) filled ahead of playback so cached reads perform zero
  heap allocations (`HR-02`).

### 7.5 Encode and mux (M2-07)

Encoders per 6.3 (`umbra::media::MediaWriter` in `cpp/media_io/src/media_writer.cpp`,
`umbra_ffi::MediaWriter`); frames arrive from T1 as GPU-converted planes (ARCHITECTURE 9.2);
audio arrives as planar `f32` from the Main bus render (`AVAudioFifo`-buffered across `aac`,
`pcm_s16le`, `pcm_s24le`, `flac`, and `libopus`). Muxing uses FFmpeg `libavformat` into `MP4`,
`MOV`, `MKV` (`matroska`), and `MXF` OP1a (`mxf`), staging writes into `<name>.part` and atomically
renaming on `finish()` (removing partial files on error per §6.5). Container and codec combinations
from §6.3 are validated up front (`MP4` rejects PCM/FLAC/Opus/ProRes/DNxHR/FFV1; `MXF` requires
DNxHR + PCM). Hardware availability is probed before opening a session (`HEVC` requires hardware
NVENC/QSV/AMF/MF with no software fallback in v1 and returns an explicit `"HEVC requires a hardware
encoder; none available"` error rather than changing codecs silently; `H.264` and `AV1` allow
`libopenh264` / `libsvtav1` only when `allow_sw_fallback` is enabled). ProRes (`prores_ks`) maps the
six profiles (`proxy`/`apco`, `lt`/`apcs`, `standard`/`apcn`, `hq`/`apch`, `4444`/`ap4h`,
`4444xq`/`ap4x`), DNxHR (`dnxhd`) maps `dnxhr_lb`/`dnxhr_sq`/`dnxhr_hq`/`dnxhr_hqx`/`dnxhr_444`,
`ffv1` handles lossless MKV, and colour tags plus SMPTE ST 2086 Mastering Display + CTA-861.3
MaxCLL/MaxFALL HDR side data are written cleanly into containers and streams.

Hardware encode settings exposed on the Deliver page (`umbra-ui::deliver` `DeliverRenderSettings` + `DeliverCodecCapabilities`, mapped to `EncodeJobSpec` / `MediaWriter` per encoder; unsupported combinations greyed out directly from the adapter probe of §7.6):
* **Rate control (`RateControlMode`)**: `ConstantQuality` (NVENC `-rc constqp -qp`, QSV `global_quality` ICQ, AMF `-rc qvbr`, MF `-rate_control quality`, Vulkan Video `-rc_mode cqp -qp`, SVT-AV1 `-crf`), `Vbr` (`bit_rate` + `rc_max_rate` = 1.5x target), and `Cbr` (`bit_rate == rc_min_rate == rc_max_rate`).
* **Preset (`preset_step` `1..=7`, speed -> quality; `6` = High preset)**: NVENC `p1..p7`, QSV `veryfast..veryslow`, AMF `speed`/`balanced`/`quality`/`high_quality`, Vulkan Video `-tune hq` (`step >= 5`) + `-quality` clamped to `0..=5` (`(idx * 5) / 6`), SVT-AV1 `11, 10, 8, 7, 6, 5, 4`.
* **Chroma & bit depth (`EncodeChromaSubsampling`: `4:2:0`, `4:2:2`, `4:4:4`; `bit_depth`: `8`, `10`)**: maps `4:2:0` (`NV12`/`P010LE`), `4:2:2` (`YUYV422`/`P210LE`/`Y210LE`/`YUV422P10LE` -> NVENC `high422`/`rext`, QSV `Y210LE`), and `4:4:4` (`YUV444P`/`VUYX`/`NV24`/`BGRA` and `YUV444P16LE`/`XV30LE`/`X2RGB10LE` -> NVENC `high444p`/`rext`, QSV `VUYX`/`XV30LE`) when supported by the probed encoder; unsupported pairs fail explicitly (`Unsupported` / `InvalidArgument`) and are disabled in Deliver UI.
* **B-frames, look-ahead, GOP, profile/level, HDR10 SEI**: `b_frames` (`0..=4`, validated against `gop_size` with All-Intra `gop_size == 1 && b_frames == 0` permitted and codec rules such as VP9 `0`), `look_ahead_frames` (`0..=32`: NVENC `-rc-lookahead`, QSV `-look_ahead` / `-look_ahead_depth`), `gop_size`, `closed_gop` (`AV_CODEC_FLAG_CLOSED_GOP`, NVENC `strict_gop=1` + `forced-idr=1`, QSV `forced_idr=1`), explicit `video_profile` / `video_level` (e.g. `"5.1"`), and SMPTE ST 2086 + MaxCLL/MaxFALL HDR10 side data attached to `codecpar` and every IDR frame.
* **Split encode across engines (`remux_segments_idr_join`)**: when `split_encode` is enabled and the probe reports `session_limit >= 2` on NVIDIA or Intel, frames `[0..N)` are partitioned at exact `closed_gop` IDR boundaries across parallel encoder sessions (`workers <= min(session_limit, 4)`), joined seamlessly at verified `AV_PKT_FLAG_KEY` IDR packet boundaries into the final container, and verified by a full `VideoReader` decode pass (`|PSNR_split - PSNR_single| <= 0.1 dB`).

### 7.6 Hardware codec matrix (M2-10 to M2-13, ADR-0007)

"Fixed" means the adapter's fixed-function video engine (NVDEC/NVENC, AMD VCN through D3D12VA and
AMF, Intel Quick Sync through D3D12VA and QSV). "GPU compute" means WGSL compute shaders on any
vendor (ARCHITECTURE 9.1). "Probe" means support depends on the GPU generation and driver and is
detected at runtime (`umbra-app --info --codecs`); the generations listed are the documented
starting points to verify against the vendor matrices at task time (NVIDIA Video Encode and Decode
GPU Support Matrix, AMD AMF/VCN documentation, Intel media capability tables).

| Codec / profile | Decode | Encode | Software fallback |
|---|---|---|---|
| H.264 High 8-bit 4:2:0 | Fixed, all three vendors | Fixed, all three vendors (NVENC, AMF, QSV, MF) | decode FFmpeg; encode OpenH264 |
| H.264 High 10 / High 4:2:2 10-bit | Probe (NVIDIA Blackwell, RTX 50 series) | Probe (NVIDIA Blackwell) | decode FFmpeg; encode none (codec greyed out) |
| HEVC Main / Main 10 4:2:0 | Fixed, all three vendors. On a Vulkan renderer whose driver has no Vulkan Video profile for the stream (Intel `101.6737`: HEVC Main 10) the reader decodes on D3D12VA on the same adapter and imports the planes into Vulkan without a CPU copy (ARCHITECTURE 9.1, "Path A cross-API"; the clip shows "Decode: hardware zero-copy (d3d12va to vulkan)", `frames_copied_cpu` stays 0; `PAR-MED-HW-VK10`, resolved in M2-14) | Fixed, all three vendors | decode FFmpeg; encode none |
| HEVC 4:2:2 10-bit | Probe (Intel Gen12 and newer, NVIDIA Blackwell) | Probe (Intel Arc and newer, NVIDIA Blackwell) | decode FFmpeg |
| HEVC 4:4:4 8/10-bit | Probe (NVIDIA Turing and newer, Intel Gen11 and newer) | Probe (same) | decode FFmpeg |
| MV-HEVC (stereo, spatial) | Probe | Probe (NVENC, SPEC_STUDIO 1.1) | decode FFmpeg (base view) |
| AV1 Main 8/10-bit | Probe (NVIDIA RTX 30+, AMD RX 6000+, Intel Gen12+); `VideoReader` selects FFmpeg built-in `av1` decoder for HW accel (`libdav1d` for SW twin) and skips `AV_HWDEVICE_TYPE_VULKAN` on AV1 when `VK_KHR_video_maintenance1` is absent (`PAR`, e.g. Intel driver `101.6737` crashes inside upstream Vulkan AV1 decode without `video_maintenance1`) | Probe (NVIDIA RTX 40+, AMD RX 7000+, Intel Arc / Core Ultra); upstream FFmpeg 9.1 `av1_vulkan` exhibits inter-frame DPB reference corruption beyond frame 4 (`PAR`), so GOP>1 routes via NVENC/QSV while `av1_vulkan` passes intra-only (`gop_size=1`) | decode dav1d through FFmpeg; encode SVT-AV1 |
| VP9 Profile 0/2 | Probe (all three vendors, recent generations) | Probe (Intel only) | decode FFmpeg |
| MPEG-2, VC-1 | Probe (D3D12VA/D3D11VA where exposed) | not offered | decode FFmpeg |
| ProRes 422 Proxy to 4444 XQ | GPU compute (IDCT on GPU, entropy on T4); FFmpeg Vulkan compute decoder skipped under FFmpeg 9.1 due to upstream teardown deadlock on Windows Vulkan drivers | GPU compute (DCT and quantisation on GPU, entropy on T4) | FFmpeg `prores`, `prores_ks` |
| DNxHR LB to 444, DNxHD | GPU compute (same split) | GPU compute (same split) | FFmpeg `dnxhd` |
| JPEG 2000 (DCP/IMF, M8-21) | CPU (OpenJPEG) with GPU colour conversion | CPU (OpenJPEG) with GPU DWT as an optimisation task | same |
| PNG, EXR, DPX, TIFF, Cineon (decode) | CPU decode/encode, GPU colour | same | same |
| AAC, PCM, FLAC, Opus | CPU (no GPU benefit for audio) | CPU | same |

Gates:

| Gate | Check | Task |
|---|---|---|
| VG-HW-001 | `--info --codecs` on every machine of the vendor matrix lists the probed codecs; the JSON is recorded in the milestone report (`M2-10` probes `64x64` real sessions — retrying at `256x256` when a fixed-function codec's hardware `minExtent` exceeds `64x64` — per `(adapter, codec, profile, bit_depth, chroma)`, measures max resolution and concurrent session limit, reports accepted zero-copy surface types `d3d12`/`d3d11`/`cuda`/`qsv`/`vulkan`, and caches on disk keyed by `(vendor, device, backend, driver_version, ffmpeg_version)`) | M2-10 |
| VG-HW-002 | for every probed hardware decoder: hardware planes equal software planes within 1 code value; Path A `Rgba32Float` equals Path B within 1e-6 | M2-03, M2-12 |
| VG-HW-003 | zero-copy: `frames_copied_cpu` is 0 over 300 frames of H.264, HEVC and AV1 playback on Path A, on each vendor | M2-12 |
| VG-HW-004 | hardware encode: 1080p `testsrc2` at the High preset has PSNR >= 45 dB against the source, decodes without errors in the software decoder, and runs >= 4x real time on discrete GPUs, >= 2x on integrated GPUs | M2-07, M2-11 |
| VG-HW-005 | forced failure of every hardware session falls back to the software twin with a visible notice; no crash, no silent codec change | M2-03, M2-12 |
| VG-HW-006 | GPU compute ProRes and DNxHR: decode equals FFmpeg software decode within 1 code value (DNxHD/DNxHR: within 2 on at most 1 in 2 000 samples, because FFmpeg's DNx IDCT is an integer transform and IEEE 1180 allows each conformant IDCT a peak error of 1); encode output decodes in FFmpeg and has PSNR within 0.2 dB of `prores_ks` / `dnxhd` at the same profile and bitrate (the reference rate is measured from the FFmpeg stream, because `prores_ks` raises its bits per macroblock for small frames) | M2-13 |

---

## 8. Proxies and caches

* **Fingerprint (`sha2`, M2-06)**: `umbra-core::project::MediaFingerprint` stores
  `{ byte_len, modified_unix_ns, sha256 }` where `sha256` is the lowercase hex SHA-256 over
  `byte_len` (little-endian `u64`), the first `min(len, 1 MiB)`, and the last `min(len, 1 MiB)`
  bytes (or for `%0Nd` image sequences: item count, frame byte count, and first/last frame header
  chunks). Because `sha256` omits directory path and mtime, moved or copied originals retain their
  content fingerprint for proxy lookup and offline relinking (`§3.2`).
* **Proxies (M2-06)**: generated asynchronously on **T6** into
  `<cache>/proxies/<fingerprint_sha256>.mov` via atomic temporary write + rename (`umbra::media::transcode_proxy`),
  using presets from `assets/proxies.toml`:
  * `prores_proxy_half` (default): `prores_ks` profile `0` (`apco`), `yuv422p10le`, `0.5` scale
    (rounded down to even `>= 2`), `SWS_AREA` box downscale so proxy frame `N` matches original frame
    `N` downscaled within `8`-bit tolerance `2` (`M2-06`), preserving container colour tags, start
    timecode, and `pcm_s24le` audio when present.
  * `h264_hw_quarter`: hardware H.264 (`nvenc`/`qsv`/`amf`/`mf`, or OpenH264 software twin when
    permitted) at `0.25` scale (`yuv420p`, even `>= 2`).
* **Proxy mode switch (`ProxyMode`)**: `Playback > Use Proxy Media` (`ProxyMode::PreferProxies` vs
  `PreferOriginals`) swaps playback decode sources cleanly when `<cache>/proxies/<sha256>.mov` or
  `item.proxy_path` exists on disk; Deliver renders always resolve the original media path unless the
  render job explicitly opts into `use_proxies`.
* **Render cache (`RenderCacheKey`, ARCH 6.6)**: `umbra-core::cache::RenderCacheKey` computes a
  deterministic SHA-256 hash over immutable snapshots of all pixel-affecting inputs (timeline
  dimensions, pixel aspect, frame rate, colour science, output space, OCIO config, playback proxy
  scale, source `MediaFingerprint` + source frame + input colour override, `ClipTransform`,
  opacity, composite mode, retime mode, evaluated effects, colour `Grade` graphs, and LUT file
  hashes), with bounded in-memory `MemoryRenderCache` LRU eviction (`Rgba16Float` / disk `<cache>/render/`
  EXR DWAA follows in `M2-08`/`M2-14`). Timeline ruler shows red (not cached) and blue (cached)
  bars as in Resolve.
* **Thumbnails and waveforms (M2-06)**: generated lazily on T6 into
  `<cache>/thumbs/<sha256>_f<frame>_<w>x<h>.uthumb` (magic `UTHUMB01`, RGBA8) and
  `<cache>/waveforms/<sha256>_b<block>.peak` (magic `UPEAK01`, per-channel `(min, max)` `f32` peak
  pairs) with directory byte-budget pruning.

---

## 9. Interchange

| Format | Direction | Library | Task |
|---|---|---|---|
| OpenTimelineIO `.otio` | import/export | JSON via `serde_json` against the OTIO schema (no Python) | M3-14 |
| EDL CMX 3600 | import/export | own parser/writer | M3-14 |
| FCPXML 1.10+ | import/export (basic: clips, gaps, transitions, markers) | own (quick-xml, MIT) | M3-14 |
| AAF | not in v1 | | |
| `.cube` LUTs, CDL | import/export | SPEC_COLOR_PAGE 9 | M4-05, M5-08 |
| SRT subtitles | import/export | own | post-v1 |

Import reports unsupported elements in a dialog and never fails silently.

Implementation rules (`umbra-core::interchange`, M3-14):

* File > Import Timeline reads the `.otio`, `.edl` or `.fcpxml` file selected in Media Storage as
  a new active timeline in one undo step; media is matched to pool items by path, and missing
  paths become offline pool items in the Master bin (listed). File > Export Timeline writes the
  active timeline in all three formats into the selected folder. Both list what the format does
  not carry in the interchange report dialog.
* Not carried by any format: transforms, crops, opacity, composite modes, audio gain and fades,
  effects, keyframes, A/V links, retime interpolation, subtitle tracks, transition kinds other
  than Cross Dissolve (written as dissolves) and transition easing.
* OTIO: every track, gaps, transitions (`in_offset` = frames before the cut), constant speed as
  `LinearTimeWarp.1`, markers with colour, duration and note on the stack. Non-media sources travel
  as `GeneratorReference.1` of kind `umbra` with the source in RON. Speed ramps are not written.
* EDL CMX 3600: V1 and A1 to A4, cut and dissolve events with `* FROM CLIP NAME:` and
  `* SOURCE FILE:`, the cut inside a dissolve as `* UMBRA CUT:` (centred when absent), markers as
  `* LOC:` (red or blue, no duration or note). Source timecode is the media start timecode plus
  the source in. EDLs carry no rate: drop frame reads as 29.97, otherwise the rate of the
  project's first timeline (PAR-EDT-5: Resolve asks for the rate). The timeline starts at
  01:00:00:00 when the first event does, else at 0. Generators and compound clips are not
  written.
* FCPXML 1.10: V1 is the primary spine (`asset-clip`, `gap`, `transition`); other tracks are
  connected clips on the spine element under their start with `lane` V2 = 1, V3 = 2, A1 = -1, A2
  = -2. Markers sit on the spine element under them, without colour. Transitions outside V1,
  generators, titles, compound and multicam clips and secondary storylines are not read or
  written (listed).
* VG-EDT-004: the reference timelines `cuts`, `dissolves`, `multitrack` (29.97 drop frame, lanes,
  a disabled clip, a transition from transparent) and `umbra_only` (speed, generator, long marker)
  in `interchange::reference` round-trip unchanged through each format that carries them
  (`interchange::reference::CARRIED`).

---

## 10. Playback and A/V sync

* Audio is the master clock (ARCHITECTURE section 4 rule 4). Video frames are rendered for
  `floor(audio_samples * fps / rate)`; late frames are dropped and counted (drop indicator in the
  viewer, as Resolve's playback frame rate indicator).
* Audio output through `cpal` (WASAPI shared/exclusive on Windows, CoreAudio, ALSA/PulseAudio/PipeWire).
* Playback resolution: Full, Half, Quarter (viewer setting) and "Timeline proxy" automatic mode that
  lowers resolution when the render time exceeds the frame budget.
* Sync test (M3-10): a test pattern with a flash and a beep every second plays for 60 s; the measured
  offset between the rendered flash frame time and the audio beep sample position on the output path
  stays within +/-1 frame at 24 fps (+/-41.7 ms), and the drift is under 1 ms per minute.
* Implementation (M3-10, `umbra-audio::{mixer, ring, playback, sync}`):
  * T4 mixes the timeline's audio tracks (clip gain, linear clip fades `Clip::fade_in`/`fade_out`
    in frames, equal-power crossfades over transition spans, mute and solo) into 48 kHz interleaved
    stereo blocks of 512 frames and keeps a lock-free single-producer ring 200 ms ahead. The device
    callback (T3) copies the ring to the first two device channels (mono devices get the average,
    other channels silence), counts underruns as silence and advances the master clock; it never
    allocates, locks or logs (VG-AUD-003 part 1: `tests/rt_safety.rs`, 10 min of 32 tracks under
    an aborting allocator).
  * The master clock is `start + frames written - output latency`, the latency taken from the
    device timestamps of each callback. The record transport at normal forward speed takes its
    position from it; a seek while playing restarts audio at the new frame. Other shuttle speeds
    and the source viewer run on the system clock (audio scrubbing is not played).
  * Device: Preferences > Audio I/O output device (empty = system default) and buffer size
    (0 = device default), 48 kHz `f32`. When no device opens, playback runs on the system clock
    and the viewer shows a notice saying so.
  * Dropped frames: frames the clock passes between two UI frames are counted per play run and
    shown in the viewer ("N frames dropped").
  * Clip audio is decoded through FFmpeg and resampled to 48 kHz with the M2-05 sinc resampler at
    the first play and kept for the session.
  * Sync test measurement (`--av-sync-test --seconds N`): beeps start on the first sample of a
    flash frame every `ceil(fps)` frames. The maximum offset is measured at the display refresh
    (twice the timeline rate in virtual time, 48 Hz on a device); the drift is the least-squares
    slope of the offsets at the instant each flash frame becomes due by the audio clock. The
    display refresh phase slides against the audio device clock at the crystal mismatch
    (reported as `device_clock_ppm`, typically under 100 ppm); this slide stays within one refresh
    and is not counted as drift. Without an output device the test runs on a virtual device and
    says so.
* Looping (Ctrl+/ PAR), play around current frame, play In to Out.

---

## 11. Text and generators

* Generators (`umbra-core::timeline::Generator`): Solid colour, Gradient (linear, angle), Text.
  Solid and Gradient are implemented in the CPU reference renderer (M1-06) and on the GPU via
  `shaders/compositing/generator.wgsl` (premultiplied scene-linear `Rgba32Float`, M1-07).
* Text (M3-12): font file (TTF/OTF) shaping with `rustybuzz` (MIT) and rasterisation with
  `ab_glyph` or `swash` (MIT/Apache) into a signed distance field atlas; layout with alignment, line
  spacing, tracking, kerning, multi-line, stroke, drop shadow, background box. Rendered on the GPU from
  the SDF atlas into scene-linear colour (text colour specified in display-referred sRGB and converted
  through the inverse output transform so that white text is display white, Resolve "Text+" behaviour
  without Fusion).
* Text implementation (M3-12, `umbra-app::text`, `shaders/compositing/text.wgsl`):
  * Model: `Generator::Text { text, font, size_px, rgba, style: TextStyle }`. `font` is a bundled
    family (`Open Sans`, `Open Sans SemiBold`, `Noto Sans JP`, from `assets/fonts`) or a TTF/OTF
    path; an unknown font is reported as unsupported, never substituted. `size_px` is the em size
    in timeline pixels. `TextStyle`: alignment (Left, Center, Right; default Center), block centre
    `position` as a frame fraction (default 0.5, 0.5), `line_spacing` (multiple of the font line
    height ascender - descender + line gap, default 1), `tracking` (pixels after each glyph),
    `kerning` (default on; off disables the `kern` feature), stroke width and colour, shadow
    offset, softness and colour, background box padding and colour; an alpha of 0 turns a
    decoration off. Lines split on `\n`.
  * Glyphs are shaped per line with `rustybuzz`, rasterised once with `swash` at 64 pixels per em
    and turned into signed distances (exact Euclidean distance transform of the 50 % coverage
    mask, clamped to 12 atlas pixels) packed in shelves of a 1024-wide atlas. Each glyph is a quad
    in frame pixels with its atlas rectangle. Layouts are cached by their inputs.
  * Per pixel: the distance is the minimum over the glyph quads covering the pixel (bilinear atlas
    read, scaled to frame pixels). Coverage is `clamp(0.5 - d)`; the stroke uses `d - stroke`; the
    shadow uses the stroke outline at the offset position with `clamp(0.5 - d / max(1, softness))`.
    Layers composite "over" in the order background box, shadow, stroke, fill, premultiplied. Stroke
    width and shadow softness are limited to `11 * size_px / 64` pixels (the stored distance range).
  * Colours convert from display-referred to scene-linear through the inverse of the project's
    output transfer (BT.1886 or sRGB) and the inverse of the working-to-Rec.709 gamut matrix of an
    Umbra-managed project, so 1.0 white is display white. The CPU reference and the GPU pass read
    the same atlas and glyph table.

---

## 12. Customisation

### 12.1 Workspaces, docking and tear-off

Model `umbra-ui::workspace` (implemented, tested): a `WorkspacePreset` holds a name, a theme, a keymap,
the main window (rect, monitor, maximised), one `PageLayout` per page (dock tree plus page-owned OS
windows), and floating OS windows that belong to no page. A dock tree is `Tabs` (stack of panels with
an active index) or `Split` (horizontal or vertical, ratio in (0, 1), two children).

Invariants checked by `WorkspacePreset::validate`:
* I-WS-1: exactly one layout per page.
* I-WS-2: a panel appears at most once per page (counting page windows and floating windows).
* I-WS-3: split ratios in (0, 1); tab stacks non-empty with a valid active index.

Operations: drag a panel's tab to another stack or edge (dock), drag it outside the main window or use
`window.tear_off_panel` (Ctrl+Alt+T) to create an OS window (`WorkspacePreset::tear_off`), close,
maximise a panel (`` ` `` PAR), reset active page layout (`window.reset_workspace`), load built-in presets
at runtime (`window.load_workspace_default`, `window.load_workspace_dual`, `window.load_workspace_stage`,
`window.load_workspace_compact`, and custom presets in `<data>/workspaces/`), or save the live layout
(`UiShellState::export_workspace_preset` -> `window.save_workspace`). When `--theme` is omitted at
startup, `umbra-app` uses the workspace preset's configured theme stem (`umbra-dark` or
`umbra-dark-compact`). Built-in presets (generated and checked by gate VG-UI-002 against
`assets/workspaces/*.toml`): `umbra-default`, `dual-monitor-grading` (Scopes on monitor 1),
`stage-animator` (Graph Editor and Top view on monitor 1), `compact-laptop` (compact density theme,
1366x768). User presets live in `<data>/workspaces/` and are validated on load via
`WorkspacePreset::load_with_user_fallback`; an invalid preset is rejected with the failing invariant and
the built-in default is used. `WorkspacePreset::normalize` canonicalises page order, window order, theme
stem, and 4-decimal split ratios for deterministic TOML round-trips (`VG-UI-003`).

Multi-monitor: host monitor rectangles (`MonitorBounds`) are discovered via `winit` and mapped with
`resolve_monitor_rect` / `desktop_rect_to_monitor`; when a monitor index is missing at load, its
windows move onto the primary monitor work area (never off-screen).

### 12.2 User FX and hot reload

A user effect is one `.wgsl` file in the user shader folder (`<data>/fx/`) or a project-local `fx/`
folder. Header annotations (`umbra-gpu::user_fx::parse`, implemented):

```text
// @fx name="Soft Glow" category="Stylize" kind=filter          kind: filter | transition | generator
// @param float blur_radius 0.0..50.0 default=8.0 label="Blur Radius"
// @param int taps 1..64 default=16
// @param bool invert default=false
// @param color tint default=1,0.9,0.8,1
// @param vec2 center default=0.5,0.5
```

* The engine prepends a generated `struct UserParams` (one `vec4<f32>` per parameter in declaration
  order; floats and ints in `.x`, bool as 0/1, vec2 in `.xy`, colour in `.xyzw`) and the standard
  bindings: group 0 `src_img` (input, `texture_2d<f32>`), `dst_img` (`texture_storage_2d<rgba32float,
  write>`); group 1 binding 0 `params: UserParams`, binding 1 `frame: FrameInfo` (time in seconds,
  frame index, resolution, progress for transitions); transitions add `src_b` at group 0 binding 2.
  Entry point `fx_main` with `@workgroup_size(8, 8, 1)`.
* Examples: `shaders/user_fx_examples/soft_glow.wgsl`, `film_grain.wgsl` (validated by VG-SHD-001).
* Hot reload (M7-16): `notify` watches the folders; on change the file is re-parsed and validated by
  naga (ARCHITECTURE 6.4). On success the pipeline swaps between frames and existing instances keep
  parameter values by name (new parameters get defaults, removed ones are dropped and logged). On
  failure the previous pipeline stays active and the error (line, column, message) appears in the FX
  browser and as a badge on affected clips. Parameters are keyframeable like built-in ones.
* Effects can be used on Edit clips, as Stage layer effects and as `CustomWgsl` Color nodes.

### 12.3 Themes and density

Theme files `assets/themes/*.toml` (`umbra-dark`, `umbra-dark-compact`) define colours, metrics and
fonts as tokens (`docs/UI_TOKENS.md`). Localised UI strings live in `assets/i18n/*.toml`
(`umbra-ui::i18n::LocaleStrings`, checked by `tools/check_gates.py` against `UI_TOKENS.md` §8.3).
Hot-reloaded in debug builds; switchable at runtime (Preferences > User Interface). Density (`regular`, `compact`) scales paddings, row heights and font
sizes. User themes in `<data>/themes/` override tokens selectively (missing tokens fall back to the
base theme named by `extends`).

### 12.4 Command registry and keymaps

* Every action is a command id in `umbra-ui::commands::COMMANDS` with a corresponding `CommandSpec`
  (`umbra-ui::commands::COMMAND_SPECS`) holding its title, category, scope (`CommandContext`), and
  availability (`Active` or `DisabledUntil { task, reason }`). Menus, toolbar buttons, page switcher
  buttons, keyboard shortcuts, the command palette (`Ctrl+Shift+P`, Umbra extension) and scripts all
  dispatch command ids through `UiShellState::dispatch_command`. Commands marked `DisabledUntil` are
  shown greyed in menus with a tooltip naming their owning task and badged `[M#-#]` in the Command
  Palette and Keyboard Customisation dialog.
* Menu bar (M3-00c): generated from one table, `umbra-ui::menus::MENU_BAR` (File, Edit, Trim,
  Timeline, Clip, Mark, View, Playback, Stage, Color, Audio, Deliver, Workspace, Help; Resolve 21.1.1
  order and grouping, survey section 4, with Umbra page names). Every item is a catalog command; the
  only run-time content is the list of user workspace presets. Every catalog command is reachable
  from the menu bar, so menus, the Command Palette and the Keyboard Customisation dialog list the
  same set (test `every_menu_item_maps_to_a_catalog_command`). Shortcuts are unique per context in
  every preset (test `every_catalog_shortcut_is_unique_per_page_context`); a page binding may reuse
  a global chord and wins on that page (for example `Alt+O`: Clear Out globally, Add Outside Node on
  the Color page). Resolve's application menu items (About, Preferences, Keyboard Customization,
  Quit) live in File and Help on Windows, as in Resolve for Windows.
* Keymap presets: `davinci` (default), `premiere`, `blender` in `assets/keymaps/`, switchable at
  runtime (Workspace > Keymap Preset, Preferences, or Keyboard Customisation) or via CLI
  `--keymap <davinci|premiere|blender>`. Note: `premiere` and `blender` define page keys only for
  the six initial pages (`Media`, `Edit`, `Stage`, `Color`, `Audio`, `Deliver`); `Photo`, `Cut`,
  and `Composite` stay unbound by default in those two presets (`A-D-10`). A user overlay (`<data>/keymap.toml`, or `--keymap-overlay`)
  adds (`[add]`), removes (`[remove]`), or replaces (`[bindings]`) bindings. The keyboard
  customisation dialog shows a visual ANSI keyboard (`EMAD 12.4`) with selected keys and conflicts
  highlighted using `Theme` semantic tokens (`accent`, `error`, `warning`).
* Context: bindings are resolved for the active page first, then globally. The same chord MAY be bound
  to commands of different pages (for example Alt+Y: Color page Add Splitter/Combiner, Edit page Select
  Clips Forward); the preset loader rejects conflicts **within** one context (test
  `presets_load_without_conflicts`). `--gui-smoke` verifies live shortcut routing by pressing `Shift+6`
  from a non-Color page and asserting `active_page == Page::Color`.

### 12.5 Scripting and macros (M7-17)

* Languages: Lua 5.4 (`mlua`, vendored, sandboxed: no `io`, `os.execute`, `require` of native
  modules, `load` of binary chunks) and Rhai (operation limit, memory limit).
* API: `umbra.command(id, args)`, `umbra.project()` (read-only snapshot), `umbra.timeline()`,
  `umbra.selection()`, typed mutation helpers that build commands (`umbra.edit.insert{...}`), events
  (`on_page_changed`, `on_render_finished`). Every mutation is an undoable command; a script run is one
  undo group.
* Macros: record a sequence of commands with their arguments into a Rhai script; assign macros to
  shortcuts or toolbar buttons. Script console panel (`Panel::ScriptConsole`).
* Smoke-test subset (M3 gate 5, ahead of M7-17): `--gui-smoke --script <FILE>` runs Rhai on a script
  thread. Each call is one request that the GUI thread serves between frames, through the same
  dispatcher as menus and shortcuts: `new_project(name)` (unsaved, outside the library),
  `import_media(path)` (relative to the script file; `import` is a Rhai keyword), `source(name, in,
  out)`, `playhead(frame)`, `select_edit(video_track, clip, "head"|"tail")`, `command(id)` (an error
  unless the command executes), `clips()` (maps of track, name, start, duration, transitions),
  `history()`, `check(cond, message)` and `print`. Sandbox: module loading disabled, at most
  1 000 000 operations, 65 536 items per string, array or map, 64 call levels.

### 12.6 Hardware preferences, vendor matrix and device-loss recovery

* `Preferences > Hardware` (`UiShellState` Hardware tab) displays the active adapter (`GpuDevice`),
  backend (`Auto`, `DX12`, `Vulkan`, `Metal`), driver version, live Windows DXGI OS video memory
  budget/usage (`QueryVideoMemoryInfo` + `RegisterVideoMemoryBudgetChangeNotificationEvent` through
  `cpp/common` + `umbra-ffi`), render-graph pool policy (`ARCH §9.3`, `GV-8`: 50% VRAM discrete,
  50% shared usable / 30% graph integrated), and all enumerated adapters (`enumerate_adapters`).
  Selecting an adapter (`auto`, `warp`, index, or name) and clicking `Apply Hardware Selection`
  rebuilds `GpuDevice`, `TexturePool`, `ShaderCache`, `ViewerGpuSession`, and ImGui wgpu surfaces cleanly
  while preserving the loaded `Project` and shell state.
* `umbra-app --info` prints every enumerated adapter with vendor/device ID, backend, device type,
  driver details, adapter limits, optional features, and live DXGI memory budget/usage.
* `umbra-app.exe` exports `NvOptimusEnablement = 1` and `AmdPowerXpressRequestHighPerformance = 1`
  on Windows via linker `/EXPORT` directives in `crates/umbra-app/build.rs` (`GV-7`).
* Device-loss recovery (`GV-9`): when `GpuDevice` reports device loss or surface `Lost`, the GUI
  rebuilds the device, texture pool, shader cache, viewer texture, and swapchain in place, keeps the
  open project untouched, and displays a dismissible warning notice in the Viewer panel. `--debug-lose-device-after <N>` simulates a device loss after `N` frames in both `--render-test --backend gpu` and `--gui-smoke`.

---

## 13. Verification

| Gate | Check | Task |
|---|---|---|
| VG-CORE-001 | time/timecode tests (drop-frame vectors), keyframe Bezier solve, undo merge/group, RON round-trip | M1 (done) |
| VG-UI-001 | keymap presets load without conflicts; every bound command exists | M1 (done) |
| VG-UI-002 | built-in workspace presets valid and equal to `assets/workspaces/*.toml` | M1 (done) |
| VG-UI-003 | GUI smoke: launch, switch through every page of section 1.2 (six in the M1 shell, nine after ADR-0009), tear off and redock a panel, save and reload a preset; scripted through `--gui-smoke` | M1-11 (done) |
| VG-MED-001 | probe of the test media set (generated with FFmpeg's `testsrc2` and `sine` sources at build time, no binary media committed) matches expected `MediaInfo` | M2-01 |
| VG-MED-002 | frame-accurate seek (7.1) | M2-02 |
| VG-MED-003 | decode-to-RGBA golden frames for 8-bit 4:2:0, 10-bit 4:2:2, 4:4:4 BT.709 and BT.2020 | M2-04 |
| VG-HW-001..006 | hardware codec matrix (7.6) | M2-10 to M2-13 |
| VG-MEM-001 | `--mem-report` per-pool accounting equals the sum of live allocations; idle and 4K playback targets of ARCHITECTURE 9.5 met on each vendor. RAM is the process working set, VRAM the OS (DXGI local segment) usage of the process, which includes hardware decoder surfaces and driver memory outside the ledger. The 4K row is measured by `--decode-bench target/test-media/hevc_4k_10bit.mp4 --seconds 60 --mem-report` (decode, upload and RGBA32F conversion with at most 3 frames in flight on the GPU, the playback pipeline depth; the 6-node timeline part of the 9.5 scenario is re-measured in M3). Test: `mem_vg_mem_001_ledger_matches_live_allocations` | M2-14 |
| VG-MEM-002 | forced tiling render equals the untiled render bit-exactly (golden scenes, `Rgba32Float` readback compared bit by bit at 3, 4 and 7 strips; automatic tiling under a reduced budget on the generator scenes). Test: `mem_vg_mem_002_forced_tiling_is_bit_exact` | M2-14 |
| VG-MEM-003 | budget halved at runtime during 4K playback: caches shrink, playback continues (lower proxy resolution allowed), no out-of-memory error. Test: `mem_vg_mem_003_budget_halved_during_4k_playback` (48 frames filling the `Rgba16Float` clip cache, OS budget halved, 48 more frames) | M2-14 |
| VG-EDT-001 | property test: random sequences of edit/trim commands keep I-TL-1 and undo restores the exact prior timeline | M3-04..M3-06 |
| VG-EDT-002 | composite modes CPU vs GPU, 29 modes x 1 000 random pixel pairs | M3-09 |
| VG-EDT-003 | A/V sync (10) | M3-10 |
| VG-EDT-004 | OTIO/EDL/FCPXML round-trip of the reference timelines | M3-14 |
| VG-AUD-001 | biquad magnitude responses vs analytic, K-weighting vs BS.1770 Annex 1 at 48 kHz | M1 (done) |
| VG-AUD-002 | EBU Tech 3341 / 3342 conformance | M7-13 |
| VG-AUD-003 | real-time safety: audio callback under `assert_no_alloc` for a 10 min render of a 32-track session | M3-10, M7-14 |
| VG-DLV-001 | each built-in preset renders the 5 s reference timeline; output probed back with FFmpeg: codec, profile, size, rate, colour tags, duration (frames) and audio loudness within 0.1 LU of the timeline | M7-15 |
