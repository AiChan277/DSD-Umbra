//! Stable identifiers. Every persistent entity carries a ULID so that undo
//! records, gallery stills, shared nodes and render-queue jobs can reference it
//! across save/load without index fix-ups.

use serde::{Deserialize, Serialize};
use std::fmt;
use ulid::Ulid;

macro_rules! define_id {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Ulid);

        impl $name {
            /// Create a new, globally unique id.
            #[must_use]
            pub fn new() -> Self {
                Self(Ulid::generate())
            }

            /// Deterministic id for tests and golden scenes.
            #[must_use]
            pub const fn from_u128(v: u128) -> Self {
                Self(Ulid(v))
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

define_id!(
    /// A project.
    ProjectId
);
define_id!(
    /// A media pool item (video, image, audio, 3D model).
    MediaId
);
define_id!(
    /// A smart or manual bin.
    BinId
);
define_id!(
    /// A Composite page node (`SPEC_COMPOSITE_PAGE.md`, M6-10).
    CompNodeId
);
define_id!(
    /// A timeline.
    TimelineId
);
define_id!(
    /// A track inside a timeline.
    TrackId
);
define_id!(
    /// A clip instance on a track.
    ClipId
);
define_id!(
    /// A Stage page scene node (layer, light, diffuser, camera, rig, 3D layer).
    SceneNodeId
);
define_id!(
    /// A Color page node.
    ColorNodeId
);
define_id!(
    /// A color grade (one node graph) attached to a clip, group or timeline.
    GradeId
);
define_id!(
    /// A keyframe curve.
    CurveId
);
define_id!(
    /// A render-queue job.
    RenderJobId
);
