//! # umbra-core
//!
//! The single source of truth for every DSD Umbra document. No GPU, UI, audio
//! device, or FFI code lives here (HR-03, `docs/ARCHITECTURE.md` §3).
//!
//! * [`time`] — frame-exact rational time (`Rational`, `FrameTime`, `FrameRange`).
//! * [`ids`] — stable ULID-backed identifiers.
//! * [`project`] — `Project`, `ProjectSettings`, media pool.
//! * [`timeline`] — `Timeline`, `Track`, `Clip`, track kinds and composite modes.
//! * [`keyframe`] — Bezier keyframe curves (value graph + speed graph source data).
//! * [`scene`] — the Stage page 2.5D scene graph (layers, lights, diffusers, cameras, rigs).
//! * [`color_graph`] — the Color page node graph data model (evaluated by `umbra-color`).
//! * [`command`] — undoable command stack.
//! * [`io`] — `.umbra` project file read/write.
//! * [`library`] — folder-based local project library and project archives (Project Manager).
//! * [`cache`] — media fingerprints (`sha2`), proxy paths/relinking, thumb/waveform caches, and render cache keys.
//! * [`sequence`] — image sequence pattern parsing (`%0Nd`, `####`) and gap detection.

pub mod autosave;
pub mod cache;
pub mod color_edit;
pub mod color_graph;
pub mod command;
pub mod composite;
pub mod edit;
pub mod error;
pub mod gallery;
pub mod ids;
pub mod interchange;
pub mod io;
pub mod keyframe;
pub mod library;
pub mod licence_gate;
pub mod media;
pub mod params;
pub mod project;
pub mod retime;
pub mod scene;
pub mod sequence;
pub mod time;
pub mod timeline;
pub mod transition;
pub mod transport;
pub mod trim;

pub use error::{CoreError, CoreResult};

/// Current `.umbra` project format version. Bump only with a migration in [`io`].
pub const PROJECT_FORMAT_VERSION: u32 = 1;
