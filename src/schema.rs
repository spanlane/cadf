//! Persistent entity identifiers, bounding boxes, and 2D/3D SoA entity schema for CADF v0.1.
//!
//! Implements all 12 core v0.1 entity kinds with a strict 2D planar vs. 3D coordinate pool split
//! so planar entities (`LwPolyline`, `Hatch`) incur zero `z` coordinate column overhead, while
//! all `f64` coordinates are stored in contiguous SoA arrays (`xs`, `ys`, `zs`) for optimal
//! `ByteStreamSplit` compression and bit-exact IEEE-754 preservation.

use alloc::vec::Vec;

use crate::codec::{byte_stream_split_f64, byte_stream_unsplit_f64};
use crate::error::{Error, Result};
use crate::extensions::{OnDeletePolicy, OnTargetModifyPolicy};
use crate::hash::xxh3_64;
use crate::limits::{
    checked_mul_usize, try_u64_to_usize, try_vec_with_capacity, Limits, WorkBudget,
};
use crate::math::{
    abs_f64 as math_abs_f64, arbitrary_axis_basis as math_arbitrary_axis_basis,
    cross3 as math_cross3, normalize3 as math_normalize3, sqrt_f64 as math_sqrt_f64,
    DEFAULT_NORMAL_EPS,
};
use crate::tables::{
    validate_finite_f64, validate_finite_point2, validate_finite_point3, BlockId, Color,
    CoreTables, DimStyleId, DimStyleOverrides, LayerId, LinetypeId, MLeaderStyleId, StringId,
    StringPool, TableStyleId, TextStyleId,
};

/// Four-byte magic prefix for an encoded SoA entity tile payload.
pub const ENTITY_TILE_MAGIC: [u8; 4] = *b"CTIL";

/// Wire schema version for v0.1 SoA entity tiles.
pub const ENTITY_TILE_VERSION: u16 = 1;

/// Alias for [`ENTITY_TILE_VERSION`] (`1`, core v0.1 entities only).
pub const ENTITY_TILE_VERSION_V1: u16 = 1;

/// Wire schema version for v0.2 SoA entity tiles (contains extended entities `13..=19` or v0.2 flags).
pub const ENTITY_TILE_VERSION_V2: u16 = 2;

/// Maximum permitted B-spline degree in CADF v0.1 (`1..=64`).
pub const MAX_SPLINE_DEGREE: u16 = 64;

/// Default extrusion normal `(0.0, 0.0, 1.0)` omitted from sparse sidecar columns.
pub const DEFAULT_EXTRUSION_NORMAL: [f64; 3] = [0.0, 0.0, 1.0];

/// Common entity flag: entity is visible.
pub const ENTITY_FLAG_VISIBLE: u16 = 1 << 0;

/// Common entity flag: entity inherits unspecified properties from its layer.
pub const ENTITY_FLAG_BY_LAYER: u16 = 1 << 1;

/// Common entity flag: entity inherits unspecified properties from its enclosing block.
pub const ENTITY_FLAG_BY_BLOCK: u16 = 1 << 2;

/// Common entity flag (v0.2): entity's native [`AssociativeBinding`] became stale after target edit/delete.
pub const ENTITY_FLAG_STALE_ASSOCIATIVITY: u16 = 1 << 3;

/// PaperSpace [`EntityGeometry::Viewport`] status flag: viewport display is ON.
pub const VIEWPORT_FLAG_ON: u32 = 1 << 0;
/// PaperSpace [`EntityGeometry::Viewport`] status flag: viewport display is locked.
pub const VIEWPORT_FLAG_LOCKED: u32 = 1 << 1;
/// PaperSpace [`EntityGeometry::Viewport`] status flag: perspective mode enabled.
pub const VIEWPORT_FLAG_PERSPECTIVE: u32 = 1 << 2;
/// PaperSpace [`EntityGeometry::Viewport`] status flag: front clipping plane enabled.
pub const VIEWPORT_FLAG_FRONT_CLIP: u32 = 1 << 3;
/// PaperSpace [`EntityGeometry::Viewport`] status flag: back clipping plane enabled.
pub const VIEWPORT_FLAG_BACK_CLIP: u32 = 1 << 4;
/// PaperSpace [`EntityGeometry::Viewport`] status flag: UCS follow mode enabled.
pub const VIEWPORT_FLAG_UCS_FOLLOW: u32 = 1 << 5;
/// PaperSpace [`EntityGeometry::Viewport`] status flag: non-rectangular clip active.
pub const VIEWPORT_FLAG_NON_RECT_CLIP: u32 = 1 << 6;

/// Hard DoS cap on `rows * cols` for [`EntityGeometry::Table`] (`1_000_000` cells).
pub const MAX_TABLE_CELLS: u64 = 1_000_000;

/// Maximum layer overrides allowed on a single [`EntityGeometry::Viewport`].
const MAX_VIEWPORT_LAYER_OVERRIDES: usize = 65_536;

/// Maximum leader clusters allowed on a single [`EntityGeometry::MLeader`].
const MAX_MLEADER_CLUSTERS: usize = 4_096;

/// Maximum leader lines allowed in a single [`MLeaderCluster`].
const MAX_MLEADER_LINES: usize = 4_096;

/// Maximum block attributes allowed on an [`MLeaderContent::Block`].
const MAX_MLEADER_ATTRIBUTES: usize = 4_096;

/// Maximum anchors allowed in a single [`AssociativeBinding`].
const MAX_ASSOCIATIVE_ANCHORS: usize = 4_096;

/// Maximum merge ranges allowed on a single [`EntityGeometry::Table`].
const MAX_TABLE_MERGES: usize = 1_000_000;

/// Maximum entities allowed in a single decoded tile payload.
const MAX_TILE_ENTITIES: usize = 1_000_000;

/// Maximum total 2D or 3D vertices allowed in a single decoded tile payload.
const MAX_TILE_VERTICES: usize = 16_000_000;

/// Maximum loops allowed on a single `Hatch` entity.
const MAX_HATCH_LOOPS: usize = 65_536;

/// Maximum knots allowed on a single `Spline` entity.
const MAX_SPLINE_KNOTS: usize = 1_000_000;

/// Persistent nonzero 64-bit entity identifier (`AcDbHandle`-compatible).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u64);

impl EntityId {
    /// Creates a validated nonzero [`EntityId`], rejecting `0`.
    pub const fn new(raw: u64) -> Result<Self> {
        if raw == 0 {
            return Err(Error::InvalidData("entity_id must be non-zero"));
        }
        Ok(Self(raw))
    }

    /// Returns the raw `u64` identifier.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Deterministic `splitmix64` generator producing nonzero [`EntityId`] values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdGenerator {
    state: u64,
}

impl IdGenerator {
    /// Creates a new deterministic [`IdGenerator`] seeded with `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Generates the next nonzero [`EntityId`], skipping `0`.
    pub fn next_id(&mut self) -> EntityId {
        loop {
            self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            if z != 0 {
                return EntityId(z);
            }
        }
    }
}

/// Three-dimensional axis-aligned bounding box in world `f64` coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb3 {
    /// Minimum corner `[min_x, min_y, min_z]`.
    pub min: [f64; 3],
    /// Maximum corner `[max_x, max_y, max_z]`.
    pub max: [f64; 3],
}

impl Aabb3 {
    /// Constructs a validated [`Aabb3`], rejecting non-finite coordinates or inverted bounds.
    pub fn new(min: [f64; 3], max: [f64; 3]) -> Result<Self> {
        let aabb = Self { min, max };
        aabb.validate()?;
        Ok(aabb)
    }

    /// Validates that all coordinates are finite and `min[i] <= max[i]` on every axis.
    pub fn validate(&self) -> Result<()> {
        validate_finite_point3(self.min, "aabb.min")?;
        validate_finite_point3(self.max, "aabb.max")?;
        if self.min[0] > self.max[0] || self.min[1] > self.max[1] || self.min[2] > self.max[2] {
            return Err(Error::InvalidData("aabb min exceeds max"));
        }
        Ok(())
    }

    /// Creates a degenerate [`Aabb3`] enclosing a single point.
    pub fn from_point(point: [f64; 3]) -> Result<Self> {
        validate_finite_point3(point, "aabb.point")?;
        Ok(Self {
            min: point,
            max: point,
        })
    }

    /// Creates the tightest [`Aabb3`] enclosing a non-empty slice of 3D points.
    pub fn from_points(points: &[[f64; 3]]) -> Result<Self> {
        let first = *points
            .first()
            .ok_or(Error::InvalidData("aabb requires at least one point"))?;
        validate_finite_point3(first, "aabb.point")?;
        let mut min = first;
        let mut max = first;
        for &p in &points[1..] {
            validate_finite_point3(p, "aabb.point")?;
            if p[0] < min[0] {
                min[0] = p[0];
            }
            if p[1] < min[1] {
                min[1] = p[1];
            }
            if p[2] < min[2] {
                min[2] = p[2];
            }
            if p[0] > max[0] {
                max[0] = p[0];
            }
            if p[1] > max[1] {
                max[1] = p[1];
            }
            if p[2] > max[2] {
                max[2] = p[2];
            }
        }
        Ok(Self { min, max })
    }

    /// Returns `true` if `self` and `other` overlap on all three axes (inclusive).
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        self.min[0] <= other.max[0]
            && self.max[0] >= other.min[0]
            && self.min[1] <= other.max[1]
            && self.max[1] >= other.min[1]
            && self.min[2] <= other.max[2]
            && self.max[2] >= other.min[2]
    }

    /// Returns the smallest [`Aabb3`] enclosing both `self` and `other`.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        Self {
            min: [
                min_f64(self.min[0], other.min[0]),
                min_f64(self.min[1], other.min[1]),
                min_f64(self.min[2], other.min[2]),
            ],
            max: [
                max_f64(self.max[0], other.max[0]),
                max_f64(self.max[1], other.max[1]),
                max_f64(self.max[2], other.max[2]),
            ],
        }
    }

    /// Returns `[dx, dy, dz]` side lengths of the bounding box.
    #[must_use]
    pub fn extent(&self) -> [f64; 3] {
        [
            self.max[0] - self.min[0],
            self.max[1] - self.min[1],
            self.max[2] - self.min[2],
        ]
    }

    /// Returns the Euclidean diagonal length of this bounding box.
    #[must_use]
    pub fn diagonal(&self) -> f64 {
        let [dx, dy, dz] = self.extent();
        let sum_sq = dx * dx + dy * dy + dz * dz;
        if sum_sq.is_finite() {
            sqrt_f64(sum_sq)
        } else {
            // Avoid overflow for very large coordinates by scaling by max extent.
            let m = max_f64(abs_f64(dx), max_f64(abs_f64(dy), abs_f64(dz)));
            if m == 0.0 || !m.is_finite() {
                return m;
            }
            let sx = dx / m;
            let sy = dy / m;
            let sz = dz / m;
            m * sqrt_f64(sx * sx + sy * sy + sz * sz)
        }
    }

    /// Returns the midpoint `[cx, cy, cz]` computed without overflow on large coordinates.
    #[must_use]
    pub fn centroid(&self) -> [f64; 3] {
        [
            self.min[0] + (self.max[0] - self.min[0]) * 0.5,
            self.min[1] + (self.max[1] - self.min[1]) * 0.5,
            self.min[2] + (self.max[2] - self.min[2]) * 0.5,
        ]
    }
}

/// Common per-entity properties plus sparse optional overrides.
///
/// Optional overrides (`None` for default ByLayer behavior) are stored in sparse sidecar
/// columns during tile encoding so they incur zero per-entity bytes when unset.
#[derive(Debug, Clone, PartialEq)]
pub struct CommonProps {
    /// Persistent nonzero entity identifier.
    pub entity_id: EntityId,
    /// Painter's draw order (`ACAD_SORTENTS`).
    pub draw_order: u32,
    /// Owning layer identifier.
    pub layer_id: LayerId,
    /// Bitflags (`ENTITY_FLAG_VISIBLE`, `ENTITY_FLAG_BY_LAYER`, `ENTITY_FLAG_BY_BLOCK`).
    pub flags: u16,
    /// Sparse per-entity color override (`None` = inherit ByLayer).
    pub color: Option<Color>,
    /// Sparse per-entity linetype override (`None` = inherit ByLayer).
    pub linetype_id: Option<LinetypeId>,
    /// Sparse per-entity lineweight override (`None` = inherit ByLayer).
    pub lineweight: Option<i16>,
    /// Sparse per-entity linetype scale override (`None` = default `1.0`).
    pub ltscale: Option<f64>,
    /// Sparse per-entity transparency override (`0..=255`, `None` = opaque / ByLayer).
    pub transparency: Option<u8>,
}

impl CommonProps {
    /// Creates default visible ByLayer [`CommonProps`] with all sparse overrides unset.
    #[must_use]
    pub const fn new(entity_id: EntityId, draw_order: u32, layer_id: LayerId) -> Self {
        Self {
            entity_id,
            draw_order,
            layer_id,
            flags: ENTITY_FLAG_VISIBLE | ENTITY_FLAG_BY_LAYER,
            color: None,
            linetype_id: None,
            lineweight: None,
            ltscale: None,
            transparency: None,
        }
    }

    /// Validates common property invariants.
    pub fn validate(&self) -> Result<()> {
        let _ = EntityId::new(self.entity_id.0)?;
        if let Some(ltscale) = self.ltscale {
            validate_finite_f64(ltscale, "common.ltscale")?;
            if ltscale <= 0.0 {
                return Err(Error::InvalidData("common.ltscale must be > 0"));
            }
        }
        Ok(())
    }
}

/// Wire tag identifying one of the 19 CADF v0.1/v0.2 entity kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    /// 2D lightweight polyline (`1`).
    LwPolyline,
    /// 2D planar hatch (`2`).
    Hatch,
    /// 3D point (`3`).
    Point,
    /// 3D line segment (`4`).
    Line,
    /// 3D circle (`5`).
    Circle,
    /// 3D circular arc (`6`).
    Arc,
    /// 3D ellipse (`7`).
    Ellipse,
    /// 3D polyline (`8`).
    Polyline3d,
    /// 3D NURBS/B-spline (`9`).
    Spline,
    /// Single-line text (`10`).
    Text,
    /// Multi-line text (`11`).
    MText,
    /// Block insertion / MINSERT (`12`).
    BlockInsert,
    /// Dimension annotation (`13`, v0.2).
    Dimension,
    /// PaperSpace floating viewport (`14`, v0.2).
    Viewport,
    /// Infinite half-line ray (`15`, v0.2).
    Ray,
    /// Infinite construction line (`16`, v0.2).
    XLine,
    /// Classic leader annotation (`17`, v0.2).
    Leader,
    /// Multi-leader annotation (`18`, v0.2).
    MLeader,
    /// Grid table (`19`, v0.2).
    Table,
}

impl EntityKind {
    /// Converts this [`EntityKind`] to its wire `u8` tag.
    #[must_use]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::LwPolyline => 1,
            Self::Hatch => 2,
            Self::Point => 3,
            Self::Line => 4,
            Self::Circle => 5,
            Self::Arc => 6,
            Self::Ellipse => 7,
            Self::Polyline3d => 8,
            Self::Spline => 9,
            Self::Text => 10,
            Self::MText => 11,
            Self::BlockInsert => 12,
            Self::Dimension => 13,
            Self::Viewport => 14,
            Self::Ray => 15,
            Self::XLine => 16,
            Self::Leader => 17,
            Self::MLeader => 18,
            Self::Table => 19,
        }
    }

    /// Decodes a wire `u8` tag into an [`EntityKind`].
    pub const fn from_u8(value: u8) -> Result<Self> {
        match value {
            1 => Ok(Self::LwPolyline),
            2 => Ok(Self::Hatch),
            3 => Ok(Self::Point),
            4 => Ok(Self::Line),
            5 => Ok(Self::Circle),
            6 => Ok(Self::Arc),
            7 => Ok(Self::Ellipse),
            8 => Ok(Self::Polyline3d),
            9 => Ok(Self::Spline),
            10 => Ok(Self::Text),
            11 => Ok(Self::MText),
            12 => Ok(Self::BlockInsert),
            13 => Ok(Self::Dimension),
            14 => Ok(Self::Viewport),
            15 => Ok(Self::Ray),
            16 => Ok(Self::XLine),
            17 => Ok(Self::Leader),
            18 => Ok(Self::MLeader),
            19 => Ok(Self::Table),
            _ => Err(Error::InvalidData("unknown entity kind tag")),
        }
    }

    /// Returns `true` for v0.2 extended entity kinds (`13..=19`).
    #[must_use]
    pub const fn is_v02(self) -> bool {
        self.to_u8() >= 13
    }
}

/// Explicit spatial classification for an entity (finite [`Aabb3`] vs. unbounded ray/xline).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SpatialBounds {
    /// Finite world-space axis-aligned bounding box.
    Finite(Aabb3),
    /// Unbounded entity (`Ray` or `XLine`) with a finite WCS anchor point (`origin`).
    Unbounded {
        /// Finite WCS anchor point (never `NaN` or `Infinity`).
        anchor: [f64; 3],
    },
}

/// Sub-element locator for a native v0.2 [`AssociativeAnchor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubElementRef {
    /// Whole target entity (`tag = 0`).
    WholeEntity,
    /// Indexed vertex on the target entity (`tag = 1`).
    Vertex(u32),
    /// Indexed edge/segment on the target entity (`tag = 2`).
    Edge(u32),
    /// Arc or circle center (`tag = 3`).
    ArcCenter,
    /// Arc start point (`tag = 4`).
    ArcStart,
    /// Arc end point (`tag = 5`).
    ArcEnd,
    /// Indexed segment midpoint (`tag = 6`).
    Midpoint(u32),
    /// Extension-defined sub-element (`tag = 7`).
    Custom {
        /// Domain-specific sub-element kind tag.
        kind: u16,
        /// Sub-element index.
        index: u32,
    },
}

/// Single associative anchor referencing a target entity (or sub-element) with fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AssociativeAnchor {
    /// Persistent target entity identifier.
    pub target_id: EntityId,
    /// Sub-element on the target entity.
    pub sub_element: SubElementRef,
    /// Canonical `xxHash3-64` fingerprint of the target entity at last sync.
    pub target_fingerprint: u64,
}

/// Native v0.2 associativity binding stored on `Dimension`, `Leader`, and `MLeader` entities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssociativeBinding {
    /// Target anchors (must be non-empty).
    pub anchors: Vec<AssociativeAnchor>,
    /// Policy applied when any anchored target is deleted.
    pub on_delete: OnDeletePolicy,
    /// Policy applied when any anchored target's geometry changes.
    pub on_target_modify: OnTargetModifyPolicy,
}

impl AssociativeBinding {
    /// Validates structural invariants on this [`AssociativeBinding`].
    pub fn validate(&self) -> Result<()> {
        if self.anchors.is_empty() {
            return Err(Error::InvalidData(
                "associative binding must have at least one anchor",
            ));
        }
        if self.anchors.len() > MAX_ASSOCIATIVE_ANCHORS {
            return Err(Error::BudgetExceeded {
                resource: "associative_anchors",
                limit: MAX_ASSOCIATIVE_ANCHORS as u64,
                requested: self.anchors.len() as u64,
            });
        }
        for anchor in &self.anchors {
            let _ = EntityId::new(anchor.target_id.0)?;
        }
        Ok(())
    }
}

/// Typed geometry variants for [`EntityGeometry::Dimension`].
#[derive(Debug, Clone, PartialEq)]
pub enum DimensionKind {
    /// Rotated/linear dimension (`tag = 0`).
    Linear {
        /// First extension line origin in WCS.
        def_point_1: [f64; 3],
        /// Second extension line origin in WCS.
        def_point_2: [f64; 3],
        /// Dimension line location point in WCS.
        dim_line_point: [f64; 3],
        /// Dimension line rotation in OCS radians.
        rotation: f64,
        /// Extension line oblique angle in radians.
        oblique_angle: f64,
    },
    /// Aligned linear dimension (`tag = 1`).
    Aligned {
        /// First extension line origin in WCS.
        def_point_1: [f64; 3],
        /// Second extension line origin in WCS.
        def_point_2: [f64; 3],
        /// Dimension line location point in WCS.
        dim_line_point: [f64; 3],
        /// Extension line oblique angle in radians.
        oblique_angle: f64,
    },
    /// Two-line angular dimension (`tag = 2`).
    Angular {
        /// First line start point in WCS.
        line1_start: [f64; 3],
        /// First line end point in WCS.
        line1_end: [f64; 3],
        /// Second line start point in WCS.
        line2_start: [f64; 3],
        /// Second line end point in WCS.
        line2_end: [f64; 3],
        /// Dimension arc location point in WCS.
        arc_point: [f64; 3],
    },
    /// Three-point angular dimension (`tag = 3`).
    Angular3P {
        /// Angle vertex in WCS.
        vertex: [f64; 3],
        /// First leg point in WCS.
        point_1: [f64; 3],
        /// Second leg point in WCS.
        point_2: [f64; 3],
        /// Dimension arc location point in WCS.
        arc_point: [f64; 3],
    },
    /// Diametric dimension (`tag = 4`).
    Diameter {
        /// First chord point on circle/arc in WCS.
        chord_point_1: [f64; 3],
        /// Second chord point on circle/arc in WCS.
        chord_point_2: [f64; 3],
        /// Leader length from chord point.
        leader_length: f64,
    },
    /// Radial dimension (`tag = 5`).
    Radius {
        /// Circle/arc center point in WCS.
        center: [f64; 3],
        /// Chord point on circle/arc in WCS.
        chord_point: [f64; 3],
        /// Leader length from chord point.
        leader_length: f64,
    },
    /// Ordinate dimension (`tag = 6`).
    Ordinate {
        /// Feature location point in WCS.
        feature_point: [f64; 3],
        /// Leader endpoint in WCS.
        leader_end: [f64; 3],
        /// `true` for X-datum ordinate, `false` for Y-datum ordinate.
        is_x_datum: bool,
        /// Datum origin point in WCS.
        origin: [f64; 3],
    },
    /// Arc-length dimension (`tag = 7`).
    ArcLength {
        /// Arc center point in WCS.
        center: [f64; 3],
        /// First arc point in WCS.
        point_1: [f64; 3],
        /// Second arc point in WCS.
        point_2: [f64; 3],
        /// Dimension arc location point in WCS.
        arc_point: [f64; 3],
        /// Whether this measures a partial sub-arc.
        is_partial: bool,
    },
}

/// Non-rectangular clipping boundary for a PaperSpace [`EntityGeometry::Viewport`].
#[derive(Debug, Clone, PartialEq)]
pub enum ViewportClip {
    /// References a closed planar entity in the same PaperSpace (`tag = 1`).
    EntityRef(EntityId),
    /// Self-contained closed 2D PaperSpace boundary loop (`tag = 2`, `vertices.len() >= 3`).
    InlineLoop {
        /// Planar `(x, y)` PaperSpace vertices.
        vertices: Vec<[f64; 2]>,
        /// Sparse `(vertex_index, bulge)` arc bulges (strictly ascending unique indices).
        bulges: Vec<(u32, f64)>,
    },
}

/// Per-viewport layer freeze and property overrides (sorted ascending by `layer_id`).
#[derive(Debug, Clone, PartialEq)]
pub struct ViewportLayerOverride {
    /// Overridden layer (`Hard` ref).
    pub layer_id: LayerId,
    /// Whether the layer is frozen in this viewport.
    pub frozen: bool,
    /// Optional per-viewport layer color override.
    pub color: Option<Color>,
    /// Optional per-viewport layer linetype override (`Hard` ref when `Some`).
    pub linetype_id: Option<LinetypeId>,
    /// Optional per-viewport layer lineweight override.
    pub lineweight: Option<i16>,
    /// Optional per-viewport layer transparency override.
    pub transparency: Option<u8>,
}

/// Single leader line polyline belonging to an [`MLeaderCluster`].
#[derive(Debug, Clone, PartialEq)]
pub struct MLeaderLine {
    /// WCS vertices (`>= 1` point, starting at arrowhead tip).
    pub vertices: Vec<[f64; 3]>,
}

/// Leader cluster belonging to an [`EntityGeometry::MLeader`].
#[derive(Debug, Clone, PartialEq)]
pub struct MLeaderCluster {
    /// Landing point in WCS.
    pub landing_point: [f64; 3],
    /// Dogleg direction vector in WCS.
    pub dogleg_vector: [f64; 3],
    /// Dogleg length (`>= 0.0`).
    pub dogleg_length: f64,
    /// Leader lines radiating from this cluster.
    pub lines: Vec<MLeaderLine>,
}

/// Content payload for [`EntityGeometry::MLeader`].
#[derive(Debug, Clone, PartialEq)]
pub enum MLeaderContent {
    /// No content (`tag = 0`).
    None,
    /// Multi-line text content (`tag = 1`).
    MText {
        /// Insertion position in WCS.
        position: [f64; 3],
        /// Text direction vector in WCS.
        direction: [f64; 3],
        /// Interned text string.
        text: StringId,
        /// Referenced text style (`Hard` ref).
        text_style_id: TextStyleId,
        /// Nominal text height (`>= 0.0`).
        text_height: f64,
        /// Reference rectangle width (`>= 0.0`).
        width: f64,
        /// Text rotation in radians.
        rotation: f64,
        /// Attachment point code.
        attachment: u8,
        /// Text color.
        color: Color,
    },
    /// Block content (`tag = 2`).
    Block {
        /// Referenced block definition (`Hard` ref).
        block_id: BlockId,
        /// Insertion position in WCS.
        position: [f64; 3],
        /// Block scale `[sx, sy, sz]`.
        scale: [f64; 3],
        /// Block rotation in radians.
        rotation: f64,
        /// Block color.
        color: Color,
        /// Attribute `(tag, value)` interned string pairs.
        attributes: Vec<(StringId, StringId)>,
    },
}

/// Cell content for [`TableCell`].
#[derive(Debug, Clone, PartialEq)]
pub enum TableCellContent {
    /// Empty cell (`tag = 0`).
    Empty,
    /// Text string cell (`tag = 1`).
    Text(StringId),
    /// Block cell (`tag = 2`).
    Block {
        /// Referenced block definition (`Hard` ref).
        block_id: BlockId,
        /// Block scale factor.
        scale: f64,
        /// Block rotation in radians.
        rotation: f64,
        /// Whether block auto-fits cell bounds.
        auto_fit: bool,
    },
}

/// Sparse cell record stored on [`EntityGeometry::Table`] (sorted strictly ascending by `(row, col)`).
#[derive(Debug, Clone, PartialEq)]
pub struct TableCell {
    /// Zero-based row index (`< rows`).
    pub row: u32,
    /// Zero-based column index (`< cols`).
    pub col: u32,
    /// Cell content.
    pub content: TableCellContent,
    /// Optional per-cell text style override (`Hard` ref when `Some`).
    pub text_style_id: Option<TextStyleId>,
    /// Optional per-cell text height override (`> 0.0` when `Some`).
    pub text_height: Option<f64>,
    /// Optional per-cell text color override.
    pub text_color: Option<Color>,
    /// Optional per-cell background fill color override.
    pub background_color: Option<Color>,
    /// Cell alignment (`1..=9`).
    pub alignment: u8,
    /// Content rotation in radians.
    pub rotation: f64,
    /// Optional per-cell `[horizontal, vertical]` margins (`>= 0.0`).
    pub margins: Option<[f64; 2]>,
    /// Border visibility bitmask (bits 0..3: top, right, bottom, left).
    pub border_mask: u8,
    /// Optional per-cell border color override.
    pub border_color: Option<Color>,
    /// Optional per-cell border lineweight override.
    pub border_lineweight: Option<i16>,
}

/// Rectangular merged cell range on [`EntityGeometry::Table`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TableCellMerge {
    /// Inclusive top row index (`<= bottom_row`).
    pub top_row: u32,
    /// Inclusive bottom row index (`< rows`).
    pub bottom_row: u32,
    /// Inclusive left column index (`<= right_col`).
    pub left_col: u32,
    /// Inclusive right column index (`< cols`).
    pub right_col: u32,
}

/// Single 2D boundary loop belonging to a [`EntityGeometry::Hatch`].
#[derive(Debug, Clone, PartialEq)]
pub struct HatchLoop {
    /// Planar `(x, y)` boundary vertices.
    pub vertices: Vec<[f64; 2]>,
    /// Sparse `(vertex_index, bulge)` arc bulges.
    pub bulges: Vec<(u32, f64)>,
}

/// Geometry payload for all 12 core CADF v0.1 entity kinds.
#[derive(Debug, Clone, PartialEq)]
pub enum EntityGeometry {
    /// 2D planar lightweight polyline stored in 2D `(x, y)` SoA columns + scalar `elevation`.
    LwPolyline {
        /// Planar `(x, y)` vertices.
        vertices: Vec<[f64; 2]>,
        /// Sparse `(vertex_index, bulge)` values.
        bulges: Vec<(u32, f64)>,
        /// Sparse `(vertex_index, start_width, end_width)` values.
        widths: Vec<(u32, f64, f64)>,
        /// Whether the polyline closes from last vertex back to first.
        closed: bool,
        /// Planar Z elevation in OCS.
        elevation: f64,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// 2D planar hatch stored in 2D `(x, y)` SoA columns + scalar `elevation`.
    Hatch {
        /// Closed boundary loops.
        loops: Vec<HatchLoop>,
        /// Interned hatch pattern name.
        pattern_name: StringId,
        /// Whether this hatch is a solid fill.
        solid: bool,
        /// Pattern rotation angle in radians.
        angle: f64,
        /// Pattern scale factor.
        scale: f64,
        /// Planar Z elevation in OCS.
        elevation: f64,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// 3D point entity.
    Point([f64; 3]),
    /// 3D line segment.
    Line {
        /// Start point `[x, y, z]`.
        start: [f64; 3],
        /// End point `[x, y, z]`.
        end: [f64; 3],
    },
    /// 3D circle.
    Circle {
        /// Center point `[x, y, z]`.
        center: [f64; 3],
        /// Circle radius (`>= 0.0`).
        radius: f64,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// 3D circular arc.
    Arc {
        /// Center point `[x, y, z]`.
        center: [f64; 3],
        /// Arc radius (`>= 0.0`).
        radius: f64,
        /// Start angle in radians CCW.
        start_angle: f64,
        /// End angle in radians CCW.
        end_angle: f64,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// 3D ellipse.
    Ellipse {
        /// Center point `[x, y, z]`.
        center: [f64; 3],
        /// Major axis vector relative to center.
        major_axis: [f64; 3],
        /// Ratio of minor axis length to major axis length (`>= 0.0`).
        minor_ratio: f64,
        /// Start parameter in radians.
        start_param: f64,
        /// End parameter in radians.
        end_param: f64,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// 3D polyline.
    Polyline3d {
        /// 3D vertices `[x, y, z]`.
        vertices: Vec<[f64; 3]>,
        /// Whether the polyline is closed.
        closed: bool,
    },
    /// 3D NURBS/B-spline with degree capped at [`MAX_SPLINE_DEGREE`].
    Spline {
        /// Polynomial degree (`1..=64`).
        degree: u16,
        /// Knot vector.
        knots: Vec<f64>,
        /// 3D control points.
        control_points: Vec<[f64; 3]>,
        /// Optional rational weights (empty for non-rational, or same length as `control_points`).
        weights: Vec<f64>,
        /// Whether the spline is closed/periodic.
        closed: bool,
    },
    /// Single-line text annotation.
    Text {
        /// Primary insertion point.
        position: [f64; 3],
        /// Optional secondary alignment point.
        align_point: Option<[f64; 3]>,
        /// Text height (`>= 0.0`).
        height: f64,
        /// Rotation angle in radians.
        rotation: f64,
        /// Interned text string.
        text: StringId,
        /// Referenced text style.
        style_id: TextStyleId,
        /// Horizontal alignment code.
        h_align: u8,
        /// Vertical alignment code.
        v_align: u8,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// Multi-line text annotation.
    MText {
        /// Insertion point.
        position: [f64; 3],
        /// Reference column width (`>= 0.0`).
        width: f64,
        /// Nominal text height (`>= 0.0`).
        height: f64,
        /// Rotation angle in radians.
        rotation: f64,
        /// Interned text string.
        text: StringId,
        /// Referenced text style.
        style_id: TextStyleId,
        /// Attachment point code.
        attachment: u8,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// Block insertion / rectangular array (`MINSERT`).
    BlockInsert {
        /// Referenced block definition.
        block_id: BlockId,
        /// Insertion point.
        position: [f64; 3],
        /// Non-uniform scale factors `[sx, sy, sz]`.
        scale: [f64; 3],
        /// Rotation angle in radians.
        rotation: f64,
        /// Array row count (`>= 1` for single insert).
        rows: u16,
        /// Array column count (`>= 1` for single insert).
        cols: u16,
        /// Row spacing distance.
        row_spacing: f64,
        /// Column spacing distance.
        col_spacing: f64,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// Dimension annotation (v0.2, `tag = 13`).
    Dimension {
        /// Referenced dimension style (`Hard` ref).
        dim_style_id: DimStyleId,
        /// Compact bitmask per-entity style overrides.
        overrides: DimStyleOverrides,
        /// Typed dimension geometry variant.
        kind: DimensionKind,
        /// Optional dimension text midpoint in WCS.
        text_midpoint: Option<[f64; 3]>,
        /// Optional explicit text override string (`None` = use computed measurement).
        text_override: Option<StringId>,
        /// Text rotation in OCS radians.
        text_rotation: f64,
        /// Attachment point (`1..=9`).
        attachment_point: u8,
        /// Optional cached actual measurement value.
        actual_measurement: Option<f64>,
        /// Optional associative anonymous dimension block (`Hard` ref when `Some`).
        assoc_block_id: Option<BlockId>,
        /// Optional native v0.2 associative binding.
        associative: Option<AssociativeBinding>,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// PaperSpace floating viewport (v0.2, `tag = 14`).
    Viewport {
        /// PaperSpace center point in WCS.
        center: [f64; 3],
        /// PaperSpace frame width (`> 0.0`).
        width: f64,
        /// PaperSpace frame height (`> 0.0`).
        height: f64,
        /// DCS 2D view center offset.
        view_center: [f64; 2],
        /// ModelSpace WCS camera target.
        view_target: [f64; 3],
        /// ModelSpace WCS view direction (non-zero finite).
        view_direction: [f64; 3],
        /// ModelSpace view height in DCS (`> 0.0`).
        view_height: f64,
        /// DCS view twist angle in radians.
        twist_angle: f64,
        /// Perspective lens length in mm (`> 0.0`, default `50.0`).
        lens_length: f64,
        /// Front clipping plane distance.
        front_clip_z: f64,
        /// Back clipping plane distance.
        back_clip_z: f64,
        /// PaperSpace viewport number (`0` unassigned or `>= 2`; `1` is reserved for synthetic overall).
        viewport_number: i16,
        /// Bitflags (`VIEWPORT_FLAG_*`).
        status_flags: u32,
        /// Optional non-rectangular clipping boundary.
        clip: Option<ViewportClip>,
        /// Per-viewport layer overrides sorted strictly ascending by `layer_id`.
        layer_overrides: Vec<ViewportLayerOverride>,
    },
    /// Infinite half-line ray (v0.2, `tag = 15`, unbounded Tier 0).
    Ray {
        /// WCS origin point.
        origin: [f64; 3],
        /// Non-zero WCS direction vector.
        direction: [f64; 3],
    },
    /// Infinite construction line (v0.2, `tag = 16`, unbounded Tier 0).
    XLine {
        /// WCS anchor point on the line.
        origin: [f64; 3],
        /// Non-zero WCS direction vector.
        direction: [f64; 3],
    },
    /// Classic leader annotation (v0.2, `tag = 17`).
    Leader {
        /// WCS leader vertices (`>= 2` points).
        vertices: Vec<[f64; 3]>,
        /// Referenced dimension style (`Hard` ref).
        dim_style_id: DimStyleId,
        /// Compact bitmask per-entity style overrides.
        overrides: DimStyleOverrides,
        /// Optional attached annotation entity (`Hard` ref when `Some`).
        annotation_ref: Option<EntityId>,
        /// Annotation type (`0 = Text`, `1 = Tolerance`, `2 = Block`, `3 = None`).
        annotation_type: u8,
        /// Whether arrowhead is enabled.
        arrowhead_enabled: bool,
        /// Whether hookline is enabled.
        hookline_enabled: bool,
        /// Hookline direction relative to horizontal direction.
        hookline_positive_x: bool,
        /// `true` for spline leader path, `false` for straight segments.
        spline_path: bool,
        /// Horizontal direction vector in WCS.
        horizontal_dir: [f64; 3],
        /// Associated annotation text height (`>= 0.0`).
        text_height: f64,
        /// Associated annotation text width (`>= 0.0`).
        text_width: f64,
        /// Optional native v0.2 associative binding.
        associative: Option<AssociativeBinding>,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// Multi-leader annotation (v0.2, `tag = 18`).
    MLeader {
        /// Referenced multi-leader style (`Hard` ref).
        style_id: MLeaderStyleId,
        /// Leader clusters.
        leader_clusters: Vec<MLeaderCluster>,
        /// MLeader content (`None`, `MText`, or `Block`).
        content: MLeaderContent,
        /// Overall scale (`> 0.0`).
        scale: f64,
        /// Leader type (`0 = None`, `1 = Straight`, `2 = Spline`).
        leader_type: u8,
        /// Whether landing is enabled.
        enable_landing: bool,
        /// Whether dogleg is enabled.
        enable_dogleg: bool,
        /// Optional native v0.2 associative binding.
        associative: Option<AssociativeBinding>,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
    /// Grid table (v0.2, `tag = 19`).
    Table {
        /// Referenced table style (`Hard` ref).
        style_id: TableStyleId,
        /// WCS insertion corner point.
        position: [f64; 3],
        /// WCS horizontal direction vector (non-zero finite).
        direction: [f64; 3],
        /// Number of rows (`>= 1`, `rows * cols <= 1_000_000`).
        rows: u32,
        /// Number of columns (`>= 1`, `rows * cols <= 1_000_000`).
        cols: u32,
        /// Row heights (`len == rows`, each `> 0.0`).
        row_heights: Vec<f64>,
        /// Column widths (`len == cols`, each `> 0.0`).
        col_widths: Vec<f64>,
        /// Flow direction (`0 = Down`, `1 = Up`).
        flow_direction: u8,
        /// Sparse cells sorted strictly ascending by `(row, col)`.
        cells: Vec<TableCell>,
        /// Merged cell ranges.
        merges: Vec<TableCellMerge>,
        /// Sparse extrusion normal (`None` represents default `(0, 0, 1)`).
        extrusion: Option<[f64; 3]>,
    },
}

impl EntityGeometry {
    /// Returns the [`EntityKind`] discriminant for this geometry.
    #[must_use]
    pub const fn kind(&self) -> EntityKind {
        match self {
            Self::LwPolyline { .. } => EntityKind::LwPolyline,
            Self::Hatch { .. } => EntityKind::Hatch,
            Self::Point(_) => EntityKind::Point,
            Self::Line { .. } => EntityKind::Line,
            Self::Circle { .. } => EntityKind::Circle,
            Self::Arc { .. } => EntityKind::Arc,
            Self::Ellipse { .. } => EntityKind::Ellipse,
            Self::Polyline3d { .. } => EntityKind::Polyline3d,
            Self::Spline { .. } => EntityKind::Spline,
            Self::Text { .. } => EntityKind::Text,
            Self::MText { .. } => EntityKind::MText,
            Self::BlockInsert { .. } => EntityKind::BlockInsert,
            Self::Dimension { .. } => EntityKind::Dimension,
            Self::Viewport { .. } => EntityKind::Viewport,
            Self::Ray { .. } => EntityKind::Ray,
            Self::XLine { .. } => EntityKind::XLine,
            Self::Leader { .. } => EntityKind::Leader,
            Self::MLeader { .. } => EntityKind::MLeader,
            Self::Table { .. } => EntityKind::Table,
        }
    }

    /// Returns `true` for unbounded geometry kinds (`Ray`, `XLine`).
    #[must_use]
    pub const fn is_unbounded(&self) -> bool {
        matches!(self, Self::Ray { .. } | Self::XLine { .. })
    }

    /// Returns the normalized sparse extrusion normal (`None` if default `(0, 0, 1)`).
    #[must_use]
    pub fn extrusion(&self) -> Option<[f64; 3]> {
        let raw = match self {
            Self::LwPolyline { extrusion, .. }
            | Self::Hatch { extrusion, .. }
            | Self::Circle { extrusion, .. }
            | Self::Arc { extrusion, .. }
            | Self::Ellipse { extrusion, .. }
            | Self::Text { extrusion, .. }
            | Self::MText { extrusion, .. }
            | Self::BlockInsert { extrusion, .. }
            | Self::Dimension { extrusion, .. }
            | Self::Leader { extrusion, .. }
            | Self::MLeader { extrusion, .. }
            | Self::Table { extrusion, .. } => *extrusion,
            Self::Point(_)
            | Self::Line { .. }
            | Self::Polyline3d { .. }
            | Self::Spline { .. }
            | Self::Viewport { .. }
            | Self::Ray { .. }
            | Self::XLine { .. } => None,
        };
        normalize_extrusion(raw)
    }

    /// Validates all numeric finiteness and structural invariants of this geometry.
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::LwPolyline {
                vertices,
                bulges,
                widths,
                elevation,
                extrusion,
                ..
            } => {
                if vertices.is_empty() {
                    return Err(Error::InvalidData("lwpolyline must have >= 1 vertex"));
                }
                for &v in vertices {
                    validate_finite_point2(v, "lwpolyline.vertex")?;
                }
                validate_finite_f64(*elevation, "lwpolyline.elevation")?;
                validate_sparse_extrusion(*extrusion)?;
                for &(idx, bulge) in bulges {
                    if (idx as usize) >= vertices.len() {
                        return Err(Error::InvalidData("lwpolyline bulge index out of bounds"));
                    }
                    validate_finite_f64(bulge, "lwpolyline.bulge")?;
                }
                for &(idx, sw, ew) in widths {
                    if (idx as usize) >= vertices.len() {
                        return Err(Error::InvalidData("lwpolyline width index out of bounds"));
                    }
                    validate_finite_f64(sw, "lwpolyline.start_width")?;
                    validate_finite_f64(ew, "lwpolyline.end_width")?;
                    if sw < 0.0 || ew < 0.0 {
                        return Err(Error::InvalidData("lwpolyline width must be >= 0"));
                    }
                }
            }
            Self::Hatch {
                loops,
                angle,
                scale,
                elevation,
                extrusion,
                ..
            } => {
                if loops.is_empty() {
                    return Err(Error::InvalidData("hatch must have >= 1 loop"));
                }
                if loops.len() > MAX_HATCH_LOOPS {
                    return Err(Error::BudgetExceeded {
                        resource: "hatch_loops",
                        limit: MAX_HATCH_LOOPS as u64,
                        requested: loops.len() as u64,
                    });
                }
                for l in loops {
                    if l.vertices.is_empty() {
                        return Err(Error::InvalidData("hatch loop must have >= 1 vertex"));
                    }
                    for &v in &l.vertices {
                        validate_finite_point2(v, "hatch.vertex")?;
                    }
                    for &(idx, bulge) in &l.bulges {
                        if (idx as usize) >= l.vertices.len() {
                            return Err(Error::InvalidData("hatch bulge index out of bounds"));
                        }
                        validate_finite_f64(bulge, "hatch.bulge")?;
                    }
                }
                validate_finite_f64(*angle, "hatch.angle")?;
                validate_finite_f64(*scale, "hatch.scale")?;
                validate_finite_f64(*elevation, "hatch.elevation")?;
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::Point(p) => {
                validate_finite_point3(*p, "point.coords")?;
            }
            Self::Line { start, end } => {
                validate_finite_point3(*start, "line.start")?;
                validate_finite_point3(*end, "line.end")?;
            }
            Self::Circle {
                center,
                radius,
                extrusion,
            } => {
                validate_finite_point3(*center, "circle.center")?;
                validate_finite_f64(*radius, "circle.radius")?;
                if *radius < 0.0 {
                    return Err(Error::InvalidData("circle.radius must be >= 0"));
                }
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::Arc {
                center,
                radius,
                start_angle,
                end_angle,
                extrusion,
            } => {
                validate_finite_point3(*center, "arc.center")?;
                validate_finite_f64(*radius, "arc.radius")?;
                if *radius < 0.0 {
                    return Err(Error::InvalidData("arc.radius must be >= 0"));
                }
                validate_finite_f64(*start_angle, "arc.start_angle")?;
                validate_finite_f64(*end_angle, "arc.end_angle")?;
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::Ellipse {
                center,
                major_axis,
                minor_ratio,
                start_param,
                end_param,
                extrusion,
            } => {
                validate_finite_point3(*center, "ellipse.center")?;
                validate_finite_point3(*major_axis, "ellipse.major_axis")?;
                validate_finite_f64(*minor_ratio, "ellipse.minor_ratio")?;
                if *minor_ratio < 0.0 {
                    return Err(Error::InvalidData("ellipse.minor_ratio must be >= 0"));
                }
                validate_finite_f64(*start_param, "ellipse.start_param")?;
                validate_finite_f64(*end_param, "ellipse.end_param")?;
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::Polyline3d { vertices, .. } => {
                if vertices.is_empty() {
                    return Err(Error::InvalidData("polyline3d must have >= 1 vertex"));
                }
                for &v in vertices {
                    validate_finite_point3(v, "polyline3d.vertex")?;
                }
            }
            Self::Spline {
                degree,
                knots,
                control_points,
                weights,
                ..
            } => {
                if *degree == 0 || *degree > MAX_SPLINE_DEGREE {
                    return Err(Error::InvalidData("spline degree out of range 1..=64"));
                }
                if control_points.is_empty() {
                    return Err(Error::InvalidData("spline must have >= 1 control point"));
                }
                if knots.len() > MAX_SPLINE_KNOTS {
                    return Err(Error::BudgetExceeded {
                        resource: "spline_knots",
                        limit: MAX_SPLINE_KNOTS as u64,
                        requested: knots.len() as u64,
                    });
                }
                for &k in knots {
                    validate_finite_f64(k, "spline.knot")?;
                }
                for &cp in control_points {
                    validate_finite_point3(cp, "spline.control_point")?;
                }
                if !weights.is_empty() && weights.len() != control_points.len() {
                    return Err(Error::InvalidData(
                        "spline weights length must be 0 or match control_points",
                    ));
                }
                for &w in weights {
                    validate_finite_f64(w, "spline.weight")?;
                    if w <= 0.0 {
                        return Err(Error::InvalidData("spline weight must be > 0"));
                    }
                }
            }
            Self::Text {
                position,
                align_point,
                height,
                rotation,
                extrusion,
                ..
            } => {
                validate_finite_point3(*position, "text.position")?;
                if let Some(ap) = align_point {
                    validate_finite_point3(*ap, "text.align_point")?;
                }
                validate_finite_f64(*height, "text.height")?;
                if *height < 0.0 {
                    return Err(Error::InvalidData("text.height must be >= 0"));
                }
                validate_finite_f64(*rotation, "text.rotation")?;
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::MText {
                position,
                width,
                height,
                rotation,
                extrusion,
                ..
            } => {
                validate_finite_point3(*position, "mtext.position")?;
                validate_finite_f64(*width, "mtext.width")?;
                validate_finite_f64(*height, "mtext.height")?;
                if *width < 0.0 || *height < 0.0 {
                    return Err(Error::InvalidData("mtext width/height must be >= 0"));
                }
                validate_finite_f64(*rotation, "mtext.rotation")?;
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::BlockInsert {
                position,
                scale,
                rotation,
                row_spacing,
                col_spacing,
                extrusion,
                ..
            } => {
                validate_finite_point3(*position, "block_insert.position")?;
                validate_finite_point3(*scale, "block_insert.scale")?;
                validate_finite_f64(*rotation, "block_insert.rotation")?;
                validate_finite_f64(*row_spacing, "block_insert.row_spacing")?;
                validate_finite_f64(*col_spacing, "block_insert.col_spacing")?;
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::Dimension {
                overrides,
                kind,
                text_midpoint,
                text_rotation,
                attachment_point,
                actual_measurement,
                associative,
                extrusion,
                ..
            } => {
                overrides.validate()?;
                match kind {
                    DimensionKind::Linear {
                        def_point_1,
                        def_point_2,
                        dim_line_point,
                        rotation,
                        oblique_angle,
                    } => {
                        validate_finite_point3(*def_point_1, "dimension.def_point_1")?;
                        validate_finite_point3(*def_point_2, "dimension.def_point_2")?;
                        validate_finite_point3(*dim_line_point, "dimension.dim_line_point")?;
                        validate_finite_f64(*rotation, "dimension.rotation")?;
                        validate_finite_f64(*oblique_angle, "dimension.oblique_angle")?;
                    }
                    DimensionKind::Aligned {
                        def_point_1,
                        def_point_2,
                        dim_line_point,
                        oblique_angle,
                    } => {
                        validate_finite_point3(*def_point_1, "dimension.def_point_1")?;
                        validate_finite_point3(*def_point_2, "dimension.def_point_2")?;
                        validate_finite_point3(*dim_line_point, "dimension.dim_line_point")?;
                        validate_finite_f64(*oblique_angle, "dimension.oblique_angle")?;
                    }
                    DimensionKind::Angular {
                        line1_start,
                        line1_end,
                        line2_start,
                        line2_end,
                        arc_point,
                    } => {
                        validate_finite_point3(*line1_start, "dimension.line1_start")?;
                        validate_finite_point3(*line1_end, "dimension.line1_end")?;
                        validate_finite_point3(*line2_start, "dimension.line2_start")?;
                        validate_finite_point3(*line2_end, "dimension.line2_end")?;
                        validate_finite_point3(*arc_point, "dimension.arc_point")?;
                    }
                    DimensionKind::Angular3P {
                        vertex,
                        point_1,
                        point_2,
                        arc_point,
                    } => {
                        validate_finite_point3(*vertex, "dimension.vertex")?;
                        validate_finite_point3(*point_1, "dimension.point_1")?;
                        validate_finite_point3(*point_2, "dimension.point_2")?;
                        validate_finite_point3(*arc_point, "dimension.arc_point")?;
                    }
                    DimensionKind::Diameter {
                        chord_point_1,
                        chord_point_2,
                        leader_length,
                    } => {
                        validate_finite_point3(*chord_point_1, "dimension.chord_point_1")?;
                        validate_finite_point3(*chord_point_2, "dimension.chord_point_2")?;
                        validate_finite_f64(*leader_length, "dimension.leader_length")?;
                    }
                    DimensionKind::Radius {
                        center,
                        chord_point,
                        leader_length,
                    } => {
                        validate_finite_point3(*center, "dimension.center")?;
                        validate_finite_point3(*chord_point, "dimension.chord_point")?;
                        validate_finite_f64(*leader_length, "dimension.leader_length")?;
                    }
                    DimensionKind::Ordinate {
                        feature_point,
                        leader_end,
                        origin,
                        ..
                    } => {
                        validate_finite_point3(*feature_point, "dimension.feature_point")?;
                        validate_finite_point3(*leader_end, "dimension.leader_end")?;
                        validate_finite_point3(*origin, "dimension.origin")?;
                    }
                    DimensionKind::ArcLength {
                        center,
                        point_1,
                        point_2,
                        arc_point,
                        ..
                    } => {
                        validate_finite_point3(*center, "dimension.center")?;
                        validate_finite_point3(*point_1, "dimension.point_1")?;
                        validate_finite_point3(*point_2, "dimension.point_2")?;
                        validate_finite_point3(*arc_point, "dimension.arc_point")?;
                    }
                }
                if let Some(mp) = text_midpoint {
                    validate_finite_point3(*mp, "dimension.text_midpoint")?;
                }
                validate_finite_f64(*text_rotation, "dimension.text_rotation")?;
                if *attachment_point < 1 || *attachment_point > 9 {
                    return Err(Error::InvalidData(
                        "dimension.attachment_point must be in 1..=9",
                    ));
                }
                if let Some(m) = actual_measurement {
                    validate_finite_f64(*m, "dimension.actual_measurement")?;
                }
                if let Some(assoc) = associative {
                    assoc.validate()?;
                }
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::Viewport {
                center,
                width,
                height,
                view_center,
                view_target,
                view_direction,
                view_height,
                twist_angle,
                lens_length,
                front_clip_z,
                back_clip_z,
                viewport_number,
                clip,
                layer_overrides,
                ..
            } => {
                validate_finite_point3(*center, "viewport.center")?;
                validate_finite_f64(*width, "viewport.width")?;
                validate_finite_f64(*height, "viewport.height")?;
                if *width <= 0.0 || *height <= 0.0 {
                    return Err(Error::InvalidData("viewport width and height must be > 0"));
                }
                validate_finite_point2(*view_center, "viewport.view_center")?;
                validate_finite_point3(*view_target, "viewport.view_target")?;
                validate_nonzero_dir3(*view_direction, "viewport.view_direction")?;
                validate_finite_f64(*view_height, "viewport.view_height")?;
                if *view_height <= 0.0 {
                    return Err(Error::InvalidData("viewport.view_height must be > 0"));
                }
                validate_finite_f64(*twist_angle, "viewport.twist_angle")?;
                validate_finite_f64(*lens_length, "viewport.lens_length")?;
                if *lens_length <= 0.0 {
                    return Err(Error::InvalidData("viewport.lens_length must be > 0"));
                }
                validate_finite_f64(*front_clip_z, "viewport.front_clip_z")?;
                validate_finite_f64(*back_clip_z, "viewport.back_clip_z")?;
                if *viewport_number != 0 && *viewport_number < 2 {
                    return Err(Error::InvalidData(
                        "viewport.viewport_number must be 0 or >= 2 (1 is reserved for overall viewport)",
                    ));
                }
                if let Some(c) = clip {
                    match c {
                        ViewportClip::EntityRef(id) => {
                            let _ = EntityId::new(id.0)?;
                        }
                        ViewportClip::InlineLoop { vertices, bulges } => {
                            if vertices.len() < 3 {
                                return Err(Error::InvalidData(
                                    "viewport inline clip loop must have >= 3 vertices",
                                ));
                            }
                            for &v in vertices {
                                validate_finite_point2(v, "viewport.clip.vertex")?;
                            }
                            let mut prev_idx: Option<u32> = None;
                            for &(idx, bulge) in bulges {
                                if (idx as usize) >= vertices.len() {
                                    return Err(Error::InvalidData(
                                        "viewport clip bulge index out of bounds",
                                    ));
                                }
                                if let Some(p) = prev_idx {
                                    if idx <= p {
                                        return Err(Error::InvalidData(
                                            "viewport clip bulge indices must be strictly ascending",
                                        ));
                                    }
                                }
                                prev_idx = Some(idx);
                                validate_finite_f64(bulge, "viewport.clip.bulge")?;
                            }
                        }
                    }
                }
                if layer_overrides.len() > MAX_VIEWPORT_LAYER_OVERRIDES {
                    return Err(Error::BudgetExceeded {
                        resource: "viewport_layer_overrides",
                        limit: MAX_VIEWPORT_LAYER_OVERRIDES as u64,
                        requested: layer_overrides.len() as u64,
                    });
                }
                let mut prev_layer: Option<LayerId> = None;
                for ovr in layer_overrides {
                    if let Some(prev) = prev_layer {
                        if ovr.layer_id <= prev {
                            return Err(Error::InvalidData(
                                "viewport.layer_overrides must be sorted strictly ascending by layer_id",
                            ));
                        }
                    }
                    prev_layer = Some(ovr.layer_id);
                }
            }
            Self::Ray { origin, direction } | Self::XLine { origin, direction } => {
                validate_finite_point3(*origin, "unbounded.origin")?;
                validate_nonzero_dir3(*direction, "unbounded.direction")?;
            }
            Self::Leader {
                vertices,
                overrides,
                annotation_ref,
                annotation_type,
                horizontal_dir,
                text_height,
                text_width,
                associative,
                extrusion,
                ..
            } => {
                if vertices.len() < 2 {
                    return Err(Error::InvalidData("leader must have >= 2 vertices"));
                }
                for &v in vertices {
                    validate_finite_point3(v, "leader.vertex")?;
                }
                overrides.validate()?;
                if let Some(id) = annotation_ref {
                    let _ = EntityId::new(id.0)?;
                }
                if *annotation_type > 3 {
                    return Err(Error::InvalidData(
                        "leader.annotation_type must be in 0..=3",
                    ));
                }
                validate_finite_point3(*horizontal_dir, "leader.horizontal_dir")?;
                validate_finite_f64(*text_height, "leader.text_height")?;
                validate_finite_f64(*text_width, "leader.text_width")?;
                if *text_height < 0.0 || *text_width < 0.0 {
                    return Err(Error::InvalidData(
                        "leader text_height/text_width must be >= 0",
                    ));
                }
                if let Some(assoc) = associative {
                    assoc.validate()?;
                }
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::MLeader {
                leader_clusters,
                content,
                scale,
                leader_type,
                associative,
                extrusion,
                ..
            } => {
                if leader_clusters.len() > MAX_MLEADER_CLUSTERS {
                    return Err(Error::BudgetExceeded {
                        resource: "mleader_clusters",
                        limit: MAX_MLEADER_CLUSTERS as u64,
                        requested: leader_clusters.len() as u64,
                    });
                }
                for cluster in leader_clusters {
                    validate_finite_point3(cluster.landing_point, "mleader.landing_point")?;
                    validate_finite_point3(cluster.dogleg_vector, "mleader.dogleg_vector")?;
                    validate_finite_f64(cluster.dogleg_length, "mleader.dogleg_length")?;
                    if cluster.dogleg_length < 0.0 {
                        return Err(Error::InvalidData("mleader.dogleg_length must be >= 0"));
                    }
                    if cluster.lines.len() > MAX_MLEADER_LINES {
                        return Err(Error::BudgetExceeded {
                            resource: "mleader_lines",
                            limit: MAX_MLEADER_LINES as u64,
                            requested: cluster.lines.len() as u64,
                        });
                    }
                    for line in &cluster.lines {
                        if line.vertices.is_empty() {
                            return Err(Error::InvalidData("mleader line must have >= 1 vertex"));
                        }
                        for &v in &line.vertices {
                            validate_finite_point3(v, "mleader.line.vertex")?;
                        }
                    }
                }
                match content {
                    MLeaderContent::None => {}
                    MLeaderContent::MText {
                        position,
                        direction,
                        text_height,
                        width,
                        rotation,
                        ..
                    } => {
                        validate_finite_point3(*position, "mleader.mtext.position")?;
                        validate_finite_point3(*direction, "mleader.mtext.direction")?;
                        validate_finite_f64(*text_height, "mleader.mtext.text_height")?;
                        validate_finite_f64(*width, "mleader.mtext.width")?;
                        if *text_height < 0.0 || *width < 0.0 {
                            return Err(Error::InvalidData(
                                "mleader mtext text_height/width must be >= 0",
                            ));
                        }
                        validate_finite_f64(*rotation, "mleader.mtext.rotation")?;
                    }
                    MLeaderContent::Block {
                        position,
                        scale: b_scale,
                        rotation,
                        attributes,
                        ..
                    } => {
                        validate_finite_point3(*position, "mleader.block.position")?;
                        validate_finite_point3(*b_scale, "mleader.block.scale")?;
                        validate_finite_f64(*rotation, "mleader.block.rotation")?;
                        if attributes.len() > MAX_MLEADER_ATTRIBUTES {
                            return Err(Error::BudgetExceeded {
                                resource: "mleader_attributes",
                                limit: MAX_MLEADER_ATTRIBUTES as u64,
                                requested: attributes.len() as u64,
                            });
                        }
                    }
                }
                validate_finite_f64(*scale, "mleader.scale")?;
                if *scale <= 0.0 {
                    return Err(Error::InvalidData("mleader.scale must be > 0"));
                }
                if *leader_type > 2 {
                    return Err(Error::InvalidData("mleader.leader_type must be in 0..=2"));
                }
                if let Some(assoc) = associative {
                    assoc.validate()?;
                }
                validate_sparse_extrusion(*extrusion)?;
            }
            Self::Table {
                position,
                direction,
                rows,
                cols,
                row_heights,
                col_widths,
                flow_direction,
                cells,
                merges,
                extrusion,
                ..
            } => {
                validate_finite_point3(*position, "table.position")?;
                validate_nonzero_dir3(*direction, "table.direction")?;
                if *rows == 0 || *cols == 0 {
                    return Err(Error::InvalidData("table rows and cols must be >= 1"));
                }
                let total_cells = u64::from(*rows).saturating_mul(u64::from(*cols));
                if total_cells > MAX_TABLE_CELLS {
                    return Err(Error::BudgetExceeded {
                        resource: "table_cells",
                        limit: MAX_TABLE_CELLS,
                        requested: total_cells,
                    });
                }
                if row_heights.len() != *rows as usize {
                    return Err(Error::InvalidData(
                        "table.row_heights length must equal rows",
                    ));
                }
                for &h in row_heights {
                    validate_finite_f64(h, "table.row_height")?;
                    if h <= 0.0 {
                        return Err(Error::InvalidData("table.row_height must be > 0"));
                    }
                }
                if col_widths.len() != *cols as usize {
                    return Err(Error::InvalidData(
                        "table.col_widths length must equal cols",
                    ));
                }
                for &w in col_widths {
                    validate_finite_f64(w, "table.col_width")?;
                    if w <= 0.0 {
                        return Err(Error::InvalidData("table.col_width must be > 0"));
                    }
                }
                if *flow_direction > 1 {
                    return Err(Error::InvalidData("table.flow_direction must be 0 or 1"));
                }
                if (cells.len() as u64) > total_cells {
                    return Err(Error::InvalidData("table cells count exceeds rows * cols"));
                }
                let mut prev_cell: Option<(u32, u32)> = None;
                for cell in cells {
                    if cell.row >= *rows || cell.col >= *cols {
                        return Err(Error::InvalidData("table cell (row, col) out of bounds"));
                    }
                    let key = (cell.row, cell.col);
                    if let Some(prev) = prev_cell {
                        if key <= prev {
                            return Err(Error::InvalidData(
                                "table cells must be sorted strictly ascending by (row, col)",
                            ));
                        }
                    }
                    prev_cell = Some(key);
                    if let TableCellContent::Block {
                        scale, rotation, ..
                    } = &cell.content
                    {
                        validate_finite_f64(*scale, "table.cell.block.scale")?;
                        validate_finite_f64(*rotation, "table.cell.block.rotation")?;
                    }
                    if let Some(h) = cell.text_height {
                        validate_finite_f64(h, "table.cell.text_height")?;
                        if h <= 0.0 {
                            return Err(Error::InvalidData("table.cell.text_height must be > 0"));
                        }
                    }
                    if cell.alignment < 1 || cell.alignment > 9 {
                        return Err(Error::InvalidData("table.cell.alignment must be in 1..=9"));
                    }
                    validate_finite_f64(cell.rotation, "table.cell.rotation")?;
                    if let Some(m) = cell.margins {
                        validate_finite_point2(m, "table.cell.margins")?;
                        if m[0] < 0.0 || m[1] < 0.0 {
                            return Err(Error::InvalidData("table.cell.margins must be >= 0"));
                        }
                    }
                }
                if merges.len() > MAX_TABLE_MERGES {
                    return Err(Error::BudgetExceeded {
                        resource: "table_merges",
                        limit: MAX_TABLE_MERGES as u64,
                        requested: merges.len() as u64,
                    });
                }
                for m in merges {
                    if m.top_row > m.bottom_row
                        || m.bottom_row >= *rows
                        || m.left_col > m.right_col
                        || m.right_col >= *cols
                    {
                        return Err(Error::InvalidData("table merge range out of bounds"));
                    }
                }
                validate_sparse_extrusion(*extrusion)?;
            }
        }
        Ok(())
    }

    /// Computes a sound conservative 3D world [`Aabb3`] enclosing this geometry.
    ///
    /// Includes exact analytical 2D bulge arc bounds for [`EntityGeometry::LwPolyline`] and
    /// [`EntityGeometry::Hatch`]. For [`EntityGeometry::BlockInsert`] and [`EntityGeometry::Text`],
    /// table and string pool context is not available here, so conservative local fallbacks are
    /// used; callers with [`CoreTables`] and [`StringPool`] access should call
    /// [`EntityGeometry::aabb_with_context`].
    pub fn aabb(&self) -> Result<Aabb3> {
        self.validate()?;
        match self {
            Self::LwPolyline {
                vertices,
                bulges,
                closed,
                elevation,
                extrusion,
                ..
            } => planar_polyline_aabb(vertices, bulges, *closed, *elevation, *extrusion),
            Self::Hatch {
                loops,
                elevation,
                extrusion,
                ..
            } => planar_hatch_aabb(loops, *elevation, *extrusion),
            Self::Point(p) => Aabb3::from_point(*p),
            Self::Line { start, end } => Aabb3::from_points(&[*start, *end]),
            Self::Circle {
                center,
                radius,
                extrusion,
            }
            | Self::Arc {
                center,
                radius,
                extrusion,
                ..
            } => {
                let r = *radius;
                if normalize_extrusion(*extrusion).is_none() {
                    Aabb3::new(
                        [center[0] - r, center[1] - r, center[2]],
                        [center[0] + r, center[1] + r, center[2]],
                    )
                } else {
                    Aabb3::new(
                        [center[0] - r, center[1] - r, center[2] - r],
                        [center[0] + r, center[1] + r, center[2] + r],
                    )
                }
            }
            Self::Ellipse {
                center,
                major_axis,
                minor_ratio,
                ..
            } => {
                let major_len = sqrt_f64(
                    major_axis[0] * major_axis[0]
                        + major_axis[1] * major_axis[1]
                        + major_axis[2] * major_axis[2],
                );
                let bound = major_len * max_f64(1.0, *minor_ratio);
                Aabb3::new(
                    [center[0] - bound, center[1] - bound, center[2] - bound],
                    [center[0] + bound, center[1] + bound, center[2] + bound],
                )
            }
            Self::Polyline3d { vertices, .. } => Aabb3::from_points(vertices),
            Self::Spline { control_points, .. } => Aabb3::from_points(control_points),
            Self::Text {
                position,
                align_point,
                height,
                ..
            } => {
                let mut aabb = Aabb3::new(
                    [position[0], position[1], position[2]],
                    [position[0] + *height, position[1] + *height, position[2]],
                )?;
                if let Some(ap) = align_point {
                    aabb = aabb.union(&Aabb3::from_point(*ap)?);
                }
                Ok(aabb)
            }
            Self::MText {
                position,
                width,
                height,
                ..
            } => {
                let span = max_f64(*width, *height);
                Aabb3::new(
                    [position[0] - span, position[1] - span, position[2]],
                    [position[0] + span, position[1] + span, position[2]],
                )
            }
            Self::BlockInsert {
                position,
                rows,
                cols,
                row_spacing,
                col_spacing,
                extrusion,
                ..
            } => {
                let r_span = abs_f64(f64::from(rows.saturating_sub(1)) * *row_spacing);
                let c_span = abs_f64(f64::from(cols.saturating_sub(1)) * *col_spacing);
                let span = hypot_f64(r_span, c_span);
                let z_span = if normalize_extrusion(*extrusion).is_some() {
                    span
                } else {
                    0.0
                };
                Aabb3::new(
                    [position[0] - span, position[1] - span, position[2] - z_span],
                    [position[0] + span, position[1] + span, position[2] + z_span],
                )
            }
            Self::Dimension {
                kind,
                text_midpoint,
                ..
            } => {
                let mut aabb = match kind {
                    DimensionKind::Linear {
                        def_point_1,
                        def_point_2,
                        dim_line_point,
                        ..
                    }
                    | DimensionKind::Aligned {
                        def_point_1,
                        def_point_2,
                        dim_line_point,
                        ..
                    } => Aabb3::from_points(&[*def_point_1, *def_point_2, *dim_line_point])?,
                    DimensionKind::Angular {
                        line1_start,
                        line1_end,
                        line2_start,
                        line2_end,
                        arc_point,
                    } => Aabb3::from_points(&[
                        *line1_start,
                        *line1_end,
                        *line2_start,
                        *line2_end,
                        *arc_point,
                    ])?,
                    DimensionKind::Angular3P {
                        vertex,
                        point_1,
                        point_2,
                        arc_point,
                    } => Aabb3::from_points(&[*vertex, *point_1, *point_2, *arc_point])?,
                    DimensionKind::Diameter {
                        chord_point_1,
                        chord_point_2,
                        ..
                    } => Aabb3::from_points(&[*chord_point_1, *chord_point_2])?,
                    DimensionKind::Radius {
                        center,
                        chord_point,
                        ..
                    } => Aabb3::from_points(&[*center, *chord_point])?,
                    DimensionKind::Ordinate {
                        feature_point,
                        leader_end,
                        origin,
                        ..
                    } => Aabb3::from_points(&[*feature_point, *leader_end, *origin])?,
                    DimensionKind::ArcLength {
                        center,
                        point_1,
                        point_2,
                        arc_point,
                        ..
                    } => Aabb3::from_points(&[*center, *point_1, *point_2, *arc_point])?,
                };
                if let Some(mp) = text_midpoint {
                    aabb = aabb.union(&Aabb3::from_point(*mp)?);
                }
                Ok(aabb)
            }
            Self::Viewport {
                center,
                width,
                height,
                clip,
                ..
            } => {
                let hw = *width * 0.5;
                let hh = *height * 0.5;
                let mut aabb = Aabb3::new(
                    [center[0] - hw, center[1] - hh, center[2]],
                    [center[0] + hw, center[1] + hh, center[2]],
                )?;
                if let Some(ViewportClip::InlineLoop { vertices, bulges }) = clip {
                    let clip_aabb = planar_polyline_aabb(vertices, bulges, true, center[2], None)?;
                    aabb = aabb.union(&clip_aabb);
                }
                Ok(aabb)
            }
            Self::Ray { origin, .. } | Self::XLine { origin, .. } => Aabb3::from_point(*origin),
            Self::Leader { vertices, .. } => Aabb3::from_points(vertices),
            Self::MLeader {
                leader_clusters,
                content,
                ..
            } => {
                let mut acc: Option<Aabb3> = None;
                let mut include_pt = |p: [f64; 3]| -> Result<()> {
                    let b = Aabb3::from_point(p)?;
                    acc = Some(match acc {
                        Some(cur) => cur.union(&b),
                        None => b,
                    });
                    Ok(())
                };
                for cluster in leader_clusters {
                    include_pt(cluster.landing_point)?;
                    for line in &cluster.lines {
                        for &v in &line.vertices {
                            include_pt(v)?;
                        }
                    }
                }
                match content {
                    MLeaderContent::None => {}
                    MLeaderContent::MText { position, .. }
                    | MLeaderContent::Block { position, .. } => {
                        include_pt(*position)?;
                    }
                }
                match acc {
                    Some(b) => Ok(b),
                    None => Aabb3::from_point([0.0, 0.0, 0.0]),
                }
            }
            Self::Table {
                position,
                direction,
                row_heights,
                col_widths,
                flow_direction,
                extrusion,
                ..
            } => {
                let x_axis = math_normalize3(*direction);
                let z_axis = math_normalize3(extrusion.unwrap_or(DEFAULT_EXTRUSION_NORMAL));
                let y_raw = math_cross3(z_axis, x_axis);
                let y_axis = if vec3_len(y_raw) <= DEFAULT_NORMAL_EPS {
                    math_arbitrary_axis_basis(z_axis).v
                } else {
                    math_normalize3(y_raw)
                };
                let total_w: f64 = col_widths.iter().copied().sum();
                let total_h: f64 = row_heights.iter().copied().sum();
                let h_sign = if *flow_direction == 0 { -1.0 } else { 1.0 };
                let p0 = *position;
                let p1 = [
                    p0[0] + x_axis[0] * total_w,
                    p0[1] + x_axis[1] * total_w,
                    p0[2] + x_axis[2] * total_w,
                ];
                let p2 = [
                    p0[0] + y_axis[0] * (h_sign * total_h),
                    p0[1] + y_axis[1] * (h_sign * total_h),
                    p0[2] + y_axis[2] * (h_sign * total_h),
                ];
                let p3 = [
                    p1[0] + y_axis[0] * (h_sign * total_h),
                    p1[1] + y_axis[1] * (h_sign * total_h),
                    p1[2] + y_axis[2] * (h_sign * total_h),
                ];
                Aabb3::from_points(&[p0, p1, p2, p3])
            }
        }
    }

    /// Computes a sound 3D world [`Aabb3`] enclosing this geometry using [`CoreTables`] and
    /// [`StringPool`] context for [`EntityGeometry::BlockInsert`] and [`EntityGeometry::Text`].
    ///
    /// - For [`EntityGeometry::BlockInsert`], resolves [`crate::tables::BlockDefinition`] from
    ///   `tables.blocks`, transforms `local_aabb` relative to `base_point` by `scale`, `rotation`,
    ///   OCS `extrusion`, and `position`, and expands across all MINSERT `(rows, cols)` instances.
    ///   Falls back conservatively to [`EntityGeometry::aabb`] if `block_id` is absent.
    /// - For [`EntityGeometry::Text`], resolves string length from `strings` and optional
    ///   `width_factor` from `tables.text_styles`, computes a conservative rotated text extent box,
    ///   applies OCS `extrusion` if non-default, and unions with `align_point` when present.
    /// - All other variants (including exact bulged [`EntityGeometry::LwPolyline`] and
    ///   [`EntityGeometry::Hatch`]) delegate to [`EntityGeometry::aabb`].
    pub fn aabb_with_context(&self, tables: &CoreTables, strings: &StringPool) -> Result<Aabb3> {
        self.validate()?;
        match self {
            Self::BlockInsert {
                block_id,
                position,
                scale,
                rotation,
                rows,
                cols,
                row_spacing,
                col_spacing,
                extrusion,
            } => {
                let Some(block) = tables.blocks.iter().find(|b| b.id == *block_id) else {
                    return self.aabb();
                };
                block.local_aabb.validate()?;
                validate_finite_point3(block.base_point, "block.base_point")?;

                let lmin = [
                    block.local_aabb.min[0] - block.base_point[0],
                    block.local_aabb.min[1] - block.base_point[1],
                    block.local_aabb.min[2] - block.base_point[2],
                ];
                let lmax = [
                    block.local_aabb.max[0] - block.base_point[0],
                    block.local_aabb.max[1] - block.base_point[1],
                    block.local_aabb.max[2] - block.base_point[2],
                ];

                let sx0 = lmin[0] * scale[0];
                let sx1 = lmax[0] * scale[0];
                let sy0 = lmin[1] * scale[1];
                let sy1 = lmax[1] * scale[1];
                let sz0 = lmin[2] * scale[2];
                let sz1 = lmax[2] * scale[2];

                let xs = [min_f64(sx0, sx1), max_f64(sx0, sx1)];
                let ys = [min_f64(sy0, sy1), max_f64(sy0, sy1)];
                let zs = [min_f64(sz0, sz1), max_f64(sz0, sz1)];

                let (sin_r, cos_r) = sin_cos_f64(*rotation);
                let basis = normalize_extrusion(*extrusion).map(arbitrary_axis_basis);

                let max_col = f64::from(cols.saturating_sub(1));
                let max_row = f64::from(rows.saturating_sub(1));
                let grid_corners = [
                    (0.0, 0.0),
                    (max_col * *col_spacing, 0.0),
                    (0.0, max_row * *row_spacing),
                    (max_col * *col_spacing, max_row * *row_spacing),
                ];

                let mut points = [[0.0_f64; 3]; 32];
                let mut idx = 0usize;
                for &(ox_local, oy_local) in &grid_corners {
                    let ox = ox_local * cos_r - oy_local * sin_r;
                    let oy = ox_local * sin_r + oy_local * cos_r;
                    for &lx in &xs {
                        for &ly in &ys {
                            let rx = lx * cos_r - ly * sin_r + ox;
                            let ry = lx * sin_r + ly * cos_r + oy;
                            for &lz in &zs {
                                let offset = match basis {
                                    Some((ax, ay, az)) => ocs_to_wcs([rx, ry, lz], ax, ay, az),
                                    None => [rx, ry, lz],
                                };
                                points[idx] = [
                                    position[0] + offset[0],
                                    position[1] + offset[1],
                                    position[2] + offset[2],
                                ];
                                idx += 1;
                            }
                        }
                    }
                }
                Aabb3::from_points(&points)
            }
            Self::Text {
                position,
                align_point,
                height,
                rotation,
                text,
                style_id,
                extrusion,
                ..
            } => {
                let char_count = strings.get(*text).map_or(1usize, |s| s.chars().count());
                let style = tables.text_styles.iter().find(|s| s.id == *style_id);
                let width_factor = style.map_or(1.0, |s| {
                    if s.width_factor.is_finite() {
                        s.width_factor
                    } else {
                        1.0
                    }
                });
                let fixed_height = style.map_or(0.0, |s| {
                    if s.fixed_height.is_finite() && s.fixed_height > 0.0 {
                        s.fixed_height
                    } else {
                        0.0
                    }
                });
                let eff_height = if *height > 0.0 { *height } else { fixed_height };
                let est_width = max_f64(1.0, char_count as f64)
                    * eff_height
                    * max_f64(1.0, abs_f64(width_factor))
                    * 1.25;
                let y_min = -0.35 * eff_height;
                let y_max = 1.25 * eff_height;
                let local_corners = [
                    [0.0, y_min],
                    [est_width, y_min],
                    [est_width, y_max],
                    [0.0, y_max],
                ];

                let (sin_r, cos_r) = sin_cos_f64(*rotation);
                let basis = normalize_extrusion(*extrusion).map(arbitrary_axis_basis);
                let mut world_corners = [[0.0_f64; 3]; 4];
                for (i, &[lx, ly]) in local_corners.iter().enumerate() {
                    let rx = lx * cos_r - ly * sin_r;
                    let ry = lx * sin_r + ly * cos_r;
                    let offset = match basis {
                        Some((ax, ay, az)) => ocs_to_wcs([rx, ry, 0.0], ax, ay, az),
                        None => [rx, ry, 0.0],
                    };
                    world_corners[i] = [
                        position[0] + offset[0],
                        position[1] + offset[1],
                        position[2] + offset[2],
                    ];
                }

                let mut aabb = Aabb3::from_points(&world_corners)?;
                if let Some(ap) = align_point {
                    aabb = aabb.union(&Aabb3::from_point(*ap)?);
                }
                Ok(aabb)
            }
            _ => self.aabb(),
        }
    }
}

/// Complete CADF v0.1 entity combining common properties and geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct Entity {
    /// Common entity identity, layer, draw order, and sparse overrides.
    pub common: CommonProps,
    /// Strongly-typed geometry payload.
    pub geometry: EntityGeometry,
}

impl Entity {
    /// Validates both [`CommonProps`] and [`EntityGeometry`].
    pub fn validate(&self) -> Result<()> {
        self.common.validate()?;
        self.geometry.validate()
    }

    /// Computes a sound conservative 3D world [`Aabb3`] for this entity without table/string context.
    ///
    /// Callers with [`CoreTables`] and [`StringPool`] access should prefer
    /// [`Entity::aabb_with_context`] so [`EntityGeometry::BlockInsert`] and
    /// [`EntityGeometry::Text`] bounds reflect block definitions and text strings.
    pub fn aabb(&self) -> Result<Aabb3> {
        self.common.validate()?;
        self.geometry.aabb()
    }

    /// Computes a sound 3D world [`Aabb3`] for this entity using [`CoreTables`] and [`StringPool`].
    pub fn aabb_with_context(&self, tables: &CoreTables, strings: &StringPool) -> Result<Aabb3> {
        self.common.validate()?;
        self.geometry.aabb_with_context(tables, strings)
    }

    /// Returns `true` for unbounded entities (`Ray`, `XLine`).
    #[must_use]
    pub const fn is_unbounded(&self) -> bool {
        self.geometry.is_unbounded()
    }

    /// Classifies this entity's spatial bounds as either [`SpatialBounds::Finite`] or
    /// [`SpatialBounds::Unbounded`].
    pub fn spatial_bounds(&self) -> Result<SpatialBounds> {
        self.common.validate()?;
        self.geometry.validate()?;
        match &self.geometry {
            EntityGeometry::Ray { origin, .. } | EntityGeometry::XLine { origin, .. } => {
                Ok(SpatialBounds::Unbounded { anchor: *origin })
            }
            _ => Ok(SpatialBounds::Finite(self.geometry.aabb()?)),
        }
    }

    /// Classifies this entity's spatial bounds with [`CoreTables`] and [`StringPool`] context.
    pub fn spatial_bounds_with_context(
        &self,
        tables: &CoreTables,
        strings: &StringPool,
    ) -> Result<SpatialBounds> {
        self.common.validate()?;
        self.geometry.validate()?;
        match &self.geometry {
            EntityGeometry::Ray { origin, .. } | EntityGeometry::XLine { origin, .. } => {
                Ok(SpatialBounds::Unbounded { anchor: *origin })
            }
            _ => Ok(SpatialBounds::Finite(
                self.geometry.aabb_with_context(tables, strings)?,
            )),
        }
    }

    /// Tests whether this entity intersects `bbox`, using exact 3D slab intersection for
    /// unbounded [`EntityGeometry::Ray`] (`t >= 0`) and [`EntityGeometry::XLine`] (`t in R`)
    /// and AABB overlap for finite entities.
    pub fn intersects_aabb(&self, bbox: &Aabb3) -> Result<bool> {
        self.common.validate()?;
        self.geometry.validate()?;
        match &self.geometry {
            EntityGeometry::Ray { origin, direction } => Ok(ray_or_xline_intersects_aabb(
                *origin, *direction, true, bbox,
            )),
            EntityGeometry::XLine { origin, direction } => Ok(ray_or_xline_intersects_aabb(
                *origin, *direction, false, bbox,
            )),
            _ => Ok(self.geometry.aabb()?.intersects(bbox)),
        }
    }

    /// Context-aware variant of [`Entity::intersects_aabb`].
    pub fn intersects_aabb_with_context(
        &self,
        bbox: &Aabb3,
        tables: &CoreTables,
        strings: &StringPool,
    ) -> Result<bool> {
        self.common.validate()?;
        self.geometry.validate()?;
        match &self.geometry {
            EntityGeometry::Ray { origin, direction } => Ok(ray_or_xline_intersects_aabb(
                *origin, *direction, true, bbox,
            )),
            EntityGeometry::XLine { origin, direction } => Ok(ray_or_xline_intersects_aabb(
                *origin, *direction, false, bbox,
            )),
            _ => Ok(self
                .geometry
                .aabb_with_context(tables, strings)?
                .intersects(bbox)),
        }
    }
}

/// Computes the canonical `xxHash3-64` geometry + transform fingerprint for an [`Entity`].
///
/// Used by extension bindings (Slice 1.4) to deterministically detect geometry drift across
/// editors while ignoring non-geometric metadata such as `draw_order` or `layer_id`.
#[must_use]
pub fn canonical_geometry_fingerprint(entity: &Entity) -> u64 {
    let mut buf = Vec::new();
    buf.push(entity.geometry.kind().to_u8());

    if let Some(ext) = entity.geometry.extrusion() {
        buf.push(1);
        for v in ext {
            buf.extend_from_slice(&v.to_bits().to_le_bytes());
        }
    } else {
        buf.push(0);
    }

    match &entity.geometry {
        EntityGeometry::LwPolyline {
            vertices,
            bulges,
            widths,
            closed,
            elevation,
            ..
        } => {
            buf.push(u8::from(*closed));
            buf.extend_from_slice(&elevation.to_bits().to_le_bytes());
            buf.extend_from_slice(&(vertices.len() as u64).to_le_bytes());
            for &[x, y] in vertices {
                buf.extend_from_slice(&x.to_bits().to_le_bytes());
                buf.extend_from_slice(&y.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&(bulges.len() as u64).to_le_bytes());
            for &(idx, b) in bulges {
                buf.extend_from_slice(&idx.to_le_bytes());
                buf.extend_from_slice(&b.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&(widths.len() as u64).to_le_bytes());
            for &(idx, sw, ew) in widths {
                buf.extend_from_slice(&idx.to_le_bytes());
                buf.extend_from_slice(&sw.to_bits().to_le_bytes());
                buf.extend_from_slice(&ew.to_bits().to_le_bytes());
            }
        }
        EntityGeometry::Hatch {
            loops,
            pattern_name,
            solid,
            angle,
            scale,
            elevation,
            ..
        } => {
            buf.extend_from_slice(&pattern_name.0.to_le_bytes());
            buf.push(u8::from(*solid));
            buf.extend_from_slice(&angle.to_bits().to_le_bytes());
            buf.extend_from_slice(&scale.to_bits().to_le_bytes());
            buf.extend_from_slice(&elevation.to_bits().to_le_bytes());
            buf.extend_from_slice(&(loops.len() as u64).to_le_bytes());
            for l in loops {
                buf.extend_from_slice(&(l.vertices.len() as u64).to_le_bytes());
                for &[x, y] in &l.vertices {
                    buf.extend_from_slice(&x.to_bits().to_le_bytes());
                    buf.extend_from_slice(&y.to_bits().to_le_bytes());
                }
                buf.extend_from_slice(&(l.bulges.len() as u64).to_le_bytes());
                for &(idx, b) in &l.bulges {
                    buf.extend_from_slice(&idx.to_le_bytes());
                    buf.extend_from_slice(&b.to_bits().to_le_bytes());
                }
            }
        }
        EntityGeometry::Point(p) => {
            for v in p {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
        }
        EntityGeometry::Line { start, end } => {
            for v in start {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            for v in end {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
        }
        EntityGeometry::Circle { center, radius, .. } => {
            for v in center {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&radius.to_bits().to_le_bytes());
        }
        EntityGeometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
            ..
        } => {
            for v in center {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&radius.to_bits().to_le_bytes());
            buf.extend_from_slice(&start_angle.to_bits().to_le_bytes());
            buf.extend_from_slice(&end_angle.to_bits().to_le_bytes());
        }
        EntityGeometry::Ellipse {
            center,
            major_axis,
            minor_ratio,
            start_param,
            end_param,
            ..
        } => {
            for v in center {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            for v in major_axis {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&minor_ratio.to_bits().to_le_bytes());
            buf.extend_from_slice(&start_param.to_bits().to_le_bytes());
            buf.extend_from_slice(&end_param.to_bits().to_le_bytes());
        }
        EntityGeometry::Polyline3d { vertices, closed } => {
            buf.push(u8::from(*closed));
            buf.extend_from_slice(&(vertices.len() as u64).to_le_bytes());
            for &[x, y, z] in vertices {
                buf.extend_from_slice(&x.to_bits().to_le_bytes());
                buf.extend_from_slice(&y.to_bits().to_le_bytes());
                buf.extend_from_slice(&z.to_bits().to_le_bytes());
            }
        }
        EntityGeometry::Spline {
            degree,
            knots,
            control_points,
            weights,
            closed,
        } => {
            buf.extend_from_slice(&degree.to_le_bytes());
            buf.push(u8::from(*closed));
            buf.extend_from_slice(&(knots.len() as u64).to_le_bytes());
            for &k in knots {
                buf.extend_from_slice(&k.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&(control_points.len() as u64).to_le_bytes());
            for &[x, y, z] in control_points {
                buf.extend_from_slice(&x.to_bits().to_le_bytes());
                buf.extend_from_slice(&y.to_bits().to_le_bytes());
                buf.extend_from_slice(&z.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&(weights.len() as u64).to_le_bytes());
            for &w in weights {
                buf.extend_from_slice(&w.to_bits().to_le_bytes());
            }
        }
        EntityGeometry::Text {
            position,
            align_point,
            height,
            rotation,
            text,
            style_id,
            h_align,
            v_align,
            ..
        } => {
            for v in position {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            if let Some(ap) = align_point {
                buf.push(1);
                for v in ap {
                    buf.extend_from_slice(&v.to_bits().to_le_bytes());
                }
            } else {
                buf.push(0);
            }
            buf.extend_from_slice(&height.to_bits().to_le_bytes());
            buf.extend_from_slice(&rotation.to_bits().to_le_bytes());
            buf.extend_from_slice(&text.0.to_le_bytes());
            buf.extend_from_slice(&style_id.0.to_le_bytes());
            buf.push(*h_align);
            buf.push(*v_align);
        }
        EntityGeometry::MText {
            position,
            width,
            height,
            rotation,
            text,
            style_id,
            attachment,
            ..
        } => {
            for v in position {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&width.to_bits().to_le_bytes());
            buf.extend_from_slice(&height.to_bits().to_le_bytes());
            buf.extend_from_slice(&rotation.to_bits().to_le_bytes());
            buf.extend_from_slice(&text.0.to_le_bytes());
            buf.extend_from_slice(&style_id.0.to_le_bytes());
            buf.push(*attachment);
        }
        EntityGeometry::BlockInsert {
            block_id,
            position,
            scale,
            rotation,
            rows,
            cols,
            row_spacing,
            col_spacing,
            ..
        } => {
            buf.extend_from_slice(&block_id.0.to_le_bytes());
            for v in position {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            for v in scale {
                buf.extend_from_slice(&v.to_bits().to_le_bytes());
            }
            buf.extend_from_slice(&rotation.to_bits().to_le_bytes());
            buf.extend_from_slice(&rows.to_le_bytes());
            buf.extend_from_slice(&cols.to_le_bytes());
            buf.extend_from_slice(&row_spacing.to_bits().to_le_bytes());
            buf.extend_from_slice(&col_spacing.to_bits().to_le_bytes());
        }
        EntityGeometry::Dimension {
            dim_style_id,
            overrides,
            kind,
            text_midpoint,
            text_override,
            text_rotation,
            attachment_point,
            actual_measurement,
            assoc_block_id,
            associative,
            ..
        } => {
            buf.extend_from_slice(&dim_style_id.0.to_le_bytes());
            let _ = overrides.encode_into(&mut buf);
            match kind {
                DimensionKind::Linear {
                    def_point_1,
                    def_point_2,
                    dim_line_point,
                    rotation,
                    oblique_angle,
                } => {
                    buf.push(0);
                    fp_point3(&mut buf, *def_point_1);
                    fp_point3(&mut buf, *def_point_2);
                    fp_point3(&mut buf, *dim_line_point);
                    buf.extend_from_slice(&rotation.to_bits().to_le_bytes());
                    buf.extend_from_slice(&oblique_angle.to_bits().to_le_bytes());
                }
                DimensionKind::Aligned {
                    def_point_1,
                    def_point_2,
                    dim_line_point,
                    oblique_angle,
                } => {
                    buf.push(1);
                    fp_point3(&mut buf, *def_point_1);
                    fp_point3(&mut buf, *def_point_2);
                    fp_point3(&mut buf, *dim_line_point);
                    buf.extend_from_slice(&oblique_angle.to_bits().to_le_bytes());
                }
                DimensionKind::Angular {
                    line1_start,
                    line1_end,
                    line2_start,
                    line2_end,
                    arc_point,
                } => {
                    buf.push(2);
                    fp_point3(&mut buf, *line1_start);
                    fp_point3(&mut buf, *line1_end);
                    fp_point3(&mut buf, *line2_start);
                    fp_point3(&mut buf, *line2_end);
                    fp_point3(&mut buf, *arc_point);
                }
                DimensionKind::Angular3P {
                    vertex,
                    point_1,
                    point_2,
                    arc_point,
                } => {
                    buf.push(3);
                    fp_point3(&mut buf, *vertex);
                    fp_point3(&mut buf, *point_1);
                    fp_point3(&mut buf, *point_2);
                    fp_point3(&mut buf, *arc_point);
                }
                DimensionKind::Diameter {
                    chord_point_1,
                    chord_point_2,
                    leader_length,
                } => {
                    buf.push(4);
                    fp_point3(&mut buf, *chord_point_1);
                    fp_point3(&mut buf, *chord_point_2);
                    buf.extend_from_slice(&leader_length.to_bits().to_le_bytes());
                }
                DimensionKind::Radius {
                    center,
                    chord_point,
                    leader_length,
                } => {
                    buf.push(5);
                    fp_point3(&mut buf, *center);
                    fp_point3(&mut buf, *chord_point);
                    buf.extend_from_slice(&leader_length.to_bits().to_le_bytes());
                }
                DimensionKind::Ordinate {
                    feature_point,
                    leader_end,
                    is_x_datum,
                    origin,
                } => {
                    buf.push(6);
                    fp_point3(&mut buf, *feature_point);
                    fp_point3(&mut buf, *leader_end);
                    buf.push(u8::from(*is_x_datum));
                    fp_point3(&mut buf, *origin);
                }
                DimensionKind::ArcLength {
                    center,
                    point_1,
                    point_2,
                    arc_point,
                    is_partial,
                } => {
                    buf.push(7);
                    fp_point3(&mut buf, *center);
                    fp_point3(&mut buf, *point_1);
                    fp_point3(&mut buf, *point_2);
                    fp_point3(&mut buf, *arc_point);
                    buf.push(u8::from(*is_partial));
                }
            }
            if let Some(mp) = text_midpoint {
                buf.push(1);
                fp_point3(&mut buf, *mp);
            } else {
                buf.push(0);
            }
            fp_opt_u32(&mut buf, text_override.map(|s| s.0));
            buf.extend_from_slice(&text_rotation.to_bits().to_le_bytes());
            buf.push(*attachment_point);
            if let Some(m) = actual_measurement {
                buf.push(1);
                buf.extend_from_slice(&m.to_bits().to_le_bytes());
            } else {
                buf.push(0);
            }
            fp_opt_u32(&mut buf, assoc_block_id.map(|b| b.0));
            fp_opt_associative(&mut buf, associative.as_ref());
        }
        EntityGeometry::Viewport {
            center,
            width,
            height,
            view_center,
            view_target,
            view_direction,
            view_height,
            twist_angle,
            lens_length,
            front_clip_z,
            back_clip_z,
            viewport_number,
            status_flags,
            clip,
            layer_overrides,
        } => {
            fp_point3(&mut buf, *center);
            buf.extend_from_slice(&width.to_bits().to_le_bytes());
            buf.extend_from_slice(&height.to_bits().to_le_bytes());
            buf.extend_from_slice(&view_center[0].to_bits().to_le_bytes());
            buf.extend_from_slice(&view_center[1].to_bits().to_le_bytes());
            fp_point3(&mut buf, *view_target);
            fp_point3(&mut buf, *view_direction);
            buf.extend_from_slice(&view_height.to_bits().to_le_bytes());
            buf.extend_from_slice(&twist_angle.to_bits().to_le_bytes());
            buf.extend_from_slice(&lens_length.to_bits().to_le_bytes());
            buf.extend_from_slice(&front_clip_z.to_bits().to_le_bytes());
            buf.extend_from_slice(&back_clip_z.to_bits().to_le_bytes());
            buf.extend_from_slice(&viewport_number.to_le_bytes());
            buf.extend_from_slice(&status_flags.to_le_bytes());
            match clip {
                None => buf.push(0),
                Some(ViewportClip::EntityRef(id)) => {
                    buf.push(1);
                    buf.extend_from_slice(&id.0.to_le_bytes());
                }
                Some(ViewportClip::InlineLoop { vertices, bulges }) => {
                    buf.push(2);
                    buf.extend_from_slice(&(vertices.len() as u64).to_le_bytes());
                    for &[x, y] in vertices {
                        buf.extend_from_slice(&x.to_bits().to_le_bytes());
                        buf.extend_from_slice(&y.to_bits().to_le_bytes());
                    }
                    buf.extend_from_slice(&(bulges.len() as u64).to_le_bytes());
                    for &(idx, b) in bulges {
                        buf.extend_from_slice(&idx.to_le_bytes());
                        buf.extend_from_slice(&b.to_bits().to_le_bytes());
                    }
                }
            }
            buf.extend_from_slice(&(layer_overrides.len() as u64).to_le_bytes());
            for ovr in layer_overrides {
                buf.extend_from_slice(&ovr.layer_id.0.to_le_bytes());
                buf.push(u8::from(ovr.frozen));
                fp_opt_color(&mut buf, ovr.color);
                fp_opt_u32(&mut buf, ovr.linetype_id.map(|id| id.0));
                if let Some(lw) = ovr.lineweight {
                    buf.push(1);
                    buf.extend_from_slice(&lw.to_le_bytes());
                } else {
                    buf.push(0);
                }
                if let Some(tr) = ovr.transparency {
                    buf.push(1);
                    buf.push(tr);
                } else {
                    buf.push(0);
                }
            }
        }
        EntityGeometry::Ray { origin, direction } | EntityGeometry::XLine { origin, direction } => {
            fp_point3(&mut buf, *origin);
            fp_point3(&mut buf, *direction);
        }
        EntityGeometry::Leader {
            vertices,
            dim_style_id,
            overrides,
            annotation_ref,
            annotation_type,
            arrowhead_enabled,
            hookline_enabled,
            hookline_positive_x,
            spline_path,
            horizontal_dir,
            text_height,
            text_width,
            associative,
            ..
        } => {
            buf.extend_from_slice(&(vertices.len() as u64).to_le_bytes());
            for &v in vertices {
                fp_point3(&mut buf, v);
            }
            buf.extend_from_slice(&dim_style_id.0.to_le_bytes());
            let _ = overrides.encode_into(&mut buf);
            if let Some(id) = annotation_ref {
                buf.push(1);
                buf.extend_from_slice(&id.0.to_le_bytes());
            } else {
                buf.push(0);
            }
            buf.push(*annotation_type);
            buf.push(u8::from(*arrowhead_enabled));
            buf.push(u8::from(*hookline_enabled));
            buf.push(u8::from(*hookline_positive_x));
            buf.push(u8::from(*spline_path));
            fp_point3(&mut buf, *horizontal_dir);
            buf.extend_from_slice(&text_height.to_bits().to_le_bytes());
            buf.extend_from_slice(&text_width.to_bits().to_le_bytes());
            fp_opt_associative(&mut buf, associative.as_ref());
        }
        EntityGeometry::MLeader {
            style_id,
            leader_clusters,
            content,
            scale,
            leader_type,
            enable_landing,
            enable_dogleg,
            associative,
            ..
        } => {
            buf.extend_from_slice(&style_id.0.to_le_bytes());
            buf.extend_from_slice(&(leader_clusters.len() as u64).to_le_bytes());
            for cluster in leader_clusters {
                fp_point3(&mut buf, cluster.landing_point);
                fp_point3(&mut buf, cluster.dogleg_vector);
                buf.extend_from_slice(&cluster.dogleg_length.to_bits().to_le_bytes());
                buf.extend_from_slice(&(cluster.lines.len() as u64).to_le_bytes());
                for line in &cluster.lines {
                    buf.extend_from_slice(&(line.vertices.len() as u64).to_le_bytes());
                    for &v in &line.vertices {
                        fp_point3(&mut buf, v);
                    }
                }
            }
            match content {
                MLeaderContent::None => buf.push(0),
                MLeaderContent::MText {
                    position,
                    direction,
                    text,
                    text_style_id,
                    text_height,
                    width,
                    rotation,
                    attachment,
                    color,
                } => {
                    buf.push(1);
                    fp_point3(&mut buf, *position);
                    fp_point3(&mut buf, *direction);
                    buf.extend_from_slice(&text.0.to_le_bytes());
                    buf.extend_from_slice(&text_style_id.0.to_le_bytes());
                    buf.extend_from_slice(&text_height.to_bits().to_le_bytes());
                    buf.extend_from_slice(&width.to_bits().to_le_bytes());
                    buf.extend_from_slice(&rotation.to_bits().to_le_bytes());
                    buf.push(*attachment);
                    buf.extend_from_slice(&color.to_bytes());
                }
                MLeaderContent::Block {
                    block_id,
                    position,
                    scale: b_scale,
                    rotation,
                    color,
                    attributes,
                } => {
                    buf.push(2);
                    buf.extend_from_slice(&block_id.0.to_le_bytes());
                    fp_point3(&mut buf, *position);
                    fp_point3(&mut buf, *b_scale);
                    buf.extend_from_slice(&rotation.to_bits().to_le_bytes());
                    buf.extend_from_slice(&color.to_bytes());
                    buf.extend_from_slice(&(attributes.len() as u64).to_le_bytes());
                    for &(tag, val) in attributes {
                        buf.extend_from_slice(&tag.0.to_le_bytes());
                        buf.extend_from_slice(&val.0.to_le_bytes());
                    }
                }
            }
            buf.extend_from_slice(&scale.to_bits().to_le_bytes());
            buf.push(*leader_type);
            buf.push(u8::from(*enable_landing));
            buf.push(u8::from(*enable_dogleg));
            fp_opt_associative(&mut buf, associative.as_ref());
        }
        EntityGeometry::Table {
            style_id,
            position,
            direction,
            rows,
            cols,
            row_heights,
            col_widths,
            flow_direction,
            cells,
            merges,
            ..
        } => {
            buf.extend_from_slice(&style_id.0.to_le_bytes());
            fp_point3(&mut buf, *position);
            fp_point3(&mut buf, *direction);
            buf.extend_from_slice(&rows.to_le_bytes());
            buf.extend_from_slice(&cols.to_le_bytes());
            for &h in row_heights {
                buf.extend_from_slice(&h.to_bits().to_le_bytes());
            }
            for &w in col_widths {
                buf.extend_from_slice(&w.to_bits().to_le_bytes());
            }
            buf.push(*flow_direction);
            buf.extend_from_slice(&(cells.len() as u64).to_le_bytes());
            for cell in cells {
                buf.extend_from_slice(&cell.row.to_le_bytes());
                buf.extend_from_slice(&cell.col.to_le_bytes());
                match &cell.content {
                    TableCellContent::Empty => buf.push(0),
                    TableCellContent::Text(s) => {
                        buf.push(1);
                        buf.extend_from_slice(&s.0.to_le_bytes());
                    }
                    TableCellContent::Block {
                        block_id,
                        scale,
                        rotation,
                        auto_fit,
                    } => {
                        buf.push(2);
                        buf.extend_from_slice(&block_id.0.to_le_bytes());
                        buf.extend_from_slice(&scale.to_bits().to_le_bytes());
                        buf.extend_from_slice(&rotation.to_bits().to_le_bytes());
                        buf.push(u8::from(*auto_fit));
                    }
                }
                fp_opt_u32(&mut buf, cell.text_style_id.map(|s| s.0));
                if let Some(h) = cell.text_height {
                    buf.push(1);
                    buf.extend_from_slice(&h.to_bits().to_le_bytes());
                } else {
                    buf.push(0);
                }
                fp_opt_color(&mut buf, cell.text_color);
                fp_opt_color(&mut buf, cell.background_color);
                buf.push(cell.alignment);
                buf.extend_from_slice(&cell.rotation.to_bits().to_le_bytes());
                if let Some(m) = cell.margins {
                    buf.push(1);
                    buf.extend_from_slice(&m[0].to_bits().to_le_bytes());
                    buf.extend_from_slice(&m[1].to_bits().to_le_bytes());
                } else {
                    buf.push(0);
                }
                buf.push(cell.border_mask);
                fp_opt_color(&mut buf, cell.border_color);
                if let Some(lw) = cell.border_lineweight {
                    buf.push(1);
                    buf.extend_from_slice(&lw.to_le_bytes());
                } else {
                    buf.push(0);
                }
            }
            buf.extend_from_slice(&(merges.len() as u64).to_le_bytes());
            for m in merges {
                buf.extend_from_slice(&m.top_row.to_le_bytes());
                buf.extend_from_slice(&m.bottom_row.to_le_bytes());
                buf.extend_from_slice(&m.left_col.to_le_bytes());
                buf.extend_from_slice(&m.right_col.to_le_bytes());
            }
        }
    }

    xxh3_64(&buf)
}

/// Encodes a slice of [`Entity`] records into CADF v0.1 SoA tile binary format.
///
/// Coordinates are grouped into contiguous `f64` arrays:
/// - 2D planar pool (`xs_2d`, `ys_2d`) for `LwPolyline` and `Hatch` (zero `z` overhead)
/// - 3D pool (`xs_3d`, `ys_3d`, `zs_3d`) for 3D entities
/// - Sparse sidecar columns for optional overrides and non-default extrusions
pub fn encode_tile_entities(entities: &[Entity]) -> Result<Vec<u8>> {
    encode_tile_entities_borrowed(entities)
}

pub(crate) fn encode_tile_entity_refs(entities: &[&Entity]) -> Result<Vec<u8>> {
    encode_tile_entities_borrowed(entities)
}

fn encode_tile_entities_borrowed<T: core::borrow::Borrow<Entity>>(
    entities: &[T],
) -> Result<Vec<u8>> {
    let entity_count = u32::try_from(entities.len())
        .map_err(|_| Error::InvalidData("tile entity count exceeds u32"))?;

    for item in entities {
        item.borrow().validate()?;
    }

    // Collect sparse common overrides and coordinate pools.
    let mut sparse_colors: Vec<(u32, Color)> = Vec::new();
    let mut sparse_linetypes: Vec<(u32, LinetypeId)> = Vec::new();
    let mut sparse_lineweights: Vec<(u32, i16)> = Vec::new();
    let mut sparse_ltscales: Vec<(u32, f64)> = Vec::new();
    let mut sparse_transparencies: Vec<(u32, u8)> = Vec::new();
    let mut sparse_extrusions: Vec<(u32, [f64; 3])> = Vec::new();

    let mut xs_2d: Vec<f64> = Vec::new();
    let mut ys_2d: Vec<f64> = Vec::new();
    let mut xs_3d: Vec<f64> = Vec::new();
    let mut ys_3d: Vec<f64> = Vec::new();
    let mut zs_3d: Vec<f64> = Vec::new();

    let mut descriptors: Vec<u8> = Vec::new();

    for (idx, item) in entities.iter().enumerate() {
        let entity = item.borrow();
        let idx_u32 = idx as u32;
        if let Some(c) = entity.common.color {
            sparse_colors.push((idx_u32, c));
        }
        if let Some(lt) = entity.common.linetype_id {
            sparse_linetypes.push((idx_u32, lt));
        }
        if let Some(lw) = entity.common.lineweight {
            sparse_lineweights.push((idx_u32, lw));
        }
        if let Some(ls) = entity.common.ltscale {
            sparse_ltscales.push((idx_u32, ls));
        }
        if let Some(tr) = entity.common.transparency {
            sparse_transparencies.push((idx_u32, tr));
        }
        if let Some(ext) = entity.geometry.extrusion() {
            sparse_extrusions.push((idx_u32, ext));
        }

        match &entity.geometry {
            EntityGeometry::LwPolyline {
                vertices,
                bulges,
                widths,
                closed,
                elevation,
                ..
            } => {
                push_u32(&mut descriptors, vertices.len())?;
                descriptors.push(u8::from(*closed));
                descriptors.extend_from_slice(&elevation.to_le_bytes());
                for &[x, y] in vertices {
                    xs_2d.push(x);
                    ys_2d.push(y);
                }
                push_u32(&mut descriptors, bulges.len())?;
                for &(v_idx, b) in bulges {
                    descriptors.extend_from_slice(&v_idx.to_le_bytes());
                    descriptors.extend_from_slice(&b.to_le_bytes());
                }
                push_u32(&mut descriptors, widths.len())?;
                for &(v_idx, sw, ew) in widths {
                    descriptors.extend_from_slice(&v_idx.to_le_bytes());
                    descriptors.extend_from_slice(&sw.to_le_bytes());
                    descriptors.extend_from_slice(&ew.to_le_bytes());
                }
            }
            EntityGeometry::Hatch {
                loops,
                pattern_name,
                solid,
                angle,
                scale,
                elevation,
                ..
            } => {
                push_u32(&mut descriptors, loops.len())?;
                for l in loops {
                    push_u32(&mut descriptors, l.vertices.len())?;
                    for &[x, y] in &l.vertices {
                        xs_2d.push(x);
                        ys_2d.push(y);
                    }
                    push_u32(&mut descriptors, l.bulges.len())?;
                    for &(v_idx, b) in &l.bulges {
                        descriptors.extend_from_slice(&v_idx.to_le_bytes());
                        descriptors.extend_from_slice(&b.to_le_bytes());
                    }
                }
                descriptors.extend_from_slice(&pattern_name.0.to_le_bytes());
                descriptors.push(u8::from(*solid));
                descriptors.extend_from_slice(&angle.to_le_bytes());
                descriptors.extend_from_slice(&scale.to_le_bytes());
                descriptors.extend_from_slice(&elevation.to_le_bytes());
            }
            EntityGeometry::Point(p) => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *p);
            }
            EntityGeometry::Line { start, end } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *start);
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *end);
            }
            EntityGeometry::Circle { center, radius, .. } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *center);
                descriptors.extend_from_slice(&radius.to_le_bytes());
            }
            EntityGeometry::Arc {
                center,
                radius,
                start_angle,
                end_angle,
                ..
            } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *center);
                descriptors.extend_from_slice(&radius.to_le_bytes());
                descriptors.extend_from_slice(&start_angle.to_le_bytes());
                descriptors.extend_from_slice(&end_angle.to_le_bytes());
            }
            EntityGeometry::Ellipse {
                center,
                major_axis,
                minor_ratio,
                start_param,
                end_param,
                ..
            } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *center);
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *major_axis);
                descriptors.extend_from_slice(&minor_ratio.to_le_bytes());
                descriptors.extend_from_slice(&start_param.to_le_bytes());
                descriptors.extend_from_slice(&end_param.to_le_bytes());
            }
            EntityGeometry::Polyline3d { vertices, closed } => {
                push_u32(&mut descriptors, vertices.len())?;
                descriptors.push(u8::from(*closed));
                for &p in vertices {
                    push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, p);
                }
            }
            EntityGeometry::Spline {
                degree,
                knots,
                control_points,
                weights,
                closed,
            } => {
                descriptors.extend_from_slice(&degree.to_le_bytes());
                descriptors.push(u8::from(*closed));
                push_u32(&mut descriptors, knots.len())?;
                for &k in knots {
                    descriptors.extend_from_slice(&k.to_le_bytes());
                }
                push_u32(&mut descriptors, control_points.len())?;
                for &cp in control_points {
                    push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, cp);
                }
                push_u32(&mut descriptors, weights.len())?;
                for &w in weights {
                    descriptors.extend_from_slice(&w.to_le_bytes());
                }
            }
            EntityGeometry::Text {
                position,
                align_point,
                height,
                rotation,
                text,
                style_id,
                h_align,
                v_align,
                ..
            } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *position);
                if let Some(ap) = align_point {
                    descriptors.push(1);
                    push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *ap);
                } else {
                    descriptors.push(0);
                }
                descriptors.extend_from_slice(&height.to_le_bytes());
                descriptors.extend_from_slice(&rotation.to_le_bytes());
                descriptors.extend_from_slice(&text.0.to_le_bytes());
                descriptors.extend_from_slice(&style_id.0.to_le_bytes());
                descriptors.push(*h_align);
                descriptors.push(*v_align);
            }
            EntityGeometry::MText {
                position,
                width,
                height,
                rotation,
                text,
                style_id,
                attachment,
                ..
            } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *position);
                descriptors.extend_from_slice(&width.to_le_bytes());
                descriptors.extend_from_slice(&height.to_le_bytes());
                descriptors.extend_from_slice(&rotation.to_le_bytes());
                descriptors.extend_from_slice(&text.0.to_le_bytes());
                descriptors.extend_from_slice(&style_id.0.to_le_bytes());
                descriptors.push(*attachment);
            }
            EntityGeometry::BlockInsert {
                block_id,
                position,
                scale,
                rotation,
                rows,
                cols,
                row_spacing,
                col_spacing,
                ..
            } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *position);
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *scale);
                descriptors.extend_from_slice(&block_id.0.to_le_bytes());
                descriptors.extend_from_slice(&rotation.to_le_bytes());
                descriptors.extend_from_slice(&rows.to_le_bytes());
                descriptors.extend_from_slice(&cols.to_le_bytes());
                descriptors.extend_from_slice(&row_spacing.to_le_bytes());
                descriptors.extend_from_slice(&col_spacing.to_le_bytes());
            }
            EntityGeometry::Dimension {
                dim_style_id,
                overrides,
                kind,
                text_midpoint,
                text_override,
                text_rotation,
                attachment_point,
                actual_measurement,
                assoc_block_id,
                associative,
                ..
            } => {
                descriptors.extend_from_slice(&dim_style_id.0.to_le_bytes());
                overrides.encode_into(&mut descriptors)?;
                match kind {
                    DimensionKind::Linear {
                        def_point_1,
                        def_point_2,
                        dim_line_point,
                        rotation,
                        oblique_angle,
                    } => {
                        descriptors.push(0);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *def_point_1);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *def_point_2);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *dim_line_point);
                        descriptors.extend_from_slice(&rotation.to_le_bytes());
                        descriptors.extend_from_slice(&oblique_angle.to_le_bytes());
                    }
                    DimensionKind::Aligned {
                        def_point_1,
                        def_point_2,
                        dim_line_point,
                        oblique_angle,
                    } => {
                        descriptors.push(1);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *def_point_1);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *def_point_2);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *dim_line_point);
                        descriptors.extend_from_slice(&oblique_angle.to_le_bytes());
                    }
                    DimensionKind::Angular {
                        line1_start,
                        line1_end,
                        line2_start,
                        line2_end,
                        arc_point,
                    } => {
                        descriptors.push(2);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *line1_start);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *line1_end);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *line2_start);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *line2_end);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *arc_point);
                    }
                    DimensionKind::Angular3P {
                        vertex,
                        point_1,
                        point_2,
                        arc_point,
                    } => {
                        descriptors.push(3);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *vertex);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *point_1);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *point_2);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *arc_point);
                    }
                    DimensionKind::Diameter {
                        chord_point_1,
                        chord_point_2,
                        leader_length,
                    } => {
                        descriptors.push(4);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *chord_point_1);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *chord_point_2);
                        descriptors.extend_from_slice(&leader_length.to_le_bytes());
                    }
                    DimensionKind::Radius {
                        center,
                        chord_point,
                        leader_length,
                    } => {
                        descriptors.push(5);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *center);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *chord_point);
                        descriptors.extend_from_slice(&leader_length.to_le_bytes());
                    }
                    DimensionKind::Ordinate {
                        feature_point,
                        leader_end,
                        is_x_datum,
                        origin,
                    } => {
                        descriptors.push(6);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *feature_point);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *leader_end);
                        descriptors.push(u8::from(*is_x_datum));
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *origin);
                    }
                    DimensionKind::ArcLength {
                        center,
                        point_1,
                        point_2,
                        arc_point,
                        is_partial,
                    } => {
                        descriptors.push(7);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *center);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *point_1);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *point_2);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *arc_point);
                        descriptors.push(u8::from(*is_partial));
                    }
                }
                if let Some(mp) = text_midpoint {
                    descriptors.push(1);
                    push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *mp);
                } else {
                    descriptors.push(0);
                }
                write_opt_u32_desc(&mut descriptors, text_override.map(|s| s.0));
                descriptors.extend_from_slice(&text_rotation.to_le_bytes());
                descriptors.push(*attachment_point);
                if let Some(m) = actual_measurement {
                    descriptors.push(1);
                    descriptors.extend_from_slice(&m.to_le_bytes());
                } else {
                    descriptors.push(0);
                }
                write_opt_u32_desc(&mut descriptors, assoc_block_id.map(|b| b.0));
                encode_opt_associative(&mut descriptors, associative.as_ref())?;
            }
            EntityGeometry::Viewport {
                center,
                width,
                height,
                view_center,
                view_target,
                view_direction,
                view_height,
                twist_angle,
                lens_length,
                front_clip_z,
                back_clip_z,
                viewport_number,
                status_flags,
                clip,
                layer_overrides,
            } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *center);
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *view_target);
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *view_direction);
                descriptors.extend_from_slice(&width.to_le_bytes());
                descriptors.extend_from_slice(&height.to_le_bytes());
                descriptors.extend_from_slice(&view_center[0].to_le_bytes());
                descriptors.extend_from_slice(&view_center[1].to_le_bytes());
                descriptors.extend_from_slice(&view_height.to_le_bytes());
                descriptors.extend_from_slice(&twist_angle.to_le_bytes());
                descriptors.extend_from_slice(&lens_length.to_le_bytes());
                descriptors.extend_from_slice(&front_clip_z.to_le_bytes());
                descriptors.extend_from_slice(&back_clip_z.to_le_bytes());
                descriptors.extend_from_slice(&viewport_number.to_le_bytes());
                descriptors.extend_from_slice(&status_flags.to_le_bytes());
                match clip {
                    None => descriptors.push(0),
                    Some(ViewportClip::EntityRef(id)) => {
                        descriptors.push(1);
                        descriptors.extend_from_slice(&id.0.to_le_bytes());
                    }
                    Some(ViewportClip::InlineLoop { vertices, bulges }) => {
                        descriptors.push(2);
                        push_u32(&mut descriptors, vertices.len())?;
                        for &[x, y] in vertices {
                            xs_2d.push(x);
                            ys_2d.push(y);
                        }
                        push_u32(&mut descriptors, bulges.len())?;
                        for &(v_idx, b) in bulges {
                            descriptors.extend_from_slice(&v_idx.to_le_bytes());
                            descriptors.extend_from_slice(&b.to_le_bytes());
                        }
                    }
                }
                push_u32(&mut descriptors, layer_overrides.len())?;
                for ovr in layer_overrides {
                    descriptors.extend_from_slice(&ovr.layer_id.0.to_le_bytes());
                    descriptors.push(u8::from(ovr.frozen));
                    write_opt_color_desc(&mut descriptors, ovr.color);
                    write_opt_u32_desc(&mut descriptors, ovr.linetype_id.map(|id| id.0));
                    if let Some(lw) = ovr.lineweight {
                        descriptors.push(1);
                        descriptors.extend_from_slice(&lw.to_le_bytes());
                    } else {
                        descriptors.push(0);
                    }
                    if let Some(tr) = ovr.transparency {
                        descriptors.push(1);
                        descriptors.push(tr);
                    } else {
                        descriptors.push(0);
                    }
                }
            }
            EntityGeometry::Ray { origin, direction }
            | EntityGeometry::XLine { origin, direction } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *origin);
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *direction);
            }
            EntityGeometry::Leader {
                vertices,
                dim_style_id,
                overrides,
                annotation_ref,
                annotation_type,
                arrowhead_enabled,
                hookline_enabled,
                hookline_positive_x,
                spline_path,
                horizontal_dir,
                text_height,
                text_width,
                associative,
                ..
            } => {
                push_u32(&mut descriptors, vertices.len())?;
                for &v in vertices {
                    push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, v);
                }
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *horizontal_dir);
                descriptors.extend_from_slice(&dim_style_id.0.to_le_bytes());
                overrides.encode_into(&mut descriptors)?;
                if let Some(id) = annotation_ref {
                    descriptors.push(1);
                    descriptors.extend_from_slice(&id.0.to_le_bytes());
                } else {
                    descriptors.push(0);
                }
                descriptors.push(*annotation_type);
                descriptors.push(u8::from(*arrowhead_enabled));
                descriptors.push(u8::from(*hookline_enabled));
                descriptors.push(u8::from(*hookline_positive_x));
                descriptors.push(u8::from(*spline_path));
                descriptors.extend_from_slice(&text_height.to_le_bytes());
                descriptors.extend_from_slice(&text_width.to_le_bytes());
                encode_opt_associative(&mut descriptors, associative.as_ref())?;
            }
            EntityGeometry::MLeader {
                style_id,
                leader_clusters,
                content,
                scale,
                leader_type,
                enable_landing,
                enable_dogleg,
                associative,
                ..
            } => {
                descriptors.extend_from_slice(&style_id.0.to_le_bytes());
                push_u32(&mut descriptors, leader_clusters.len())?;
                for cluster in leader_clusters {
                    push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, cluster.landing_point);
                    push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, cluster.dogleg_vector);
                    descriptors.extend_from_slice(&cluster.dogleg_length.to_le_bytes());
                    push_u32(&mut descriptors, cluster.lines.len())?;
                    for line in &cluster.lines {
                        push_u32(&mut descriptors, line.vertices.len())?;
                        for &v in &line.vertices {
                            push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, v);
                        }
                    }
                }
                match content {
                    MLeaderContent::None => descriptors.push(0),
                    MLeaderContent::MText {
                        position,
                        direction,
                        text,
                        text_style_id,
                        text_height,
                        width,
                        rotation,
                        attachment,
                        color,
                    } => {
                        descriptors.push(1);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *position);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *direction);
                        descriptors.extend_from_slice(&text.0.to_le_bytes());
                        descriptors.extend_from_slice(&text_style_id.0.to_le_bytes());
                        descriptors.extend_from_slice(&text_height.to_le_bytes());
                        descriptors.extend_from_slice(&width.to_le_bytes());
                        descriptors.extend_from_slice(&rotation.to_le_bytes());
                        descriptors.push(*attachment);
                        descriptors.extend_from_slice(&color.to_bytes());
                    }
                    MLeaderContent::Block {
                        block_id,
                        position,
                        scale: b_scale,
                        rotation,
                        color,
                        attributes,
                    } => {
                        descriptors.push(2);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *position);
                        push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *b_scale);
                        descriptors.extend_from_slice(&block_id.0.to_le_bytes());
                        descriptors.extend_from_slice(&rotation.to_le_bytes());
                        descriptors.extend_from_slice(&color.to_bytes());
                        push_u32(&mut descriptors, attributes.len())?;
                        for &(tag, val) in attributes {
                            descriptors.extend_from_slice(&tag.0.to_le_bytes());
                            descriptors.extend_from_slice(&val.0.to_le_bytes());
                        }
                    }
                }
                descriptors.extend_from_slice(&scale.to_le_bytes());
                descriptors.push(*leader_type);
                descriptors.push(u8::from(*enable_landing));
                descriptors.push(u8::from(*enable_dogleg));
                encode_opt_associative(&mut descriptors, associative.as_ref())?;
            }
            EntityGeometry::Table {
                style_id,
                position,
                direction,
                rows,
                cols,
                row_heights,
                col_widths,
                flow_direction,
                cells,
                merges,
                ..
            } => {
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *position);
                push_point3(&mut xs_3d, &mut ys_3d, &mut zs_3d, *direction);
                descriptors.extend_from_slice(&style_id.0.to_le_bytes());
                descriptors.extend_from_slice(&rows.to_le_bytes());
                descriptors.extend_from_slice(&cols.to_le_bytes());
                for &h in row_heights {
                    descriptors.extend_from_slice(&h.to_le_bytes());
                }
                for &w in col_widths {
                    descriptors.extend_from_slice(&w.to_le_bytes());
                }
                descriptors.push(*flow_direction);
                push_u32(&mut descriptors, cells.len())?;
                for cell in cells {
                    descriptors.extend_from_slice(&cell.row.to_le_bytes());
                    descriptors.extend_from_slice(&cell.col.to_le_bytes());
                    match &cell.content {
                        TableCellContent::Empty => descriptors.push(0),
                        TableCellContent::Text(s) => {
                            descriptors.push(1);
                            descriptors.extend_from_slice(&s.0.to_le_bytes());
                        }
                        TableCellContent::Block {
                            block_id,
                            scale,
                            rotation,
                            auto_fit,
                        } => {
                            descriptors.push(2);
                            descriptors.extend_from_slice(&block_id.0.to_le_bytes());
                            descriptors.extend_from_slice(&scale.to_le_bytes());
                            descriptors.extend_from_slice(&rotation.to_le_bytes());
                            descriptors.push(u8::from(*auto_fit));
                        }
                    }
                    write_opt_u32_desc(&mut descriptors, cell.text_style_id.map(|s| s.0));
                    if let Some(h) = cell.text_height {
                        descriptors.push(1);
                        descriptors.extend_from_slice(&h.to_le_bytes());
                    } else {
                        descriptors.push(0);
                    }
                    write_opt_color_desc(&mut descriptors, cell.text_color);
                    write_opt_color_desc(&mut descriptors, cell.background_color);
                    descriptors.push(cell.alignment);
                    descriptors.extend_from_slice(&cell.rotation.to_le_bytes());
                    if let Some(m) = cell.margins {
                        descriptors.push(1);
                        descriptors.extend_from_slice(&m[0].to_le_bytes());
                        descriptors.extend_from_slice(&m[1].to_le_bytes());
                    } else {
                        descriptors.push(0);
                    }
                    descriptors.push(cell.border_mask);
                    write_opt_color_desc(&mut descriptors, cell.border_color);
                    if let Some(lw) = cell.border_lineweight {
                        descriptors.push(1);
                        descriptors.extend_from_slice(&lw.to_le_bytes());
                    } else {
                        descriptors.push(0);
                    }
                }
                push_u32(&mut descriptors, merges.len())?;
                for m in merges {
                    descriptors.extend_from_slice(&m.top_row.to_le_bytes());
                    descriptors.extend_from_slice(&m.bottom_row.to_le_bytes());
                    descriptors.extend_from_slice(&m.left_col.to_le_bytes());
                    descriptors.extend_from_slice(&m.right_col.to_le_bytes());
                }
            }
        }
    }

    let needs_v2 = entities.iter().any(|item| {
        let e = item.borrow();
        e.geometry.kind().is_v02() || (e.common.flags & ENTITY_FLAG_STALE_ASSOCIATIVITY) != 0
    });
    let tile_version = if needs_v2 {
        ENTITY_TILE_VERSION_V2
    } else {
        ENTITY_TILE_VERSION_V1
    };

    let count_2d = u32::try_from(xs_2d.len())
        .map_err(|_| Error::InvalidData("tile 2D vertex count exceeds u32"))?;
    let count_3d = u32::try_from(xs_3d.len())
        .map_err(|_| Error::InvalidData("tile 3D vertex count exceeds u32"))?;

    // Assemble final SoA buffer.
    let mut out = Vec::new();
    out.extend_from_slice(&ENTITY_TILE_MAGIC);
    out.extend_from_slice(&tile_version.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&entity_count.to_le_bytes());

    // Common dense SoA columns
    for e in entities {
        out.extend_from_slice(&e.borrow().common.entity_id.0.to_le_bytes());
    }
    for e in entities {
        out.extend_from_slice(&e.borrow().common.draw_order.to_le_bytes());
    }
    for e in entities {
        out.extend_from_slice(&e.borrow().common.layer_id.0.to_le_bytes());
    }
    for e in entities {
        out.extend_from_slice(&e.borrow().common.flags.to_le_bytes());
    }
    for e in entities {
        out.push(e.borrow().geometry.kind().to_u8());
    }

    // Sparse common override sidecars (0 bytes per entity when default ByLayer)
    push_u32(&mut out, sparse_colors.len())?;
    for &(idx, _) in &sparse_colors {
        out.extend_from_slice(&idx.to_le_bytes());
    }
    for &(_, color) in &sparse_colors {
        out.extend_from_slice(&color.to_bytes());
    }

    push_u32(&mut out, sparse_linetypes.len())?;
    for &(idx, _) in &sparse_linetypes {
        out.extend_from_slice(&idx.to_le_bytes());
    }
    for &(_, lt) in &sparse_linetypes {
        out.extend_from_slice(&lt.0.to_le_bytes());
    }

    push_u32(&mut out, sparse_lineweights.len())?;
    for &(idx, _) in &sparse_lineweights {
        out.extend_from_slice(&idx.to_le_bytes());
    }
    for &(_, lw) in &sparse_lineweights {
        out.extend_from_slice(&lw.to_le_bytes());
    }

    push_u32(&mut out, sparse_ltscales.len())?;
    for &(idx, _) in &sparse_ltscales {
        out.extend_from_slice(&idx.to_le_bytes());
    }
    for &(_, ls) in &sparse_ltscales {
        out.extend_from_slice(&ls.to_le_bytes());
    }

    push_u32(&mut out, sparse_transparencies.len())?;
    for &(idx, _) in &sparse_transparencies {
        out.extend_from_slice(&idx.to_le_bytes());
    }
    for &(_, tr) in &sparse_transparencies {
        out.push(tr);
    }

    // Sparse extrusion normals sidecar (contiguous nx, ny, nz arrays)
    push_u32(&mut out, sparse_extrusions.len())?;
    for &(idx, _) in &sparse_extrusions {
        out.extend_from_slice(&idx.to_le_bytes());
    }
    for &(_, n) in &sparse_extrusions {
        out.extend_from_slice(&n[0].to_le_bytes());
    }
    for &(_, n) in &sparse_extrusions {
        out.extend_from_slice(&n[1].to_le_bytes());
    }
    for &(_, n) in &sparse_extrusions {
        out.extend_from_slice(&n[2].to_le_bytes());
    }

    // 2D Planar SoA coordinate pool (8-lane ByteStreamSplit xs_2d, ys_2d — zero z column)
    out.extend_from_slice(&count_2d.to_le_bytes());
    out.extend_from_slice(&byte_stream_split_f64(&xs_2d)?);
    out.extend_from_slice(&byte_stream_split_f64(&ys_2d)?);

    // 3D SoA coordinate pool (8-lane ByteStreamSplit xs_3d, ys_3d, zs_3d)
    out.extend_from_slice(&count_3d.to_le_bytes());
    out.extend_from_slice(&byte_stream_split_f64(&xs_3d)?);
    out.extend_from_slice(&byte_stream_split_f64(&ys_3d)?);
    out.extend_from_slice(&byte_stream_split_f64(&zs_3d)?);

    // Per-entity scalar/topology descriptors
    push_u32(&mut out, descriptors.len())?;
    out.extend_from_slice(&descriptors);

    Ok(out)
}

/// Decodes a SoA entity tile payload into [`Entity`] records with full validation and DoS bounds.
pub fn decode_tile_entities(
    bytes: &[u8],
    limits: &Limits,
    budget: &mut WorkBudget,
) -> Result<Vec<Entity>> {
    if bytes.len() as u64 > limits.max_chunk_uncompressed_len {
        return Err(Error::BudgetExceeded {
            resource: "chunk_uncompressed_len",
            limit: limits.max_chunk_uncompressed_len,
            requested: bytes.len() as u64,
        });
    }
    let mut cursor = SchemaCursor::new(bytes);
    if cursor.read_exact::<4>()? != ENTITY_TILE_MAGIC {
        return Err(Error::InvalidData("invalid entity tile magic"));
    }
    let tile_version = cursor.read_u16()?;
    if tile_version != ENTITY_TILE_VERSION_V1 && tile_version != ENTITY_TILE_VERSION_V2 {
        return Err(Error::InvalidData("unsupported entity tile version"));
    }
    let _reserved = cursor.read_u16()?;

    let entity_count = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
    if entity_count > MAX_TILE_ENTITIES {
        return Err(Error::BudgetExceeded {
            resource: "tile_entities",
            limit: MAX_TILE_ENTITIES as u64,
            requested: entity_count as u64,
        });
    }
    budget.pay(entity_count as u64)?;

    let mut entity_ids = try_vec_with_capacity::<EntityId>(entity_count)?;
    for _ in 0..entity_count {
        entity_ids.push(EntityId::new(cursor.read_u64()?)?);
    }
    let mut draw_orders = try_vec_with_capacity::<u32>(entity_count)?;
    for _ in 0..entity_count {
        draw_orders.push(cursor.read_u32()?);
    }
    let mut layer_ids = try_vec_with_capacity::<LayerId>(entity_count)?;
    for _ in 0..entity_count {
        layer_ids.push(LayerId(cursor.read_u32()?));
    }
    let mut flags_col = try_vec_with_capacity::<u16>(entity_count)?;
    for _ in 0..entity_count {
        let f = cursor.read_u16()?;
        if tile_version == ENTITY_TILE_VERSION_V1 && (f & ENTITY_FLAG_STALE_ASSOCIATIVITY) != 0 {
            return Err(Error::InvalidData(
                "v0.2 stale associativity flag present in CTIL v1 tile",
            ));
        }
        flags_col.push(f);
    }
    let mut kinds = try_vec_with_capacity::<EntityKind>(entity_count)?;
    for _ in 0..entity_count {
        let k = EntityKind::from_u8(cursor.read_u8()?)?;
        if tile_version == ENTITY_TILE_VERSION_V1 && k.is_v02() {
            return Err(Error::InvalidData(
                "v0.2 entity kind present in CTIL v1 tile",
            ));
        }
        kinds.push(k);
    }

    let mut commons = try_vec_with_capacity::<CommonProps>(entity_count)?;
    for i in 0..entity_count {
        commons.push(CommonProps {
            entity_id: entity_ids[i],
            draw_order: draw_orders[i],
            layer_id: layer_ids[i],
            flags: flags_col[i],
            color: None,
            linetype_id: None,
            lineweight: None,
            ltscale: None,
            transparency: None,
        });
    }

    // Sparse colors
    let color_indices = read_sparse_indices(&mut cursor, entity_count, budget)?;
    for idx in color_indices {
        let color = Color::from_bytes(cursor.read_exact::<4>()?)?;
        commons[idx].color = Some(color);
    }

    // Sparse linetypes
    let lt_indices = read_sparse_indices(&mut cursor, entity_count, budget)?;
    for idx in lt_indices {
        commons[idx].linetype_id = Some(LinetypeId(cursor.read_u32()?));
    }

    // Sparse lineweights
    let lw_indices = read_sparse_indices(&mut cursor, entity_count, budget)?;
    for idx in lw_indices {
        commons[idx].lineweight = Some(cursor.read_i16()?);
    }

    // Sparse ltscales
    let ls_indices = read_sparse_indices(&mut cursor, entity_count, budget)?;
    for idx in ls_indices {
        let val = cursor.read_finite_f64("common.ltscale")?;
        if val <= 0.0 {
            return Err(Error::InvalidData("common.ltscale must be > 0"));
        }
        commons[idx].ltscale = Some(val);
    }

    // Sparse transparencies
    let tr_indices = read_sparse_indices(&mut cursor, entity_count, budget)?;
    for idx in tr_indices {
        commons[idx].transparency = Some(cursor.read_u8()?);
    }

    // Sparse extrusions
    let ext_indices = read_sparse_indices(&mut cursor, entity_count, budget)?;
    let ext_count = ext_indices.len();
    let mut ext_nx = try_vec_with_capacity::<f64>(ext_count)?;
    for _ in 0..ext_count {
        ext_nx.push(cursor.read_finite_f64("extrusion.x")?);
    }
    let mut ext_ny = try_vec_with_capacity::<f64>(ext_count)?;
    for _ in 0..ext_count {
        ext_ny.push(cursor.read_finite_f64("extrusion.y")?);
    }
    let mut ext_nz = try_vec_with_capacity::<f64>(ext_count)?;
    for _ in 0..ext_count {
        ext_nz.push(cursor.read_finite_f64("extrusion.z")?);
    }
    let mut extrusions = try_vec_with_capacity::<Option<[f64; 3]>>(entity_count)?;
    extrusions.resize(entity_count, None);
    for (k, &ent_idx) in ext_indices.iter().enumerate() {
        extrusions[ent_idx] = Some([ext_nx[k], ext_ny[k], ext_nz[k]]);
    }

    // 2D Planar coordinate pool (8-lane ByteStreamSplit)
    let count_2d = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
    if count_2d > MAX_TILE_VERTICES {
        return Err(Error::BudgetExceeded {
            resource: "tile_vertices_2d",
            limit: MAX_TILE_VERTICES as u64,
            requested: count_2d as u64,
        });
    }
    let _ = checked_mul_usize(count_2d, 16)?;
    let bytes_2d = checked_mul_usize(count_2d, 8)?;
    budget.pay(count_2d as u64)?;
    let xs_2d = byte_stream_unsplit_f64(cursor.read_slice(bytes_2d)?)?;
    for &v in &xs_2d {
        validate_finite_f64(v, "coord_2d.x")?;
    }
    let ys_2d = byte_stream_unsplit_f64(cursor.read_slice(bytes_2d)?)?;
    for &v in &ys_2d {
        validate_finite_f64(v, "coord_2d.y")?;
    }

    // 3D coordinate pool (8-lane ByteStreamSplit)
    let count_3d = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
    if count_3d > MAX_TILE_VERTICES {
        return Err(Error::BudgetExceeded {
            resource: "tile_vertices_3d",
            limit: MAX_TILE_VERTICES as u64,
            requested: count_3d as u64,
        });
    }
    let _ = checked_mul_usize(count_3d, 24)?;
    let bytes_3d = checked_mul_usize(count_3d, 8)?;
    budget.pay(count_3d as u64)?;
    let xs_3d = byte_stream_unsplit_f64(cursor.read_slice(bytes_3d)?)?;
    for &v in &xs_3d {
        validate_finite_f64(v, "coord_3d.x")?;
    }
    let ys_3d = byte_stream_unsplit_f64(cursor.read_slice(bytes_3d)?)?;
    for &v in &ys_3d {
        validate_finite_f64(v, "coord_3d.y")?;
    }
    let zs_3d = byte_stream_unsplit_f64(cursor.read_slice(bytes_3d)?)?;
    for &v in &zs_3d {
        validate_finite_f64(v, "coord_3d.z")?;
    }

    let desc_len = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
    let desc_bytes = cursor.read_slice(desc_len)?;
    if cursor.remaining() != 0 {
        return Err(Error::InvalidData(
            "unexpected trailing bytes in entity tile",
        ));
    }

    let mut dcur = SchemaCursor::new(desc_bytes);
    let mut pos_2d: usize = 0;
    let mut pos_3d: usize = 0;
    let mut entities = try_vec_with_capacity::<Entity>(entity_count)?;

    for (i, common) in commons.into_iter().enumerate() {
        let kind = kinds[i];
        let extrusion = extrusions[i];

        let geometry = match kind {
            EntityKind::LwPolyline => {
                let v_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                let closed = read_bool(&mut dcur, "lwpolyline.closed")?;
                let elevation = dcur.read_finite_f64("lwpolyline.elevation")?;
                let vertices = take_points_2d(&xs_2d, &ys_2d, &mut pos_2d, v_count)?;
                let bulge_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if bulge_count > v_count {
                    return Err(Error::InvalidData(
                        "lwpolyline bulge count exceeds vertices",
                    ));
                }
                budget.pay(bulge_count as u64)?;
                let mut bulges = try_vec_with_capacity::<(u32, f64)>(bulge_count)?;
                for _ in 0..bulge_count {
                    let idx = dcur.read_u32()?;
                    let b = dcur.read_finite_f64("lwpolyline.bulge")?;
                    bulges.push((idx, b));
                }
                let width_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if width_count > v_count {
                    return Err(Error::InvalidData(
                        "lwpolyline width count exceeds vertices",
                    ));
                }
                budget.pay(width_count as u64)?;
                let mut widths = try_vec_with_capacity::<(u32, f64, f64)>(width_count)?;
                for _ in 0..width_count {
                    let idx = dcur.read_u32()?;
                    let sw = dcur.read_finite_f64("lwpolyline.start_width")?;
                    let ew = dcur.read_finite_f64("lwpolyline.end_width")?;
                    widths.push((idx, sw, ew));
                }
                EntityGeometry::LwPolyline {
                    vertices,
                    bulges,
                    widths,
                    closed,
                    elevation,
                    extrusion,
                }
            }
            EntityKind::Hatch => {
                let loop_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if loop_count > MAX_HATCH_LOOPS {
                    return Err(Error::BudgetExceeded {
                        resource: "hatch_loops",
                        limit: MAX_HATCH_LOOPS as u64,
                        requested: loop_count as u64,
                    });
                }
                budget.pay(loop_count as u64)?;
                let mut loops = try_vec_with_capacity::<HatchLoop>(loop_count)?;
                for _ in 0..loop_count {
                    let v_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                    let vertices = take_points_2d(&xs_2d, &ys_2d, &mut pos_2d, v_count)?;
                    let bulge_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                    if bulge_count > v_count {
                        return Err(Error::InvalidData("hatch bulge count exceeds vertices"));
                    }
                    budget.pay(bulge_count as u64)?;
                    let mut bulges = try_vec_with_capacity::<(u32, f64)>(bulge_count)?;
                    for _ in 0..bulge_count {
                        let idx = dcur.read_u32()?;
                        let b = dcur.read_finite_f64("hatch.bulge")?;
                        bulges.push((idx, b));
                    }
                    loops.push(HatchLoop { vertices, bulges });
                }
                let pattern_name = StringId(dcur.read_u32()?);
                let solid = read_bool(&mut dcur, "hatch.solid")?;
                let angle = dcur.read_finite_f64("hatch.angle")?;
                let scale = dcur.read_finite_f64("hatch.scale")?;
                let elevation = dcur.read_finite_f64("hatch.elevation")?;
                EntityGeometry::Hatch {
                    loops,
                    pattern_name,
                    solid,
                    angle,
                    scale,
                    elevation,
                    extrusion,
                }
            }
            EntityKind::Point => {
                let p = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                EntityGeometry::Point(p)
            }
            EntityKind::Line => {
                let start = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let end = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                EntityGeometry::Line { start, end }
            }
            EntityKind::Circle => {
                let center = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let radius = dcur.read_finite_f64("circle.radius")?;
                EntityGeometry::Circle {
                    center,
                    radius,
                    extrusion,
                }
            }
            EntityKind::Arc => {
                let center = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let radius = dcur.read_finite_f64("arc.radius")?;
                let start_angle = dcur.read_finite_f64("arc.start_angle")?;
                let end_angle = dcur.read_finite_f64("arc.end_angle")?;
                EntityGeometry::Arc {
                    center,
                    radius,
                    start_angle,
                    end_angle,
                    extrusion,
                }
            }
            EntityKind::Ellipse => {
                let center = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let major_axis = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let minor_ratio = dcur.read_finite_f64("ellipse.minor_ratio")?;
                let start_param = dcur.read_finite_f64("ellipse.start_param")?;
                let end_param = dcur.read_finite_f64("ellipse.end_param")?;
                EntityGeometry::Ellipse {
                    center,
                    major_axis,
                    minor_ratio,
                    start_param,
                    end_param,
                    extrusion,
                }
            }
            EntityKind::Polyline3d => {
                let v_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                let closed = read_bool(&mut dcur, "polyline3d.closed")?;
                let vertices = take_points_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d, v_count)?;
                EntityGeometry::Polyline3d { vertices, closed }
            }
            EntityKind::Spline => {
                let degree = dcur.read_u16()?;
                if degree == 0 || degree > MAX_SPLINE_DEGREE {
                    return Err(Error::InvalidData("spline degree out of range 1..=64"));
                }
                let closed = read_bool(&mut dcur, "spline.closed")?;
                let knot_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if knot_count > MAX_SPLINE_KNOTS {
                    return Err(Error::BudgetExceeded {
                        resource: "spline_knots",
                        limit: MAX_SPLINE_KNOTS as u64,
                        requested: knot_count as u64,
                    });
                }
                budget.pay(knot_count as u64)?;
                let mut knots = try_vec_with_capacity::<f64>(knot_count)?;
                for _ in 0..knot_count {
                    knots.push(dcur.read_finite_f64("spline.knot")?);
                }
                let cp_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                let control_points = take_points_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d, cp_count)?;
                let weight_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if weight_count != 0 && weight_count != cp_count {
                    return Err(Error::InvalidData(
                        "spline weights length must be 0 or match control_points",
                    ));
                }
                budget.pay(weight_count as u64)?;
                let mut weights = try_vec_with_capacity::<f64>(weight_count)?;
                for _ in 0..weight_count {
                    weights.push(dcur.read_finite_f64("spline.weight")?);
                }
                EntityGeometry::Spline {
                    degree,
                    knots,
                    control_points,
                    weights,
                    closed,
                }
            }
            EntityKind::Text => {
                let position = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let has_align = read_bool(&mut dcur, "text.has_align")?;
                let align_point = if has_align {
                    Some(take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?)
                } else {
                    None
                };
                let height = dcur.read_finite_f64("text.height")?;
                let rotation = dcur.read_finite_f64("text.rotation")?;
                let text = StringId(dcur.read_u32()?);
                let style_id = TextStyleId(dcur.read_u32()?);
                let h_align = dcur.read_u8()?;
                let v_align = dcur.read_u8()?;
                EntityGeometry::Text {
                    position,
                    align_point,
                    height,
                    rotation,
                    text,
                    style_id,
                    h_align,
                    v_align,
                    extrusion,
                }
            }
            EntityKind::MText => {
                let position = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let width = dcur.read_finite_f64("mtext.width")?;
                let height = dcur.read_finite_f64("mtext.height")?;
                let rotation = dcur.read_finite_f64("mtext.rotation")?;
                let text = StringId(dcur.read_u32()?);
                let style_id = TextStyleId(dcur.read_u32()?);
                let attachment = dcur.read_u8()?;
                EntityGeometry::MText {
                    position,
                    width,
                    height,
                    rotation,
                    text,
                    style_id,
                    attachment,
                    extrusion,
                }
            }
            EntityKind::BlockInsert => {
                let position = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let scale = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let block_id = BlockId(dcur.read_u32()?);
                let rotation = dcur.read_finite_f64("block_insert.rotation")?;
                let rows = dcur.read_u16()?;
                let cols = dcur.read_u16()?;
                let row_spacing = dcur.read_finite_f64("block_insert.row_spacing")?;
                let col_spacing = dcur.read_finite_f64("block_insert.col_spacing")?;
                EntityGeometry::BlockInsert {
                    block_id,
                    position,
                    scale,
                    rotation,
                    rows,
                    cols,
                    row_spacing,
                    col_spacing,
                    extrusion,
                }
            }
            EntityKind::Dimension => {
                let dim_style_id = DimStyleId(dcur.read_u32()?);
                let overrides = DimStyleOverrides::decode_from_slice(dcur.bytes, &mut dcur.pos)?;
                let kind_tag = dcur.read_u8()?;
                let dim_kind = match kind_tag {
                    0 => {
                        let def_point_1 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let def_point_2 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let dim_line_point = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let rotation = dcur.read_finite_f64("dimension.rotation")?;
                        let oblique_angle = dcur.read_finite_f64("dimension.oblique_angle")?;
                        DimensionKind::Linear {
                            def_point_1,
                            def_point_2,
                            dim_line_point,
                            rotation,
                            oblique_angle,
                        }
                    }
                    1 => {
                        let def_point_1 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let def_point_2 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let dim_line_point = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let oblique_angle = dcur.read_finite_f64("dimension.oblique_angle")?;
                        DimensionKind::Aligned {
                            def_point_1,
                            def_point_2,
                            dim_line_point,
                            oblique_angle,
                        }
                    }
                    2 => {
                        let line1_start = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let line1_end = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let line2_start = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let line2_end = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let arc_point = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        DimensionKind::Angular {
                            line1_start,
                            line1_end,
                            line2_start,
                            line2_end,
                            arc_point,
                        }
                    }
                    3 => {
                        let vertex = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let point_1 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let point_2 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let arc_point = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        DimensionKind::Angular3P {
                            vertex,
                            point_1,
                            point_2,
                            arc_point,
                        }
                    }
                    4 => {
                        let chord_point_1 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let chord_point_2 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let leader_length = dcur.read_finite_f64("dimension.leader_length")?;
                        DimensionKind::Diameter {
                            chord_point_1,
                            chord_point_2,
                            leader_length,
                        }
                    }
                    5 => {
                        let center = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let chord_point = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let leader_length = dcur.read_finite_f64("dimension.leader_length")?;
                        DimensionKind::Radius {
                            center,
                            chord_point,
                            leader_length,
                        }
                    }
                    6 => {
                        let feature_point = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let leader_end = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let is_x_datum = read_bool(&mut dcur, "dimension.is_x_datum")?;
                        let origin = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        DimensionKind::Ordinate {
                            feature_point,
                            leader_end,
                            is_x_datum,
                            origin,
                        }
                    }
                    7 => {
                        let center = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let point_1 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let point_2 = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let arc_point = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let is_partial = read_bool(&mut dcur, "dimension.is_partial")?;
                        DimensionKind::ArcLength {
                            center,
                            point_1,
                            point_2,
                            arc_point,
                            is_partial,
                        }
                    }
                    _ => return Err(Error::InvalidData("unknown DimensionKind tag")),
                };
                let text_midpoint = if read_bool(&mut dcur, "dimension.has_text_midpoint")? {
                    Some(take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?)
                } else {
                    None
                };
                let text_override = read_opt_u32_desc(&mut dcur)?.map(StringId);
                let text_rotation = dcur.read_finite_f64("dimension.text_rotation")?;
                let attachment_point = dcur.read_u8()?;
                let actual_measurement =
                    if read_bool(&mut dcur, "dimension.has_actual_measurement")? {
                        Some(dcur.read_finite_f64("dimension.actual_measurement")?)
                    } else {
                        None
                    };
                let assoc_block_id = read_opt_u32_desc(&mut dcur)?.map(BlockId);
                let associative = decode_opt_associative(&mut dcur, budget)?;
                EntityGeometry::Dimension {
                    dim_style_id,
                    overrides,
                    kind: dim_kind,
                    text_midpoint,
                    text_override,
                    text_rotation,
                    attachment_point,
                    actual_measurement,
                    assoc_block_id,
                    associative,
                    extrusion,
                }
            }
            EntityKind::Viewport => {
                let center = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let view_target = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let view_direction = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let width = dcur.read_finite_f64("viewport.width")?;
                let height = dcur.read_finite_f64("viewport.height")?;
                let vc_x = dcur.read_finite_f64("viewport.view_center.x")?;
                let vc_y = dcur.read_finite_f64("viewport.view_center.y")?;
                let view_height = dcur.read_finite_f64("viewport.view_height")?;
                let twist_angle = dcur.read_finite_f64("viewport.twist_angle")?;
                let lens_length = dcur.read_finite_f64("viewport.lens_length")?;
                let front_clip_z = dcur.read_finite_f64("viewport.front_clip_z")?;
                let back_clip_z = dcur.read_finite_f64("viewport.back_clip_z")?;
                let viewport_number = dcur.read_i16()?;
                let status_flags = dcur.read_u32()?;
                let clip = match dcur.read_u8()? {
                    0 => None,
                    1 => Some(ViewportClip::EntityRef(EntityId::new(dcur.read_u64()?)?)),
                    2 => {
                        let v_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                        let vertices = take_points_2d(&xs_2d, &ys_2d, &mut pos_2d, v_count)?;
                        let b_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                        if b_count > v_count {
                            return Err(Error::InvalidData(
                                "viewport clip bulge count exceeds vertices",
                            ));
                        }
                        budget.pay(b_count as u64)?;
                        let mut bulges = try_vec_with_capacity::<(u32, f64)>(b_count)?;
                        for _ in 0..b_count {
                            let idx = dcur.read_u32()?;
                            let b = dcur.read_finite_f64("viewport.clip.bulge")?;
                            bulges.push((idx, b));
                        }
                        Some(ViewportClip::InlineLoop { vertices, bulges })
                    }
                    _ => return Err(Error::InvalidData("unknown ViewportClip tag")),
                };
                let ovr_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if ovr_count > MAX_VIEWPORT_LAYER_OVERRIDES {
                    return Err(Error::BudgetExceeded {
                        resource: "viewport_layer_overrides",
                        limit: MAX_VIEWPORT_LAYER_OVERRIDES as u64,
                        requested: ovr_count as u64,
                    });
                }
                budget.pay(ovr_count as u64)?;
                let mut layer_overrides =
                    try_vec_with_capacity::<ViewportLayerOverride>(ovr_count)?;
                for _ in 0..ovr_count {
                    let layer_id = LayerId(dcur.read_u32()?);
                    let frozen = read_bool(&mut dcur, "viewport.layer_override.frozen")?;
                    let color = read_opt_color_desc(&mut dcur)?;
                    let linetype_id = read_opt_u32_desc(&mut dcur)?.map(LinetypeId);
                    let lineweight = if read_bool(&mut dcur, "viewport.layer_override.has_lw")? {
                        Some(dcur.read_i16()?)
                    } else {
                        None
                    };
                    let transparency = if read_bool(&mut dcur, "viewport.layer_override.has_tr")? {
                        Some(dcur.read_u8()?)
                    } else {
                        None
                    };
                    layer_overrides.push(ViewportLayerOverride {
                        layer_id,
                        frozen,
                        color,
                        linetype_id,
                        lineweight,
                        transparency,
                    });
                }
                EntityGeometry::Viewport {
                    center,
                    width,
                    height,
                    view_center: [vc_x, vc_y],
                    view_target,
                    view_direction,
                    view_height,
                    twist_angle,
                    lens_length,
                    front_clip_z,
                    back_clip_z,
                    viewport_number,
                    status_flags,
                    clip,
                    layer_overrides,
                }
            }
            EntityKind::Ray => {
                let origin = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let direction = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                EntityGeometry::Ray { origin, direction }
            }
            EntityKind::XLine => {
                let origin = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let direction = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                EntityGeometry::XLine { origin, direction }
            }
            EntityKind::Leader => {
                let v_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                let vertices = take_points_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d, v_count)?;
                let horizontal_dir = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let dim_style_id = DimStyleId(dcur.read_u32()?);
                let overrides = DimStyleOverrides::decode_from_slice(dcur.bytes, &mut dcur.pos)?;
                let annotation_ref = if read_bool(&mut dcur, "leader.has_annotation_ref")? {
                    Some(EntityId::new(dcur.read_u64()?)?)
                } else {
                    None
                };
                let annotation_type = dcur.read_u8()?;
                let arrowhead_enabled = read_bool(&mut dcur, "leader.arrowhead_enabled")?;
                let hookline_enabled = read_bool(&mut dcur, "leader.hookline_enabled")?;
                let hookline_positive_x = read_bool(&mut dcur, "leader.hookline_positive_x")?;
                let spline_path = read_bool(&mut dcur, "leader.spline_path")?;
                let text_height = dcur.read_finite_f64("leader.text_height")?;
                let text_width = dcur.read_finite_f64("leader.text_width")?;
                let associative = decode_opt_associative(&mut dcur, budget)?;
                EntityGeometry::Leader {
                    vertices,
                    dim_style_id,
                    overrides,
                    annotation_ref,
                    annotation_type,
                    arrowhead_enabled,
                    hookline_enabled,
                    hookline_positive_x,
                    spline_path,
                    horizontal_dir,
                    text_height,
                    text_width,
                    associative,
                    extrusion,
                }
            }
            EntityKind::MLeader => {
                let style_id = MLeaderStyleId(dcur.read_u32()?);
                let cluster_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if cluster_count > MAX_MLEADER_CLUSTERS {
                    return Err(Error::BudgetExceeded {
                        resource: "mleader_clusters",
                        limit: MAX_MLEADER_CLUSTERS as u64,
                        requested: cluster_count as u64,
                    });
                }
                budget.pay(cluster_count as u64)?;
                let mut leader_clusters = try_vec_with_capacity::<MLeaderCluster>(cluster_count)?;
                for _ in 0..cluster_count {
                    let landing_point = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                    let dogleg_vector = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                    let dogleg_length = dcur.read_finite_f64("mleader.dogleg_length")?;
                    let line_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                    if line_count > MAX_MLEADER_LINES {
                        return Err(Error::BudgetExceeded {
                            resource: "mleader_lines",
                            limit: MAX_MLEADER_LINES as u64,
                            requested: line_count as u64,
                        });
                    }
                    budget.pay(line_count as u64)?;
                    let mut lines = try_vec_with_capacity::<MLeaderLine>(line_count)?;
                    for _ in 0..line_count {
                        let v_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                        let vertices =
                            take_points_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d, v_count)?;
                        lines.push(MLeaderLine { vertices });
                    }
                    leader_clusters.push(MLeaderCluster {
                        landing_point,
                        dogleg_vector,
                        dogleg_length,
                        lines,
                    });
                }
                let content = match dcur.read_u8()? {
                    0 => MLeaderContent::None,
                    1 => {
                        let position = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let direction = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let text = StringId(dcur.read_u32()?);
                        let text_style_id = TextStyleId(dcur.read_u32()?);
                        let text_height = dcur.read_finite_f64("mleader.mtext.text_height")?;
                        let width = dcur.read_finite_f64("mleader.mtext.width")?;
                        let rotation = dcur.read_finite_f64("mleader.mtext.rotation")?;
                        let attachment = dcur.read_u8()?;
                        let color = Color::from_bytes(dcur.read_exact::<4>()?)?;
                        MLeaderContent::MText {
                            position,
                            direction,
                            text,
                            text_style_id,
                            text_height,
                            width,
                            rotation,
                            attachment,
                            color,
                        }
                    }
                    2 => {
                        let position = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let b_scale = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                        let block_id = BlockId(dcur.read_u32()?);
                        let rotation = dcur.read_finite_f64("mleader.block.rotation")?;
                        let color = Color::from_bytes(dcur.read_exact::<4>()?)?;
                        let attr_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                        if attr_count > MAX_MLEADER_ATTRIBUTES {
                            return Err(Error::BudgetExceeded {
                                resource: "mleader_attributes",
                                limit: MAX_MLEADER_ATTRIBUTES as u64,
                                requested: attr_count as u64,
                            });
                        }
                        budget.pay(attr_count as u64)?;
                        let mut attributes =
                            try_vec_with_capacity::<(StringId, StringId)>(attr_count)?;
                        for _ in 0..attr_count {
                            let tag = StringId(dcur.read_u32()?);
                            let val = StringId(dcur.read_u32()?);
                            attributes.push((tag, val));
                        }
                        MLeaderContent::Block {
                            block_id,
                            position,
                            scale: b_scale,
                            rotation,
                            color,
                            attributes,
                        }
                    }
                    _ => return Err(Error::InvalidData("unknown MLeaderContent tag")),
                };
                let scale = dcur.read_finite_f64("mleader.scale")?;
                let leader_type = dcur.read_u8()?;
                let enable_landing = read_bool(&mut dcur, "mleader.enable_landing")?;
                let enable_dogleg = read_bool(&mut dcur, "mleader.enable_dogleg")?;
                let associative = decode_opt_associative(&mut dcur, budget)?;
                EntityGeometry::MLeader {
                    style_id,
                    leader_clusters,
                    content,
                    scale,
                    leader_type,
                    enable_landing,
                    enable_dogleg,
                    associative,
                    extrusion,
                }
            }
            EntityKind::Table => {
                let position = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let direction = take_point_3d(&xs_3d, &ys_3d, &zs_3d, &mut pos_3d)?;
                let style_id = TableStyleId(dcur.read_u32()?);
                let rows = dcur.read_u32()?;
                let cols = dcur.read_u32()?;
                if rows == 0 || cols == 0 {
                    return Err(Error::InvalidData("table rows and cols must be >= 1"));
                }
                let total_cells = u64::from(rows).saturating_mul(u64::from(cols));
                if total_cells > MAX_TABLE_CELLS {
                    return Err(Error::BudgetExceeded {
                        resource: "table_cells",
                        limit: MAX_TABLE_CELLS,
                        requested: total_cells,
                    });
                }
                let rows_usize = try_u64_to_usize(u64::from(rows))?;
                let cols_usize = try_u64_to_usize(u64::from(cols))?;
                budget.pay(u64::from(rows).saturating_add(u64::from(cols)))?;
                let mut row_heights = try_vec_with_capacity::<f64>(rows_usize)?;
                for _ in 0..rows_usize {
                    row_heights.push(dcur.read_finite_f64("table.row_height")?);
                }
                let mut col_widths = try_vec_with_capacity::<f64>(cols_usize)?;
                for _ in 0..cols_usize {
                    col_widths.push(dcur.read_finite_f64("table.col_width")?);
                }
                let flow_direction = dcur.read_u8()?;
                let cell_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if (cell_count as u64) > total_cells {
                    return Err(Error::InvalidData("table cells count exceeds rows * cols"));
                }
                budget.pay(cell_count as u64)?;
                let mut cells = try_vec_with_capacity::<TableCell>(cell_count)?;
                for _ in 0..cell_count {
                    let row = dcur.read_u32()?;
                    let col = dcur.read_u32()?;
                    let content = match dcur.read_u8()? {
                        0 => TableCellContent::Empty,
                        1 => TableCellContent::Text(StringId(dcur.read_u32()?)),
                        2 => {
                            let block_id = BlockId(dcur.read_u32()?);
                            let scale = dcur.read_finite_f64("table.cell.block.scale")?;
                            let rotation = dcur.read_finite_f64("table.cell.block.rotation")?;
                            let auto_fit = read_bool(&mut dcur, "table.cell.block.auto_fit")?;
                            TableCellContent::Block {
                                block_id,
                                scale,
                                rotation,
                                auto_fit,
                            }
                        }
                        _ => return Err(Error::InvalidData("unknown TableCellContent tag")),
                    };
                    let text_style_id = read_opt_u32_desc(&mut dcur)?.map(TextStyleId);
                    let text_height = if read_bool(&mut dcur, "table.cell.has_text_height")? {
                        Some(dcur.read_finite_f64("table.cell.text_height")?)
                    } else {
                        None
                    };
                    let text_color = read_opt_color_desc(&mut dcur)?;
                    let background_color = read_opt_color_desc(&mut dcur)?;
                    let alignment = dcur.read_u8()?;
                    let rotation = dcur.read_finite_f64("table.cell.rotation")?;
                    let margins = if read_bool(&mut dcur, "table.cell.has_margins")? {
                        let h = dcur.read_finite_f64("table.cell.margins.h")?;
                        let v = dcur.read_finite_f64("table.cell.margins.v")?;
                        Some([h, v])
                    } else {
                        None
                    };
                    let border_mask = dcur.read_u8()?;
                    let border_color = read_opt_color_desc(&mut dcur)?;
                    let border_lineweight = if read_bool(&mut dcur, "table.cell.has_border_lw")? {
                        Some(dcur.read_i16()?)
                    } else {
                        None
                    };
                    cells.push(TableCell {
                        row,
                        col,
                        content,
                        text_style_id,
                        text_height,
                        text_color,
                        background_color,
                        alignment,
                        rotation,
                        margins,
                        border_mask,
                        border_color,
                        border_lineweight,
                    });
                }
                let merge_count = try_u64_to_usize(u64::from(dcur.read_u32()?))?;
                if merge_count > MAX_TABLE_MERGES {
                    return Err(Error::BudgetExceeded {
                        resource: "table_merges",
                        limit: MAX_TABLE_MERGES as u64,
                        requested: merge_count as u64,
                    });
                }
                budget.pay(merge_count as u64)?;
                let mut merges = try_vec_with_capacity::<TableCellMerge>(merge_count)?;
                for _ in 0..merge_count {
                    let top_row = dcur.read_u32()?;
                    let bottom_row = dcur.read_u32()?;
                    let left_col = dcur.read_u32()?;
                    let right_col = dcur.read_u32()?;
                    merges.push(TableCellMerge {
                        top_row,
                        bottom_row,
                        left_col,
                        right_col,
                    });
                }
                EntityGeometry::Table {
                    style_id,
                    position,
                    direction,
                    rows,
                    cols,
                    row_heights,
                    col_widths,
                    flow_direction,
                    cells,
                    merges,
                    extrusion,
                }
            }
        };

        let entity = Entity { common, geometry };
        entity.validate()?;
        entities.push(entity);
    }

    if pos_2d != count_2d || pos_3d != count_3d || dcur.remaining() != 0 {
        return Err(Error::InvalidData(
            "entity tile coordinate pool or descriptor length mismatch",
        ));
    }

    Ok(entities)
}

/// Encodes proxy geometry entities into a canonical `CTIL` (`v1` if core-only, `v2` if extended
/// entities are present) byte payload suitable for storage in a `CBLB` blob chunk.
pub fn encode_proxy_geometry(entities: &[Entity]) -> Result<Vec<u8>> {
    encode_tile_entities(entities)
}

/// Validates and decodes a `CTIL` proxy geometry payload stored inside a `CBLB` blob chunk.
pub fn decode_proxy_geometry(
    bytes: &[u8],
    limits: &Limits,
    budget: &mut WorkBudget,
) -> Result<Vec<Entity>> {
    decode_tile_entities(bytes, limits, budget)
}

/// Exact Kay-Kajiya 3D slab intersection test for an infinite [`EntityGeometry::Ray`]
/// (`is_ray = true`, `t >= 0.0`) or [`EntityGeometry::XLine`] (`is_ray = false`, `t in (-inf, +inf)`)
/// against a finite [`Aabb3`].
#[must_use]
pub(crate) fn ray_or_xline_intersects_aabb(
    origin: [f64; 3],
    direction: [f64; 3],
    is_ray: bool,
    bbox: &Aabb3,
) -> bool {
    let mut t_min = if is_ray { 0.0 } else { f64::NEG_INFINITY };
    let mut t_max = f64::INFINITY;

    for i in 0..3 {
        let d = direction[i];
        if d == 0.0 {
            if origin[i] < bbox.min[i] || origin[i] > bbox.max[i] {
                return false;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (bbox.min[i] - origin[i]) * inv;
            let mut t2 = (bbox.max[i] - origin[i]) * inv;
            if t1 > t2 {
                core::mem::swap(&mut t1, &mut t2);
            }
            if t1 > t_min {
                t_min = t1;
            }
            if t2 < t_max {
                t_max = t2;
            }
            if t_min > t_max {
                return false;
            }
        }
    }

    if is_ray {
        t_max >= t_min && t_max >= 0.0
    } else {
        t_max >= t_min
    }
}

fn vec3_len(v: [f64; 3]) -> f64 {
    math_sqrt_f64(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
}

fn validate_nonzero_dir3(v: [f64; 3], label: &'static str) -> Result<()> {
    validate_finite_point3(v, label)?;
    let len = vec3_len(v);
    if !len.is_finite() || len <= DEFAULT_NORMAL_EPS {
        return Err(Error::InvalidData(label));
    }
    Ok(())
}

fn fp_point3(buf: &mut Vec<u8>, p: [f64; 3]) {
    for v in p {
        buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }
}

fn fp_opt_u32(buf: &mut Vec<u8>, val: Option<u32>) {
    match val {
        None => buf.push(0),
        Some(v) => {
            buf.push(1);
            buf.extend_from_slice(&v.to_le_bytes());
        }
    }
}

fn fp_opt_color(buf: &mut Vec<u8>, val: Option<Color>) {
    match val {
        None => buf.push(0),
        Some(c) => {
            buf.push(1);
            buf.extend_from_slice(&c.to_bytes());
        }
    }
}

fn fp_opt_associative(buf: &mut Vec<u8>, assoc: Option<&AssociativeBinding>) {
    match assoc {
        None => buf.push(0),
        Some(b) => {
            buf.push(1);
            buf.push(b.on_delete.to_u8());
            buf.push(b.on_target_modify.to_u8());
            buf.extend_from_slice(&(b.anchors.len() as u64).to_le_bytes());
            for a in &b.anchors {
                buf.extend_from_slice(&a.target_id.0.to_le_bytes());
                encode_sub_element(buf, a.sub_element);
                buf.extend_from_slice(&a.target_fingerprint.to_le_bytes());
            }
        }
    }
}

fn write_opt_u32_desc(out: &mut Vec<u8>, val: Option<u32>) {
    match val {
        None => out.push(0),
        Some(v) => {
            out.push(1);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

fn write_opt_color_desc(out: &mut Vec<u8>, val: Option<Color>) {
    match val {
        None => out.push(0),
        Some(c) => {
            out.push(1);
            out.extend_from_slice(&c.to_bytes());
        }
    }
}

fn read_opt_u32_desc(cursor: &mut SchemaCursor<'_>) -> Result<Option<u32>> {
    match cursor.read_u8()? {
        0 => Ok(None),
        1 => Ok(Some(cursor.read_u32()?)),
        _ => Err(Error::InvalidData(
            "invalid Option<u32> presence tag in tile",
        )),
    }
}

fn read_opt_color_desc(cursor: &mut SchemaCursor<'_>) -> Result<Option<Color>> {
    match cursor.read_u8()? {
        0 => Ok(None),
        1 => Ok(Some(Color::from_bytes(cursor.read_exact::<4>()?)?)),
        _ => Err(Error::InvalidData(
            "invalid Option<Color> presence tag in tile",
        )),
    }
}

fn encode_sub_element(out: &mut Vec<u8>, sub: SubElementRef) {
    match sub {
        SubElementRef::WholeEntity => out.push(0),
        SubElementRef::Vertex(i) => {
            out.push(1);
            out.extend_from_slice(&i.to_le_bytes());
        }
        SubElementRef::Edge(i) => {
            out.push(2);
            out.extend_from_slice(&i.to_le_bytes());
        }
        SubElementRef::ArcCenter => out.push(3),
        SubElementRef::ArcStart => out.push(4),
        SubElementRef::ArcEnd => out.push(5),
        SubElementRef::Midpoint(i) => {
            out.push(6);
            out.extend_from_slice(&i.to_le_bytes());
        }
        SubElementRef::Custom { kind, index } => {
            out.push(7);
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&index.to_le_bytes());
        }
    }
}

fn decode_sub_element(cursor: &mut SchemaCursor<'_>) -> Result<SubElementRef> {
    match cursor.read_u8()? {
        0 => Ok(SubElementRef::WholeEntity),
        1 => Ok(SubElementRef::Vertex(cursor.read_u32()?)),
        2 => Ok(SubElementRef::Edge(cursor.read_u32()?)),
        3 => Ok(SubElementRef::ArcCenter),
        4 => Ok(SubElementRef::ArcStart),
        5 => Ok(SubElementRef::ArcEnd),
        6 => Ok(SubElementRef::Midpoint(cursor.read_u32()?)),
        7 => {
            let kind = cursor.read_u16()?;
            let index = cursor.read_u32()?;
            Ok(SubElementRef::Custom { kind, index })
        }
        _ => Err(Error::InvalidData("unknown SubElementRef tag")),
    }
}

fn encode_opt_associative(out: &mut Vec<u8>, assoc: Option<&AssociativeBinding>) -> Result<()> {
    match assoc {
        None => {
            out.push(0);
            Ok(())
        }
        Some(b) => {
            out.push(1);
            out.push(b.on_delete.to_u8());
            out.push(b.on_target_modify.to_u8());
            push_u32(out, b.anchors.len())?;
            for a in &b.anchors {
                out.extend_from_slice(&a.target_id.0.to_le_bytes());
                encode_sub_element(out, a.sub_element);
                out.extend_from_slice(&a.target_fingerprint.to_le_bytes());
            }
            Ok(())
        }
    }
}

fn decode_opt_associative(
    cursor: &mut SchemaCursor<'_>,
    budget: &mut WorkBudget,
) -> Result<Option<AssociativeBinding>> {
    match cursor.read_u8()? {
        0 => Ok(None),
        1 => {
            let on_delete = OnDeletePolicy::from_u8(cursor.read_u8()?)?;
            let on_target_modify = OnTargetModifyPolicy::from_u8(cursor.read_u8()?)?;
            let count = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
            if count == 0 {
                return Err(Error::InvalidData(
                    "associative binding must have at least one anchor",
                ));
            }
            if count > MAX_ASSOCIATIVE_ANCHORS {
                return Err(Error::BudgetExceeded {
                    resource: "associative_anchors",
                    limit: MAX_ASSOCIATIVE_ANCHORS as u64,
                    requested: count as u64,
                });
            }
            budget.pay(count as u64)?;
            let mut anchors = try_vec_with_capacity::<AssociativeAnchor>(count)?;
            for _ in 0..count {
                let target_id = EntityId::new(cursor.read_u64()?)?;
                let sub_element = decode_sub_element(cursor)?;
                let target_fingerprint = cursor.read_u64()?;
                anchors.push(AssociativeAnchor {
                    target_id,
                    sub_element,
                    target_fingerprint,
                });
            }
            Ok(Some(AssociativeBinding {
                anchors,
                on_delete,
                on_target_modify,
            }))
        }
        _ => Err(Error::InvalidData(
            "invalid Option<AssociativeBinding> presence tag",
        )),
    }
}

fn normalize_extrusion(extrusion: Option<[f64; 3]>) -> Option<[f64; 3]> {
    match extrusion {
        Some(n) if n == DEFAULT_EXTRUSION_NORMAL => None,
        other => other,
    }
}

fn validate_sparse_extrusion(extrusion: Option<[f64; 3]>) -> Result<()> {
    if let Some(n) = extrusion {
        validate_finite_point3(n, "entity.extrusion")?;
        let norm_sq = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
        if norm_sq == 0.0 || !norm_sq.is_finite() {
            return Err(Error::InvalidData("extrusion normal must be non-zero"));
        }
    }
    Ok(())
}

fn planar_polyline_aabb(
    vertices: &[[f64; 2]],
    bulges: &[(u32, f64)],
    closed: bool,
    elevation: f64,
    extrusion: Option<[f64; 3]>,
) -> Result<Aabb3> {
    let first = *vertices
        .first()
        .ok_or(Error::InvalidData("planar entity requires >= 1 vertex"))?;
    let mut min_x = first[0];
    let mut max_x = first[0];
    let mut min_y = first[1];
    let mut max_y = first[1];
    for &p in &vertices[1..] {
        min_x = min_f64(min_x, p[0]);
        max_x = max_f64(max_x, p[0]);
        min_y = min_f64(min_y, p[1]);
        max_y = max_f64(max_y, p[1]);
    }
    if vertices.len() >= 2 {
        for &(idx, bulge) in bulges {
            if bulge == 0.0 {
                continue;
            }
            let i = idx as usize;
            let next = if i + 1 < vertices.len() {
                Some(i + 1)
            } else if closed && i + 1 == vertices.len() {
                Some(0)
            } else {
                None
            };
            if let Some(j) = next {
                expand_bulge_segment_2d(
                    vertices[i],
                    vertices[j],
                    bulge,
                    &mut min_x,
                    &mut max_x,
                    &mut min_y,
                    &mut max_y,
                )?;
            }
        }
    }
    planar_rect_to_aabb(min_x, max_x, min_y, max_y, elevation, extrusion)
}

fn planar_hatch_aabb(
    loops: &[HatchLoop],
    elevation: f64,
    extrusion: Option<[f64; 3]>,
) -> Result<Aabb3> {
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    for l in loops {
        for &p in &l.vertices {
            bounds = Some(match bounds {
                Some((min_x, max_x, min_y, max_y)) => (
                    min_f64(min_x, p[0]),
                    max_f64(max_x, p[0]),
                    min_f64(min_y, p[1]),
                    max_f64(max_y, p[1]),
                ),
                None => (p[0], p[0], p[1], p[1]),
            });
        }
        if l.vertices.len() >= 2 {
            if let Some((ref mut min_x, ref mut max_x, ref mut min_y, ref mut max_y)) = bounds {
                for &(idx, bulge) in &l.bulges {
                    if bulge == 0.0 {
                        continue;
                    }
                    let i = idx as usize;
                    if i < l.vertices.len() {
                        let j = (i + 1) % l.vertices.len();
                        expand_bulge_segment_2d(
                            l.vertices[i],
                            l.vertices[j],
                            bulge,
                            min_x,
                            max_x,
                            min_y,
                            max_y,
                        )?;
                    }
                }
            }
        }
    }
    let (min_x, max_x, min_y, max_y) =
        bounds.ok_or(Error::InvalidData("planar entity requires >= 1 vertex"))?;
    planar_rect_to_aabb(min_x, max_x, min_y, max_y, elevation, extrusion)
}

/// Expands a 2D bounding rectangle by the exact analytical cardinal extrema of a CAD bulge arc
/// segment `(p0 -> p1)` with `bulge = tan(theta / 4)`.
///
/// Uses pure algebraic 2D cross-product half-plane tests (zero trig, 100% `no_std`).
fn expand_bulge_segment_2d(
    p0: [f64; 2],
    p1: [f64; 2],
    bulge: f64,
    min_x: &mut f64,
    max_x: &mut f64,
    min_y: &mut f64,
    max_y: &mut f64,
) -> Result<()> {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let chord = hypot_f64(dx, dy);
    if chord == 0.0 {
        return Ok(());
    }
    if !chord.is_finite() {
        return Err(Error::InvalidData("bulge chord length overflow"));
    }

    let abs_b = abs_f64(bulge);
    let mx = p0[0] + dx * 0.5;
    let my = p0[1] + dy * 0.5;
    let k = 0.25 * (1.0 / bulge - bulge);
    let cx = mx - dy * k;
    let cy = my + dx * k;
    let r = 0.25 * chord * (1.0 / abs_b + abs_b);

    if !cx.is_finite() || !cy.is_finite() || !r.is_finite() {
        if abs_b <= 1.0 {
            // Tiny bulge near straight line: sagitta upper bound is |b| * chord / 2.
            let sag = 0.5 * abs_b * chord;
            if sag.is_finite() {
                *min_x = min_f64(*min_x, min_f64(p0[0], p1[0]) - sag);
                *max_x = max_f64(*max_x, max_f64(p0[0], p1[0]) + sag);
                *min_y = min_f64(*min_y, min_f64(p0[1], p1[1]) - sag);
                *max_y = max_f64(*max_y, max_f64(p0[1], p1[1]) + sag);
                return Ok(());
            }
        }
        return Err(Error::InvalidData("bulge arc parameters overflow f64"));
    }

    let ux = p0[0] - cx;
    let uy = p0[1] - cy;
    let vx = p1[0] - cx;
    let vy = p1[1] - cy;

    let is_ccw = bulge > 0.0;
    let is_major = abs_b > 1.0;

    // Test all 4 cardinal unit directions w = (wx, wy) on the directed arc from u to v.
    const CARDINALS: [(f64, f64); 4] = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
    for &(wx, wy) in &CARDINALS {
        let cross_uw = ux * wy - uy * wx;
        let cross_wv = wx * vy - wy * vx;
        let on_arc = if is_ccw {
            if is_major {
                cross_uw >= 0.0 || cross_wv >= 0.0
            } else {
                cross_uw >= 0.0 && cross_wv >= 0.0
            }
        } else if is_major {
            cross_uw <= 0.0 || cross_wv <= 0.0
        } else {
            cross_uw <= 0.0 && cross_wv <= 0.0
        };
        if on_arc {
            let qx = cx + r * wx;
            let qy = cy + r * wy;
            *min_x = min_f64(*min_x, qx);
            *max_x = max_f64(*max_x, qx);
            *min_y = min_f64(*min_y, qy);
            *max_y = max_f64(*max_y, qy);
        }
    }
    Ok(())
}

fn planar_rect_to_aabb(
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
    elevation: f64,
    extrusion: Option<[f64; 3]>,
) -> Result<Aabb3> {
    if let Some(n) = normalize_extrusion(extrusion) {
        // Transform the 4 OCS corners using the Arbitrary Axis Algorithm into WCS.
        let (ax, ay, az) = arbitrary_axis_basis(n);
        let corners = [
            ocs_to_wcs([min_x, min_y, elevation], ax, ay, az),
            ocs_to_wcs([max_x, min_y, elevation], ax, ay, az),
            ocs_to_wcs([min_x, max_y, elevation], ax, ay, az),
            ocs_to_wcs([max_x, max_y, elevation], ax, ay, az),
        ];
        Aabb3::from_points(&corners)
    } else {
        Aabb3::new([min_x, min_y, elevation], [max_x, max_y, elevation])
    }
}

fn arbitrary_axis_basis(normal: [f64; 3]) -> ([f64; 3], [f64; 3], [f64; 3]) {
    math_arbitrary_axis_basis(normal).as_tuple()
}

fn ocs_to_wcs(p: [f64; 3], ax: [f64; 3], ay: [f64; 3], az: [f64; 3]) -> [f64; 3] {
    [
        p[0] * ax[0] + p[1] * ay[0] + p[2] * az[0],
        p[0] * ax[1] + p[1] * ay[1] + p[2] * az[1],
        p[0] * ax[2] + p[1] * ay[2] + p[2] * az[2],
    ]
}

fn push_u32(out: &mut Vec<u8>, len: usize) -> Result<()> {
    let v = u32::try_from(len).map_err(|_| Error::InvalidData("tile count exceeds u32"))?;
    out.extend_from_slice(&v.to_le_bytes());
    Ok(())
}

fn push_point3(xs: &mut Vec<f64>, ys: &mut Vec<f64>, zs: &mut Vec<f64>, p: [f64; 3]) {
    xs.push(p[0]);
    ys.push(p[1]);
    zs.push(p[2]);
}

fn take_points_2d(xs: &[f64], ys: &[f64], pos: &mut usize, count: usize) -> Result<Vec<[f64; 2]>> {
    let end = pos
        .checked_add(count)
        .ok_or(Error::InvalidData("2D coordinate pool overflow"))?;
    if end > xs.len() {
        return Err(Error::InvalidData("2D coordinate pool underflow"));
    }
    let mut out = try_vec_with_capacity::<[f64; 2]>(count)?;
    for i in *pos..end {
        out.push([xs[i], ys[i]]);
    }
    *pos = end;
    Ok(out)
}

fn take_point_3d(xs: &[f64], ys: &[f64], zs: &[f64], pos: &mut usize) -> Result<[f64; 3]> {
    let idx = *pos;
    if idx >= xs.len() {
        return Err(Error::InvalidData("3D coordinate pool underflow"));
    }
    *pos = idx + 1;
    Ok([xs[idx], ys[idx], zs[idx]])
}

fn take_points_3d(
    xs: &[f64],
    ys: &[f64],
    zs: &[f64],
    pos: &mut usize,
    count: usize,
) -> Result<Vec<[f64; 3]>> {
    let end = pos
        .checked_add(count)
        .ok_or(Error::InvalidData("3D coordinate pool overflow"))?;
    if end > xs.len() {
        return Err(Error::InvalidData("3D coordinate pool underflow"));
    }
    let mut out = try_vec_with_capacity::<[f64; 3]>(count)?;
    for i in *pos..end {
        out.push([xs[i], ys[i], zs[i]]);
    }
    *pos = end;
    Ok(out)
}

fn read_sparse_indices(
    cursor: &mut SchemaCursor<'_>,
    entity_count: usize,
    budget: &mut WorkBudget,
) -> Result<Vec<usize>> {
    let count = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
    if count > entity_count {
        return Err(Error::InvalidData(
            "sparse sidecar count exceeds entity count",
        ));
    }
    budget.pay(count as u64)?;
    let mut indices = try_vec_with_capacity::<usize>(count)?;
    let mut prev: Option<usize> = None;
    for _ in 0..count {
        let idx = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
        if idx >= entity_count {
            return Err(Error::InvalidData("sparse sidecar index out of bounds"));
        }
        if let Some(p) = prev {
            if idx <= p {
                return Err(Error::InvalidData(
                    "sparse sidecar indices must be strictly ascending",
                ));
            }
        }
        prev = Some(idx);
        indices.push(idx);
    }
    Ok(indices)
}

fn read_bool(cursor: &mut SchemaCursor<'_>, label: &'static str) -> Result<bool> {
    match cursor.read_u8()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::InvalidData(label)),
    }
}

pub(crate) fn abs_f64(x: f64) -> f64 {
    math_abs_f64(x)
}

pub(crate) fn min_f64(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

pub(crate) fn max_f64(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `no_std`-compatible square root for non-negative finite `f64` values.
#[must_use]
pub(crate) fn sqrt_f64(x: f64) -> f64 {
    math_sqrt_f64(x)
}

/// Overflow-safe `no_std` Euclidean 2D norm `sqrt(dx^2 + dy^2)`.
#[must_use]
fn hypot_f64(dx: f64, dy: f64) -> f64 {
    let ax = abs_f64(dx);
    let ay = abs_f64(dy);
    let m = max_f64(ax, ay);
    if m == 0.0 || !m.is_finite() {
        return m;
    }
    let rx = ax / m;
    let ry = ay / m;
    m * sqrt_f64(rx * rx + ry * ry)
}

/// Exact bit-level `no_std` IEEE-754 `floor(x)` without `libm` dependency.
#[must_use]
pub(crate) fn floor_f64(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let bits = x.to_bits();
    let sign = (bits >> 63) != 0;
    let exp = ((bits >> 52) & 0x7FF) as i32 - 1023;
    if exp < 0 {
        return if sign { -1.0 } else { 0.0 };
    }
    if exp >= 52 {
        return x;
    }
    let frac_mask = (1u64 << (52 - exp)) - 1;
    let trunc = f64::from_bits(bits & !frac_mask);
    if sign && (bits & frac_mask) != 0 {
        trunc - 1.0
    } else {
        trunc
    }
}

/// Deterministic pure-Rust `no_std` `(sin(angle), cos(angle))` with `< 1e-15` accuracy.
#[must_use]
pub(crate) fn sin_cos_f64(angle: f64) -> (f64, f64) {
    if !angle.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    if angle == 0.0 {
        return (0.0, 1.0);
    }

    // Cody-Waite 3-part split of PI/2 (exact to 99 bits for |n| < 2^20).
    let pio2_hi = f64::from_bits(0x3FF9_21FB_5440_0000);
    let pio2_mid = f64::from_bits(0x3DD0_B461_1A60_0000);
    let pio2_lo = f64::from_bits(0x3BA3_198A_2E03_7073);

    // Reduce large angles into (-TAU, TAU) via exact IEEE-754 remainder so Cody-Waite
    // never overflows or loses |r| <= PI/4 even at extreme finite angles (±f64::MAX).
    let x = if abs_f64(angle) > 1_000_000.0 {
        angle % core::f64::consts::TAU
    } else {
        angle
    };

    let n_f = floor_f64(x * core::f64::consts::FRAC_2_PI + 0.5);
    let n = n_f as i64;
    let r = ((x - n_f * pio2_hi) - n_f * pio2_mid) - n_f * pio2_lo;
    let r2 = r * r;

    // Degree-15 / degree-16 Taylor polynomials on [-PI/4, PI/4] (< 1e-16 truncation error).
    let s = r
        * (1.0
            + r2 * (-1.0 / 6.0
                + r2 * (1.0 / 120.0
                    + r2 * (-1.0 / 5_040.0
                        + r2 * (1.0 / 362_880.0
                            + r2 * (-1.0 / 39_916_800.0
                                + r2 * (1.0 / 6_227_020_800.0
                                    + r2 * (-1.0 / 1_307_674_368_000.0))))))));
    let c = 1.0
        + r2 * (-0.5
            + r2 * (1.0 / 24.0
                + r2 * (-1.0 / 720.0
                    + r2 * (1.0 / 40_320.0
                        + r2 * (-1.0 / 3_628_800.0
                            + r2 * (1.0 / 479_001_600.0
                                + r2 * (-1.0 / 87_178_291_200.0
                                    + r2 * (1.0 / 20_922_789_888_000.0))))))));

    match n.rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

struct SchemaCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> SchemaCursor<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    const fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(len).ok_or(Error::UnexpectedEof {
            expected: u64::MAX,
            actual: self.bytes.len() as u64,
        })?;
        if end > self.bytes.len() {
            return Err(Error::UnexpectedEof {
                expected: end as u64,
                actual: self.bytes.len() as u64,
            });
        }
        let slice = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_exact<const N: usize>(&mut self) -> Result<[u8; N]> {
        let slice = self.read_slice(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(slice);
        Ok(out)
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_exact::<1>()?[0])
    }

    fn read_u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.read_exact::<2>()?))
    }

    fn read_i16(&mut self) -> Result<i16> {
        Ok(i16::from_le_bytes(self.read_exact::<2>()?))
    }

    fn read_u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.read_exact::<4>()?))
    }

    fn read_u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.read_exact::<8>()?))
    }

    fn read_finite_f64(&mut self, label: &'static str) -> Result<f64> {
        let val = f64::from_le_bytes(self.read_exact::<8>()?);
        validate_finite_f64(val, label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_std_floor_and_sin_cos_accuracy() {
        assert_eq!(floor_f64(0.0), 0.0);
        assert_eq!(floor_f64(2.7), 2.0);
        assert_eq!(floor_f64(2.0), 2.0);
        assert_eq!(floor_f64(-2.7), -3.0);
        assert_eq!(floor_f64(-2.0), -2.0);
        assert_eq!(floor_f64(-0.1), -1.0);
        assert_eq!(floor_f64(0.1), 0.0);

        let angles = [
            -1000.5,
            -core::f64::consts::TAU,
            -core::f64::consts::PI,
            -core::f64::consts::FRAC_PI_2,
            -0.37,
            0.0,
            0.25,
            core::f64::consts::FRAC_PI_4,
            core::f64::consts::FRAC_PI_2,
            core::f64::consts::PI,
            3.0 * core::f64::consts::FRAC_PI_2,
            core::f64::consts::TAU,
            123.456,
            10_000.123,
        ];
        for &a in &angles {
            let (s, c) = sin_cos_f64(a);
            assert!(
                s.is_finite() && c.is_finite() && abs_f64(s * s + c * c - 1.0) < 1e-14,
                "unit circle failed for {a}"
            );
            #[cfg(feature = "std")]
            {
                let (es, ec) = a.sin_cos();
                assert!(
                    (s - es).abs() < 1e-14 && (c - ec).abs() < 1e-14,
                    "sin_cos_f64({a}) mismatch: got ({s}, {c}) vs ({es}, {ec})"
                );
            }
        }

        // Extreme finite angles must never diverge or produce NaN/Inf.
        let extreme_angles = [1.0e9, -1.0e9, 1.255e33, -1.255e33, 1.7e308, -1.7e308];
        for &a in &extreme_angles {
            let (s, c) = sin_cos_f64(a);
            assert!(
                s.is_finite() && c.is_finite(),
                "sin_cos_f64({a}) produced non-finite ({s}, {c})"
            );
            assert!(
                abs_f64(s * s + c * c - 1.0) < 1e-12,
                "unit circle failed for extreme angle {a}: ({s}, {c})"
            );
        }
    }
}
