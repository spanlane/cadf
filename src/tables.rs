//! Core CADF v0.1 tables, canonical UTF-8 string interning pool, and document metadata.
//!
//! Implements the 7 mandatory v0.1 tables:
//! 1. [`StringPool`] (`Strings` chunk)
//! 2. [`Metadata`] (`Metadata` chunk)
//! 3. [`Layer`]
//! 4. [`Linetype`]
//! 5. [`TextStyle`]
//! 6. [`BlockDefinition`]
//! 7. [`Layout`]

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use crate::error::{Error, Result};
use crate::limits::{try_u64_to_usize, try_vec_with_capacity, Limits, WorkBudget};
use crate::schema::Aabb3;

/// Four-byte magic prefix for an encoded `Strings` chunk.
pub const STRINGS_MAGIC: [u8; 4] = *b"CSTR";

/// Four-byte magic prefix for an encoded `Metadata` chunk.
pub const METADATA_MAGIC: [u8; 4] = *b"CMET";

/// Four-byte magic prefix for an encoded `Tables` chunk.
pub const TABLES_MAGIC: [u8; 4] = *b"CTBL";

/// Wire schema version for v0.1 table chunks.
pub const TABLE_CHUNK_VERSION: u16 = 1;

/// Four-byte magic prefix for an encoded v0.2 `ExtendedTables` chunk (`CXTB`).
pub const EXTENDED_TABLES_MAGIC: [u8; 4] = *b"CXTB";

/// Wire schema version for v0.2 `ExtendedTables` (`CXTB`) chunks.
pub const EXTENDED_TABLES_VERSION: u16 = 1;

/// Maximum number of entries permitted in a single table or string pool.
const MAX_TABLE_ENTRIES: usize = 1_000_000;

/// Maximum number of dash/gap segments permitted in a single [`Linetype`].
const MAX_LINETYPE_DASHES: usize = 4096;

/// Maximum number of custom key-value properties in [`Metadata`].
const MAX_METADATA_PROPERTIES: usize = 65_536;

/// Maximum byte length of a single interned UTF-8 string (16 MiB).
const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;

/// Interned UTF-8 string identifier referencing an entry in [`StringPool`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct StringId(pub u32);

/// Compact layer identifier referencing a [`Layer`] entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct LayerId(pub u32);

/// Compact linetype identifier referencing a [`Linetype`] entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct LinetypeId(pub u32);

/// Compact text style identifier referencing a [`TextStyle`] entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TextStyleId(pub u32);

/// Compact block definition identifier referencing a [`BlockDefinition`] entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct BlockId(pub u32);

/// Compact drawing space identifier (`ModelSpace`, `PaperSpace` layout, or block space).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SpaceId(pub u32);

/// Compact dimension style identifier referencing a [`DimStyle`] entry in [`ExtendedTables`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct DimStyleId(pub u32);

/// Compact multi-leader style identifier referencing a [`MLeaderStyle`] entry in [`ExtendedTables`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct MLeaderStyleId(pub u32);

/// Compact table style identifier referencing a [`TableStyle`] entry in [`ExtendedTables`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct TableStyleId(pub u32);

/// CAD color value supporting ByLayer, ByBlock, AutoCAD Color Index (ACI), and 24-bit RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Color {
    /// Inherit color from the entity's layer (`tag = 0`).
    #[default]
    ByLayer,
    /// Inherit color from the enclosing block insert (`tag = 1`).
    ByBlock,
    /// Indexed palette color (`tag = 2`, 0..=255).
    Index(u8),
    /// Direct 24-bit RGB true color (`tag = 3`).
    TrueColor {
        /// Red channel.
        r: u8,
        /// Green channel.
        g: u8,
        /// Blue channel.
        b: u8,
    },
}

impl Color {
    /// Encodes this [`Color`] into 4 fixed bytes `[tag, c0, c1, c2]`.
    #[must_use]
    pub const fn to_bytes(self) -> [u8; 4] {
        match self {
            Self::ByLayer => [0, 0, 0, 0],
            Self::ByBlock => [1, 0, 0, 0],
            Self::Index(idx) => [2, idx, 0, 0],
            Self::TrueColor { r, g, b } => [3, r, g, b],
        }
    }

    /// Decodes a [`Color`] from 4 fixed bytes `[tag, c0, c1, c2]`.
    pub const fn from_bytes(bytes: [u8; 4]) -> Result<Self> {
        match bytes[0] {
            0 => Ok(Self::ByLayer),
            1 => Ok(Self::ByBlock),
            2 => Ok(Self::Index(bytes[1])),
            3 => Ok(Self::TrueColor {
                r: bytes[1],
                g: bytes[2],
                b: bytes[3],
            }),
            _ => Err(Error::InvalidData("invalid color tag")),
        }
    }
}

/// Canonical UTF-8 string interning pool (`Strings` chunk).
///
/// Strings are deduplicated deterministically using a [`BTreeMap`] and assigned
/// compact zero-based [`StringId`] indices.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StringPool {
    strings: Vec<String>,
    lookup: BTreeMap<String, StringId>,
}

impl StringPool {
    /// Creates an empty [`StringPool`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            strings: Vec::new(),
            lookup: BTreeMap::new(),
        }
    }

    /// Returns the number of interned strings.
    #[must_use]
    pub fn len(&self) -> usize {
        self.strings.len()
    }

    /// Returns `true` if no strings have been interned.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }

    /// Interns `value`, returning its existing [`StringId`] if already present or assigning a new one.
    pub fn intern(&mut self, value: &str) -> Result<StringId> {
        if let Some(&id) = self.lookup.get(value) {
            return Ok(id);
        }
        if value.len() > MAX_STRING_BYTES {
            return Err(Error::BudgetExceeded {
                resource: "string_bytes",
                limit: MAX_STRING_BYTES as u64,
                requested: value.len() as u64,
            });
        }
        let next_idx = u32::try_from(self.strings.len())
            .map_err(|_| Error::InvalidData("string pool exceeded u32 capacity"))?;
        let id = StringId(next_idx);
        let mut owned = String::new();
        owned
            .try_reserve_exact(value.len())
            .map_err(|_| Error::OutOfMemory {
                requested: value.len(),
            })?;
        owned.push_str(value);
        self.lookup.insert(owned.clone(), id);
        self.strings.push(owned);
        Ok(id)
    }

    /// Resolves `id` to its UTF-8 string slice, if present.
    #[must_use]
    pub fn get(&self, id: StringId) -> Option<&str> {
        self.strings.get(id.0 as usize).map(String::as_str)
    }

    /// Iterates over all `(StringId, &str)` entries in ID order.
    pub fn iter(&self) -> impl Iterator<Item = (StringId, &str)> {
        self.strings
            .iter()
            .enumerate()
            .map(|(i, s)| (StringId(i as u32), s.as_str()))
    }

    /// Encodes this [`StringPool`] into deterministic little-endian binary format.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let count = u32::try_from(self.strings.len())
            .map_err(|_| Error::InvalidData("string pool count exceeds u32"))?;
        let mut total_bytes: usize = 4 + 2 + 2 + 4;
        for s in &self.strings {
            let slen = s.len();
            if slen > MAX_STRING_BYTES {
                return Err(Error::BudgetExceeded {
                    resource: "string_bytes",
                    limit: MAX_STRING_BYTES as u64,
                    requested: slen as u64,
                });
            }
            total_bytes =
                total_bytes
                    .checked_add(4usize.saturating_add(slen))
                    .ok_or(Error::OutOfMemory {
                        requested: usize::MAX,
                    })?;
        }

        let mut out = try_vec_with_capacity::<u8>(total_bytes)?;
        out.extend_from_slice(&STRINGS_MAGIC);
        out.extend_from_slice(&TABLE_CHUNK_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        for s in &self.strings {
            let slen = u32::try_from(s.len())
                .map_err(|_| Error::InvalidData("string length exceeds u32"))?;
            out.extend_from_slice(&slen.to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        Ok(out)
    }

    /// Decodes a [`StringPool`] from binary `Strings` chunk bytes with full DoS bounds.
    pub fn decode(bytes: &[u8], limits: &Limits, budget: &mut WorkBudget) -> Result<Self> {
        if bytes.len() as u64 > limits.max_chunk_uncompressed_len {
            return Err(Error::BudgetExceeded {
                resource: "chunk_uncompressed_len",
                limit: limits.max_chunk_uncompressed_len,
                requested: bytes.len() as u64,
            });
        }
        let mut cursor = TableCursor::new(bytes);
        let magic = cursor.read_exact::<4>()?;
        if magic != STRINGS_MAGIC {
            return Err(Error::InvalidData("invalid Strings chunk magic"));
        }
        let version = cursor.read_u16()?;
        if version != TABLE_CHUNK_VERSION {
            return Err(Error::InvalidData("unsupported Strings chunk version"));
        }
        let _reserved = cursor.read_u16()?;

        let count = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
        if count > MAX_TABLE_ENTRIES {
            return Err(Error::BudgetExceeded {
                resource: "string_pool_entries",
                limit: MAX_TABLE_ENTRIES as u64,
                requested: count as u64,
            });
        }
        budget.pay(count as u64)?;
        let mut strings = try_vec_with_capacity::<String>(count)?;
        let mut lookup = BTreeMap::new();

        for idx in 0..count {
            let byte_len = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
            if byte_len > MAX_STRING_BYTES {
                return Err(Error::BudgetExceeded {
                    resource: "string_bytes",
                    limit: MAX_STRING_BYTES as u64,
                    requested: byte_len as u64,
                });
            }
            budget.pay(byte_len as u64)?;
            let raw = cursor.read_slice(byte_len)?;
            let text = core::str::from_utf8(raw)
                .map_err(|_| Error::InvalidData("string pool entry is not valid UTF-8"))?;
            let mut owned = String::new();
            owned
                .try_reserve_exact(text.len())
                .map_err(|_| Error::OutOfMemory {
                    requested: text.len(),
                })?;
            owned.push_str(text);
            let id = StringId(idx as u32);
            if lookup.insert(owned.clone(), id).is_some() {
                return Err(Error::InvalidData("duplicate string in canonical pool"));
            }
            strings.push(owned);
        }

        if cursor.remaining() != 0 {
            return Err(Error::InvalidData(
                "unexpected trailing bytes in Strings chunk",
            ));
        }

        Ok(Self { strings, lookup })
    }
}

/// Drawing measurement units stored in [`Metadata`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Units {
    /// Unitless drawing (`0`).
    #[default]
    Unitless,
    /// Inches (`1`).
    Inches,
    /// Feet (`2`).
    Feet,
    /// Miles (`3`).
    Miles,
    /// Millimeters (`4`).
    Millimeters,
    /// Centimeters (`5`).
    Centimeters,
    /// Meters (`6`).
    Meters,
    /// Kilometers (`7`).
    Kilometers,
    /// Microinches (`8`).
    Microinches,
    /// Mils (`9`).
    Mils,
    /// Yards (`10`).
    Yards,
    /// Microns (`11`).
    Microns,
    /// Decimeters (`12`).
    Decimeters,
    /// Decameters (`13`).
    Decameters,
    /// Hectometers (`14`).
    Hectometers,
}

impl Units {
    /// Converts this [`Units`] variant to its wire `u16` tag.
    #[must_use]
    pub const fn to_u16(self) -> u16 {
        match self {
            Self::Unitless => 0,
            Self::Inches => 1,
            Self::Feet => 2,
            Self::Miles => 3,
            Self::Millimeters => 4,
            Self::Centimeters => 5,
            Self::Meters => 6,
            Self::Kilometers => 7,
            Self::Microinches => 8,
            Self::Mils => 9,
            Self::Yards => 10,
            Self::Microns => 11,
            Self::Decimeters => 12,
            Self::Decameters => 13,
            Self::Hectometers => 14,
        }
    }

    /// Decodes a wire `u16` tag into a [`Units`] variant.
    pub const fn from_u16(value: u16) -> Result<Self> {
        match value {
            0 => Ok(Self::Unitless),
            1 => Ok(Self::Inches),
            2 => Ok(Self::Feet),
            3 => Ok(Self::Miles),
            4 => Ok(Self::Millimeters),
            5 => Ok(Self::Centimeters),
            6 => Ok(Self::Meters),
            7 => Ok(Self::Kilometers),
            8 => Ok(Self::Microinches),
            9 => Ok(Self::Mils),
            10 => Ok(Self::Yards),
            11 => Ok(Self::Microns),
            12 => Ok(Self::Decimeters),
            13 => Ok(Self::Decameters),
            14 => Ok(Self::Hectometers),
            _ => Err(Error::InvalidData("unknown drawing units tag")),
        }
    }
}

/// Document-level metadata stored in the `Metadata` chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Metadata {
    /// Drawing measurement units.
    pub units: Units,
    /// Linear display precision (decimal places).
    pub linear_precision: u8,
    /// Angular display precision (decimal places).
    pub angular_precision: u8,
    /// Global default linetype scale factor (`> 0.0`, finite).
    pub default_ltscale: f64,
    /// Default annotation/text height (`>= 0.0`, finite).
    pub default_text_height: f64,
    /// Deterministic custom key-value properties referencing [`StringPool`].
    pub properties: BTreeMap<StringId, StringId>,
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            units: Units::Millimeters,
            linear_precision: 4,
            angular_precision: 2,
            default_ltscale: 1.0,
            default_text_height: 2.5,
            properties: BTreeMap::new(),
        }
    }
}

impl Metadata {
    /// Validates all numeric invariants on this [`Metadata`].
    pub fn validate(&self) -> Result<()> {
        validate_finite_f64(self.default_ltscale, "metadata.default_ltscale")?;
        validate_finite_f64(self.default_text_height, "metadata.default_text_height")?;
        if self.default_ltscale <= 0.0 {
            return Err(Error::InvalidData("metadata.default_ltscale must be > 0"));
        }
        if self.default_text_height < 0.0 {
            return Err(Error::InvalidData(
                "metadata.default_text_height must be >= 0",
            ));
        }
        if self.properties.len() > MAX_METADATA_PROPERTIES {
            return Err(Error::BudgetExceeded {
                resource: "metadata_properties",
                limit: MAX_METADATA_PROPERTIES as u64,
                requested: self.properties.len() as u64,
            });
        }
        Ok(())
    }

    /// Encodes this [`Metadata`] into deterministic little-endian binary format.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let prop_count = u32::try_from(self.properties.len())
            .map_err(|_| Error::InvalidData("metadata property count exceeds u32"))?;
        let prop_bytes = self
            .properties
            .len()
            .checked_mul(8)
            .ok_or(Error::OutOfMemory {
                requested: usize::MAX,
            })?;
        let total = 4usize
            .checked_add(2 + 2 + 2 + 1 + 1 + 8 + 8 + 4)
            .and_then(|n| n.checked_add(prop_bytes))
            .ok_or(Error::OutOfMemory {
                requested: usize::MAX,
            })?;

        let mut out = try_vec_with_capacity::<u8>(total)?;
        out.extend_from_slice(&METADATA_MAGIC);
        out.extend_from_slice(&TABLE_CHUNK_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&self.units.to_u16().to_le_bytes());
        out.push(self.linear_precision);
        out.push(self.angular_precision);
        out.extend_from_slice(&self.default_ltscale.to_le_bytes());
        out.extend_from_slice(&self.default_text_height.to_le_bytes());
        out.extend_from_slice(&prop_count.to_le_bytes());
        for (&k, &v) in &self.properties {
            out.extend_from_slice(&k.0.to_le_bytes());
            out.extend_from_slice(&v.0.to_le_bytes());
        }
        Ok(out)
    }

    /// Decodes a [`Metadata`] chunk with full validation and DoS bounds.
    pub fn decode(bytes: &[u8], limits: &Limits, budget: &mut WorkBudget) -> Result<Self> {
        if bytes.len() as u64 > limits.max_chunk_uncompressed_len {
            return Err(Error::BudgetExceeded {
                resource: "chunk_uncompressed_len",
                limit: limits.max_chunk_uncompressed_len,
                requested: bytes.len() as u64,
            });
        }
        let mut cursor = TableCursor::new(bytes);
        if cursor.read_exact::<4>()? != METADATA_MAGIC {
            return Err(Error::InvalidData("invalid Metadata chunk magic"));
        }
        if cursor.read_u16()? != TABLE_CHUNK_VERSION {
            return Err(Error::InvalidData("unsupported Metadata chunk version"));
        }
        let _reserved = cursor.read_u16()?;

        let units = Units::from_u16(cursor.read_u16()?)?;
        let linear_precision = cursor.read_u8()?;
        let angular_precision = cursor.read_u8()?;
        let default_ltscale = cursor.read_finite_f64("metadata.default_ltscale")?;
        let default_text_height = cursor.read_finite_f64("metadata.default_text_height")?;

        let prop_count = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
        if prop_count > MAX_METADATA_PROPERTIES {
            return Err(Error::BudgetExceeded {
                resource: "metadata_properties",
                limit: MAX_METADATA_PROPERTIES as u64,
                requested: prop_count as u64,
            });
        }
        budget.pay(prop_count as u64)?;
        let mut properties = BTreeMap::new();
        for _ in 0..prop_count {
            let key = StringId(cursor.read_u32()?);
            let value = StringId(cursor.read_u32()?);
            if properties.insert(key, value).is_some() {
                return Err(Error::InvalidData("duplicate metadata property key"));
            }
        }
        if cursor.remaining() != 0 {
            return Err(Error::InvalidData(
                "unexpected trailing bytes in Metadata chunk",
            ));
        }

        let meta = Self {
            units,
            linear_precision,
            angular_precision,
            default_ltscale,
            default_text_height,
            properties,
        };
        meta.validate()?;
        Ok(meta)
    }
}

/// Bitflags for a [`Layer`] table entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct LayerFlags(pub u16);

impl LayerFlags {
    /// No layer flags set.
    pub const NONE: Self = Self(0);
    /// Bit 0: layer is turned off.
    pub const OFF: Self = Self(1 << 0);
    /// Bit 1: layer is frozen.
    pub const FROZEN: Self = Self(1 << 1);
    /// Bit 2: layer is locked against editing.
    pub const LOCKED: Self = Self(1 << 2);
    /// Bit 3: layer is plottable.
    pub const PLOTTABLE: Self = Self(1 << 3);

    /// Returns the raw `u16` bit representation.
    #[must_use]
    pub const fn bits(self) -> u16 {
        self.0
    }

    /// Wraps raw bitflags.
    #[must_use]
    pub const fn from_bits(bits: u16) -> Self {
        Self(bits)
    }

    /// Returns `true` if all bits in `other` are set in `self`.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns the bitwise OR of `self` and `other`.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns `true` if the layer is neither off nor frozen.
    #[must_use]
    pub const fn is_visible(self) -> bool {
        !self.contains(Self::OFF) && !self.contains(Self::FROZEN)
    }
}

/// Layer table entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// Unique layer identifier.
    pub id: LayerId,
    /// Interned layer name.
    pub name: StringId,
    /// Default layer color.
    pub color: Color,
    /// Default linetype identifier.
    pub linetype_id: LinetypeId,
    /// Lineweight in hundredths of a millimeter (negative values represent ByDefault/ByLayer/ByBlock).
    pub lineweight: i16,
    /// Layer visibility, freeze, lock, and plot flags.
    pub flags: LayerFlags,
}

/// Linetype table entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Linetype {
    /// Unique linetype identifier.
    pub id: LinetypeId,
    /// Interned linetype name.
    pub name: StringId,
    /// Interned linetype description.
    pub description: StringId,
    /// Dash/gap segment lengths (`> 0` dash, `< 0` gap, `0` dot); all values must be finite.
    pub dashes: Vec<f64>,
}

/// Text style table entry.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    /// Unique text style identifier.
    pub id: TextStyleId,
    /// Interned text style name.
    pub name: StringId,
    /// Interned font family or file name.
    pub font: StringId,
    /// Fixed text height (`0.0` means non-fixed; must be finite and `>= 0.0`).
    pub fixed_height: f64,
    /// Horizontal width scale factor (must be finite and `> 0.0`).
    pub width_factor: f64,
    /// Oblique slant angle in radians (must be finite).
    pub oblique_angle: f64,
}

/// Block definition table entry.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockDefinition {
    /// Unique block identifier.
    pub id: BlockId,
    /// Interned block name.
    pub name: StringId,
    /// Block insertion base point in local coordinates.
    pub base_point: [f64; 3],
    /// Local axis-aligned bounding box of the block definition.
    pub local_aabb: Aabb3,
    /// Dedicated space identifier holding this block's entities.
    pub space_id: SpaceId,
}

/// Kind of drawing layout space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayoutKind {
    /// Primary model space (`0`).
    ModelSpace,
    /// Named paper space sheet (`1`).
    PaperSpace,
}

impl LayoutKind {
    /// Converts this [`LayoutKind`] to its wire `u8` tag.
    #[must_use]
    pub const fn to_u8(self) -> u8 {
        match self {
            Self::ModelSpace => 0,
            Self::PaperSpace => 1,
        }
    }

    /// Decodes a wire `u8` tag into a [`LayoutKind`].
    pub const fn from_u8(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::ModelSpace),
            1 => Ok(Self::PaperSpace),
            _ => Err(Error::InvalidData("invalid layout kind tag")),
        }
    }
}

/// Layout table entry describing ModelSpace or a PaperSpace sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// Unique space identifier for this layout.
    pub space_id: SpaceId,
    /// Interned layout name.
    pub name: StringId,
    /// ModelSpace or PaperSpace classification.
    pub kind: LayoutKind,
    /// Drawing extents of the layout.
    pub extents: Aabb3,
    /// Whether this layout is the active sheet.
    pub active: bool,
}

/// Core symbol tables encoded in the `Tables` chunk.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CoreTables {
    /// Layer definitions.
    pub layers: Vec<Layer>,
    /// Linetype definitions.
    pub linetypes: Vec<Linetype>,
    /// Text style definitions.
    pub text_styles: Vec<TextStyle>,
    /// Block definitions.
    pub blocks: Vec<BlockDefinition>,
    /// ModelSpace and PaperSpace layouts.
    pub layouts: Vec<Layout>,
}

impl CoreTables {
    /// Validates uniqueness of IDs and numeric finiteness across all 5 symbol tables.
    pub fn validate(&self) -> Result<()> {
        let mut layer_ids = BTreeSet::new();
        for layer in &self.layers {
            if !layer_ids.insert(layer.id) {
                return Err(Error::InvalidData("duplicate layer id"));
            }
        }

        let mut linetype_ids = BTreeSet::new();
        for lt in &self.linetypes {
            if !linetype_ids.insert(lt.id) {
                return Err(Error::InvalidData("duplicate linetype id"));
            }
            if lt.dashes.len() > MAX_LINETYPE_DASHES {
                return Err(Error::BudgetExceeded {
                    resource: "linetype_dashes",
                    limit: MAX_LINETYPE_DASHES as u64,
                    requested: lt.dashes.len() as u64,
                });
            }
            for &dash in &lt.dashes {
                validate_finite_f64(dash, "linetype.dash")?;
            }
        }

        let mut style_ids = BTreeSet::new();
        for style in &self.text_styles {
            if !style_ids.insert(style.id) {
                return Err(Error::InvalidData("duplicate text style id"));
            }
            validate_finite_f64(style.fixed_height, "text_style.fixed_height")?;
            validate_finite_f64(style.width_factor, "text_style.width_factor")?;
            validate_finite_f64(style.oblique_angle, "text_style.oblique_angle")?;
            if style.fixed_height < 0.0 {
                return Err(Error::InvalidData("text_style.fixed_height must be >= 0"));
            }
            if style.width_factor <= 0.0 {
                return Err(Error::InvalidData("text_style.width_factor must be > 0"));
            }
        }

        let mut block_ids = BTreeSet::new();
        for block in &self.blocks {
            if !block_ids.insert(block.id) {
                return Err(Error::InvalidData("duplicate block id"));
            }
            validate_finite_point3(block.base_point, "block.base_point")?;
            block.local_aabb.validate()?;
        }

        let mut space_ids = BTreeSet::new();
        for layout in &self.layouts {
            if !space_ids.insert(layout.space_id) {
                return Err(Error::InvalidData("duplicate layout space_id"));
            }
            layout.extents.validate()?;
        }

        Ok(())
    }

    /// Encodes all core tables into deterministic little-endian binary format (sorted by ID).
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;

        let mut layers: Vec<&Layer> = self.layers.iter().collect();
        layers.sort_unstable_by_key(|l| l.id);
        let mut linetypes: Vec<&Linetype> = self.linetypes.iter().collect();
        linetypes.sort_unstable_by_key(|l| l.id);
        let mut text_styles: Vec<&TextStyle> = self.text_styles.iter().collect();
        text_styles.sort_unstable_by_key(|s| s.id);
        let mut blocks: Vec<&BlockDefinition> = self.blocks.iter().collect();
        blocks.sort_unstable_by_key(|b| b.id);
        let mut layouts: Vec<&Layout> = self.layouts.iter().collect();
        layouts.sort_unstable_by_key(|l| l.space_id);

        let mut total_bytes: usize = 4 + 2 + 2 + 4 * 5;
        total_bytes = total_bytes
            .checked_add(layers.len().saturating_mul(20))
            .ok_or(Error::OutOfMemory {
                requested: usize::MAX,
            })?;
        for lt in &linetypes {
            total_bytes = total_bytes
                .checked_add(16usize.saturating_add(lt.dashes.len().saturating_mul(8)))
                .ok_or(Error::OutOfMemory {
                    requested: usize::MAX,
                })?;
        }
        total_bytes = total_bytes
            .checked_add(text_styles.len().saturating_mul(36))
            .ok_or(Error::OutOfMemory {
                requested: usize::MAX,
            })?;
        total_bytes = total_bytes
            .checked_add(blocks.len().saturating_mul(84))
            .ok_or(Error::OutOfMemory {
                requested: usize::MAX,
            })?;
        total_bytes = total_bytes
            .checked_add(layouts.len().saturating_mul(58))
            .ok_or(Error::OutOfMemory {
                requested: usize::MAX,
            })?;

        let mut out = try_vec_with_capacity::<u8>(total_bytes)?;
        out.extend_from_slice(&TABLES_MAGIC);
        out.extend_from_slice(&TABLE_CHUNK_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());

        // 1. Layers
        write_len_u32(&mut out, layers.len())?;
        for layer in layers {
            out.extend_from_slice(&layer.id.0.to_le_bytes());
            out.extend_from_slice(&layer.name.0.to_le_bytes());
            out.extend_from_slice(&layer.color.to_bytes());
            out.extend_from_slice(&layer.linetype_id.0.to_le_bytes());
            out.extend_from_slice(&layer.lineweight.to_le_bytes());
            out.extend_from_slice(&layer.flags.bits().to_le_bytes());
        }

        // 2. Linetypes
        write_len_u32(&mut out, linetypes.len())?;
        for lt in linetypes {
            out.extend_from_slice(&lt.id.0.to_le_bytes());
            out.extend_from_slice(&lt.name.0.to_le_bytes());
            out.extend_from_slice(&lt.description.0.to_le_bytes());
            write_len_u32(&mut out, lt.dashes.len())?;
            for &dash in &lt.dashes {
                out.extend_from_slice(&dash.to_le_bytes());
            }
        }

        // 3. Text styles
        write_len_u32(&mut out, text_styles.len())?;
        for style in text_styles {
            out.extend_from_slice(&style.id.0.to_le_bytes());
            out.extend_from_slice(&style.name.0.to_le_bytes());
            out.extend_from_slice(&style.font.0.to_le_bytes());
            out.extend_from_slice(&style.fixed_height.to_le_bytes());
            out.extend_from_slice(&style.width_factor.to_le_bytes());
            out.extend_from_slice(&style.oblique_angle.to_le_bytes());
        }

        // 4. Block definitions
        write_len_u32(&mut out, blocks.len())?;
        for block in blocks {
            out.extend_from_slice(&block.id.0.to_le_bytes());
            out.extend_from_slice(&block.name.0.to_le_bytes());
            for v in block.base_point {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in block.local_aabb.min {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in block.local_aabb.max {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&block.space_id.0.to_le_bytes());
        }

        // 5. Layouts
        write_len_u32(&mut out, layouts.len())?;
        for layout in layouts {
            out.extend_from_slice(&layout.space_id.0.to_le_bytes());
            out.extend_from_slice(&layout.name.0.to_le_bytes());
            out.push(layout.kind.to_u8());
            out.push(u8::from(layout.active));
            for v in layout.extents.min {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in layout.extents.max {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }

        Ok(out)
    }

    /// Decodes a `Tables` chunk with full validation and DoS bounds.
    pub fn decode(bytes: &[u8], limits: &Limits, budget: &mut WorkBudget) -> Result<Self> {
        if bytes.len() as u64 > limits.max_chunk_uncompressed_len {
            return Err(Error::BudgetExceeded {
                resource: "chunk_uncompressed_len",
                limit: limits.max_chunk_uncompressed_len,
                requested: bytes.len() as u64,
            });
        }
        let mut cursor = TableCursor::new(bytes);
        if cursor.read_exact::<4>()? != TABLES_MAGIC {
            return Err(Error::InvalidData("invalid Tables chunk magic"));
        }
        if cursor.read_u16()? != TABLE_CHUNK_VERSION {
            return Err(Error::InvalidData("unsupported Tables chunk version"));
        }
        let _reserved = cursor.read_u16()?;

        // 1. Layers
        let layer_count = read_bounded_count(&mut cursor, "layers", MAX_TABLE_ENTRIES, budget)?;
        let mut layers = try_vec_with_capacity::<Layer>(layer_count)?;
        for _ in 0..layer_count {
            let id = LayerId(cursor.read_u32()?);
            let name = StringId(cursor.read_u32()?);
            let color = Color::from_bytes(cursor.read_exact::<4>()?)?;
            let linetype_id = LinetypeId(cursor.read_u32()?);
            let lineweight = cursor.read_i16()?;
            let flags = LayerFlags::from_bits(cursor.read_u16()?);
            layers.push(Layer {
                id,
                name,
                color,
                linetype_id,
                lineweight,
                flags,
            });
        }

        // 2. Linetypes
        let lt_count = read_bounded_count(&mut cursor, "linetypes", MAX_TABLE_ENTRIES, budget)?;
        let mut linetypes = try_vec_with_capacity::<Linetype>(lt_count)?;
        for _ in 0..lt_count {
            let id = LinetypeId(cursor.read_u32()?);
            let name = StringId(cursor.read_u32()?);
            let description = StringId(cursor.read_u32()?);
            let dash_count =
                read_bounded_count(&mut cursor, "linetype_dashes", MAX_LINETYPE_DASHES, budget)?;
            let mut dashes = try_vec_with_capacity::<f64>(dash_count)?;
            for _ in 0..dash_count {
                dashes.push(cursor.read_finite_f64("linetype.dash")?);
            }
            linetypes.push(Linetype {
                id,
                name,
                description,
                dashes,
            });
        }

        // 3. Text styles
        let style_count =
            read_bounded_count(&mut cursor, "text_styles", MAX_TABLE_ENTRIES, budget)?;
        let mut text_styles = try_vec_with_capacity::<TextStyle>(style_count)?;
        for _ in 0..style_count {
            let id = TextStyleId(cursor.read_u32()?);
            let name = StringId(cursor.read_u32()?);
            let font = StringId(cursor.read_u32()?);
            let fixed_height = cursor.read_finite_f64("text_style.fixed_height")?;
            let width_factor = cursor.read_finite_f64("text_style.width_factor")?;
            let oblique_angle = cursor.read_finite_f64("text_style.oblique_angle")?;
            text_styles.push(TextStyle {
                id,
                name,
                font,
                fixed_height,
                width_factor,
                oblique_angle,
            });
        }

        // 4. Block definitions
        let block_count = read_bounded_count(&mut cursor, "blocks", MAX_TABLE_ENTRIES, budget)?;
        let mut blocks = try_vec_with_capacity::<BlockDefinition>(block_count)?;
        for _ in 0..block_count {
            let id = BlockId(cursor.read_u32()?);
            let name = StringId(cursor.read_u32()?);
            let base_point = cursor.read_finite_point3("block.base_point")?;
            let min = cursor.read_finite_point3("block.local_aabb.min")?;
            let max = cursor.read_finite_point3("block.local_aabb.max")?;
            let local_aabb = Aabb3::new(min, max)?;
            let space_id = SpaceId(cursor.read_u32()?);
            blocks.push(BlockDefinition {
                id,
                name,
                base_point,
                local_aabb,
                space_id,
            });
        }

        // 5. Layouts
        let layout_count = read_bounded_count(&mut cursor, "layouts", MAX_TABLE_ENTRIES, budget)?;
        let mut layouts = try_vec_with_capacity::<Layout>(layout_count)?;
        for _ in 0..layout_count {
            let space_id = SpaceId(cursor.read_u32()?);
            let name = StringId(cursor.read_u32()?);
            let kind = LayoutKind::from_u8(cursor.read_u8()?)?;
            let active_byte = cursor.read_u8()?;
            let active = match active_byte {
                0 => false,
                1 => true,
                _ => return Err(Error::InvalidData("invalid layout active boolean")),
            };
            let min = cursor.read_finite_point3("layout.extents.min")?;
            let max = cursor.read_finite_point3("layout.extents.max")?;
            let extents = Aabb3::new(min, max)?;
            layouts.push(Layout {
                space_id,
                name,
                kind,
                extents,
                active,
            });
        }

        if cursor.remaining() != 0 {
            return Err(Error::InvalidData(
                "unexpected trailing bytes in Tables chunk",
            ));
        }

        let tables = Self {
            layers,
            linetypes,
            text_styles,
            blocks,
            layouts,
        };
        tables.validate()?;
        Ok(tables)
    }
}

/// Bitmask bit 0 for [`DimStyleOverrides`]: `text_style_id`.
pub const DIM_OVR_TEXT_STYLE_ID: u64 = 1 << 0;
/// Bitmask bit 1 for [`DimStyleOverrides`]: `text_height`.
pub const DIM_OVR_TEXT_HEIGHT: u64 = 1 << 1;
/// Bitmask bit 2 for [`DimStyleOverrides`]: `arrow_size`.
pub const DIM_OVR_ARROW_SIZE: u64 = 1 << 2;
/// Bitmask bit 3 for [`DimStyleOverrides`]: `ext_line_offset`.
pub const DIM_OVR_EXT_LINE_OFFSET: u64 = 1 << 3;
/// Bitmask bit 4 for [`DimStyleOverrides`]: `ext_line_extend`.
pub const DIM_OVR_EXT_LINE_EXTEND: u64 = 1 << 4;
/// Bitmask bit 5 for [`DimStyleOverrides`]: `text_gap`.
pub const DIM_OVR_TEXT_GAP: u64 = 1 << 5;
/// Bitmask bit 6 for [`DimStyleOverrides`]: `scale_factor`.
pub const DIM_OVR_SCALE_FACTOR: u64 = 1 << 6;
/// Bitmask bit 7 for [`DimStyleOverrides`]: `linear_scale`.
pub const DIM_OVR_LINEAR_SCALE: u64 = 1 << 7;
/// Bitmask bit 8 for [`DimStyleOverrides`]: `tick_size`.
pub const DIM_OVR_TICK_SIZE: u64 = 1 << 8;
/// Bitmask bit 9 for [`DimStyleOverrides`]: `center_mark_size`.
pub const DIM_OVR_CENTER_MARK_SIZE: u64 = 1 << 9;
/// Bitmask bit 10 for [`DimStyleOverrides`]: `dim_line_color`.
pub const DIM_OVR_DIM_LINE_COLOR: u64 = 1 << 10;
/// Bitmask bit 11 for [`DimStyleOverrides`]: `ext_line_color`.
pub const DIM_OVR_EXT_LINE_COLOR: u64 = 1 << 11;
/// Bitmask bit 12 for [`DimStyleOverrides`]: `text_color`.
pub const DIM_OVR_TEXT_COLOR: u64 = 1 << 12;
/// Bitmask bit 13 for [`DimStyleOverrides`]: `dim_line_weight`.
pub const DIM_OVR_DIM_LINE_WEIGHT: u64 = 1 << 13;
/// Bitmask bit 14 for [`DimStyleOverrides`]: `ext_line_weight`.
pub const DIM_OVR_EXT_LINE_WEIGHT: u64 = 1 << 14;
/// Bitmask bit 15 for [`DimStyleOverrides`]: `linear_precision`.
pub const DIM_OVR_LINEAR_PRECISION: u64 = 1 << 15;
/// Bitmask bit 16 for [`DimStyleOverrides`]: `angular_precision`.
pub const DIM_OVR_ANGULAR_PRECISION: u64 = 1 << 16;
/// Bitmask bit 17 for [`DimStyleOverrides`]: `linear_unit_format`.
pub const DIM_OVR_LINEAR_UNIT_FORMAT: u64 = 1 << 17;
/// Bitmask bit 18 for [`DimStyleOverrides`]: `angular_unit_format`.
pub const DIM_OVR_ANGULAR_UNIT_FORMAT: u64 = 1 << 18;
/// Bitmask bit 19 for [`DimStyleOverrides`]: `zero_suppression`.
pub const DIM_OVR_ZERO_SUPPRESSION: u64 = 1 << 19;
/// Bitmask bit 20 for [`DimStyleOverrides`]: `angular_zero_suppression`.
pub const DIM_OVR_ANGULAR_ZERO_SUPPRESSION: u64 = 1 << 20;
/// Bitmask bit 21 for [`DimStyleOverrides`]: `decimal_separator`.
pub const DIM_OVR_DECIMAL_SEPARATOR: u64 = 1 << 21;
/// Bitmask bit 22 for [`DimStyleOverrides`]: `text_vertical_pos`.
pub const DIM_OVR_TEXT_VERTICAL_POS: u64 = 1 << 22;
/// Bitmask bit 23 for [`DimStyleOverrides`]: `text_horizontal_pos`.
pub const DIM_OVR_TEXT_HORIZONTAL_POS: u64 = 1 << 23;
/// Bitmask bit 24 for [`DimStyleOverrides`]: `text_alignment_flags`.
pub const DIM_OVR_TEXT_ALIGNMENT_FLAGS: u64 = 1 << 24;
/// Bitmask bit 25 for [`DimStyleOverrides`]: `suppress_flags`.
pub const DIM_OVR_SUPPRESS_FLAGS: u64 = 1 << 25;
/// Bitmask bit 26 for [`DimStyleOverrides`]: `post_fix`.
pub const DIM_OVR_POST_FIX: u64 = 1 << 26;
/// Bitmask bit 27 for [`DimStyleOverrides`]: `arrow_block_1`.
pub const DIM_OVR_ARROW_BLOCK_1: u64 = 1 << 27;
/// Bitmask bit 28 for [`DimStyleOverrides`]: `arrow_block_2`.
pub const DIM_OVR_ARROW_BLOCK_2: u64 = 1 << 28;
/// Bitmask bit 29 for [`DimStyleOverrides`]: `dim_linetype_id`.
pub const DIM_OVR_DIM_LINETYPE_ID: u64 = 1 << 29;
/// Bitmask bit 30 for [`DimStyleOverrides`]: `ext1_linetype_id`.
pub const DIM_OVR_EXT1_LINETYPE_ID: u64 = 1 << 30;
/// Bitmask bit 31 for [`DimStyleOverrides`]: `ext2_linetype_id`.
pub const DIM_OVR_EXT2_LINETYPE_ID: u64 = 1 << 31;

/// Mask of all defined [`DimStyleOverrides`] bits (`0..=31`) in CADF v0.2.
pub const DIM_OVR_VALID_MASK: u64 = 0xFFFF_FFFF;

/// Dimension style definition stored in [`ExtendedTables`] (`CXTB`).
#[derive(Debug, Clone, PartialEq)]
pub struct DimStyle {
    /// Unique dimension style identifier.
    pub id: DimStyleId,
    /// Interned dimension style name.
    pub name: StringId,
    /// Text style referenced by dimension text (`Hard` ref).
    pub text_style_id: TextStyleId,
    /// Optional dimension line linetype (`Hard` ref when `Some`).
    pub dim_linetype_id: Option<LinetypeId>,
    /// Optional first extension line linetype (`Hard` ref when `Some`).
    pub ext1_linetype_id: Option<LinetypeId>,
    /// Optional second extension line linetype (`Hard` ref when `Some`).
    pub ext2_linetype_id: Option<LinetypeId>,
    /// Optional first arrowhead block (`Hard` ref when `Some`).
    pub arrow_block_1: Option<BlockId>,
    /// Optional second arrowhead block (`Hard` ref when `Some`).
    pub arrow_block_2: Option<BlockId>,
    /// Optional leader arrowhead block (`Hard` ref when `Some`).
    pub leader_arrow_block: Option<BlockId>,
    /// Dimension text height (`DIMTXT`, strictly `> 0.0`).
    pub text_height: f64,
    /// Arrowhead size (`DIMASZ`, `>= 0.0`).
    pub arrow_size: f64,
    /// Extension line offset from origin (`DIMEXO`, `>= 0.0`).
    pub ext_line_offset: f64,
    /// Extension line extension beyond dimension line (`DIMEXE`, `>= 0.0`).
    pub ext_line_extend: f64,
    /// Gap around dimension text (`DIMGAP`, finite).
    pub text_gap: f64,
    /// Overall dimension scale factor (`DIMSCALE`, `>= 0.0`).
    pub scale_factor: f64,
    /// Linear measurement scale factor (`DIMLFAC`, finite `!= 0.0`).
    pub linear_scale: f64,
    /// Architectural tick size (`DIMTSZ`, `>= 0.0`).
    pub tick_size: f64,
    /// Center mark size (`DIMCEN`, finite).
    pub center_mark_size: f64,
    /// Baseline dimension line spacing increment (`DIMDLI`, `>= 0.0`).
    pub dim_line_increment: f64,
    /// Rounding increment (`DIMRND`, `>= 0.0`).
    pub rounding: f64,
    /// Dimension line color (`DIMCLRD`).
    pub dim_line_color: Color,
    /// Extension line color (`DIMCLRE`).
    pub ext_line_color: Color,
    /// Dimension text color (`DIMCLRT`).
    pub text_color: Color,
    /// Dimension line weight (`DIMLWD`).
    pub dim_line_weight: i16,
    /// Extension line weight (`DIMLWE`).
    pub ext_line_weight: i16,
    /// Linear decimal precision (`DIMDEC`, `0..=12`).
    pub linear_precision: u8,
    /// Angular decimal precision (`DIMADEC`, `0..=12`).
    pub angular_precision: u8,
    /// Linear unit format (`DIMLUNIT`).
    pub linear_unit_format: u8,
    /// Angular unit format (`DIMAUNIT`).
    pub angular_unit_format: u8,
    /// Linear zero suppression flags (`DIMZIN`).
    pub zero_suppression: u8,
    /// Angular zero suppression flags (`DIMAZIN`).
    pub angular_zero_suppression: u8,
    /// Decimal separator byte (`DIMDSEP`, e.g. `b'.'` or `b','`).
    pub decimal_separator: u8,
    /// Text vertical placement (`DIMTAD`).
    pub text_vertical_pos: u8,
    /// Text horizontal placement (`DIMJUST`).
    pub text_horizontal_pos: u8,
    /// Text alignment flags (`DIMTIH` / `DIMTOH`).
    pub text_alignment_flags: u8,
    /// Dimension/extension line suppression flags (`DIMSD1`/`DIMSD2`/`DIMSE1`/`DIMSE2`).
    pub suppress_flags: u8,
    /// Prefix/suffix template (`DIMPOST`, empty string when unused).
    pub post_fix: StringId,
    /// Whether alternate units are enabled (`DIMALT`).
    pub alt_units_enabled: bool,
    /// Alternate units multiplier (`DIMALTF`, `> 0.0`).
    pub alt_scale: f64,
    /// Alternate units decimal precision (`DIMALTD`, `0..=12`).
    pub alt_precision: u8,
    /// Alternate units prefix/suffix template (`DIMAPOST`).
    pub alt_post_fix: StringId,
}

impl DimStyle {
    /// Creates a standard ISO-like [`DimStyle`] with sensible defaults.
    #[must_use]
    pub const fn default_with_id(
        id: DimStyleId,
        name: StringId,
        text_style_id: TextStyleId,
        empty_string: StringId,
    ) -> Self {
        Self {
            id,
            name,
            text_style_id,
            dim_linetype_id: None,
            ext1_linetype_id: None,
            ext2_linetype_id: None,
            arrow_block_1: None,
            arrow_block_2: None,
            leader_arrow_block: None,
            text_height: 2.5,
            arrow_size: 2.5,
            ext_line_offset: 0.625,
            ext_line_extend: 1.25,
            text_gap: 0.625,
            scale_factor: 1.0,
            linear_scale: 1.0,
            tick_size: 0.0,
            center_mark_size: 2.5,
            dim_line_increment: 3.75,
            rounding: 0.0,
            dim_line_color: Color::ByBlock,
            ext_line_color: Color::ByBlock,
            text_color: Color::ByBlock,
            dim_line_weight: -2,
            ext_line_weight: -2,
            linear_precision: 2,
            angular_precision: 0,
            linear_unit_format: 2,
            angular_unit_format: 0,
            zero_suppression: 8,
            angular_zero_suppression: 0,
            decimal_separator: b'.',
            text_vertical_pos: 1,
            text_horizontal_pos: 0,
            text_alignment_flags: 0,
            suppress_flags: 0,
            post_fix: empty_string,
            alt_units_enabled: false,
            alt_scale: 0.039_370_078_740_157_48,
            alt_precision: 2,
            alt_post_fix: empty_string,
        }
    }

    /// Validates all numeric invariants on this [`DimStyle`].
    pub fn validate(&self) -> Result<()> {
        if !self.text_height.is_finite() || self.text_height <= 0.0 {
            return Err(Error::InvalidData("dim_style.text_height must be > 0"));
        }
        if !self.arrow_size.is_finite() || self.arrow_size < 0.0 {
            return Err(Error::InvalidData("dim_style.arrow_size must be >= 0"));
        }
        if !self.ext_line_offset.is_finite() || self.ext_line_offset < 0.0 {
            return Err(Error::InvalidData("dim_style.ext_line_offset must be >= 0"));
        }
        if !self.ext_line_extend.is_finite() || self.ext_line_extend < 0.0 {
            return Err(Error::InvalidData("dim_style.ext_line_extend must be >= 0"));
        }
        validate_finite_f64(self.text_gap, "dim_style.text_gap")?;
        if !self.scale_factor.is_finite() || self.scale_factor < 0.0 {
            return Err(Error::InvalidData("dim_style.scale_factor must be >= 0"));
        }
        if !self.linear_scale.is_finite() || self.linear_scale == 0.0 {
            return Err(Error::InvalidData(
                "dim_style.linear_scale must be finite and non-zero",
            ));
        }
        if !self.tick_size.is_finite() || self.tick_size < 0.0 {
            return Err(Error::InvalidData("dim_style.tick_size must be >= 0"));
        }
        validate_finite_f64(self.center_mark_size, "dim_style.center_mark_size")?;
        if !self.dim_line_increment.is_finite() || self.dim_line_increment < 0.0 {
            return Err(Error::InvalidData(
                "dim_style.dim_line_increment must be >= 0",
            ));
        }
        if !self.rounding.is_finite() || self.rounding < 0.0 {
            return Err(Error::InvalidData("dim_style.rounding must be >= 0"));
        }
        if self.linear_precision > 12 {
            return Err(Error::InvalidData(
                "dim_style.linear_precision must be <= 12",
            ));
        }
        if self.angular_precision > 12 {
            return Err(Error::InvalidData(
                "dim_style.angular_precision must be <= 12",
            ));
        }
        if !self.alt_scale.is_finite() || self.alt_scale <= 0.0 {
            return Err(Error::InvalidData("dim_style.alt_scale must be > 0"));
        }
        if self.alt_precision > 12 {
            return Err(Error::InvalidData("dim_style.alt_precision must be <= 12"));
        }
        Ok(())
    }
}

/// Typed field storage for non-empty [`DimStyleOverrides`].
#[derive(Debug, Clone, PartialEq)]
pub struct DimStyleOverrideValues {
    /// Bit 0: overridden text style.
    pub text_style_id: TextStyleId,
    /// Bit 1: overridden text height (`> 0.0`).
    pub text_height: f64,
    /// Bit 2: overridden arrow size (`>= 0.0`).
    pub arrow_size: f64,
    /// Bit 3: overridden extension line offset (`>= 0.0`).
    pub ext_line_offset: f64,
    /// Bit 4: overridden extension line extension (`>= 0.0`).
    pub ext_line_extend: f64,
    /// Bit 5: overridden text gap.
    pub text_gap: f64,
    /// Bit 6: overridden overall scale factor (`>= 0.0`).
    pub scale_factor: f64,
    /// Bit 7: overridden linear scale (`!= 0.0`).
    pub linear_scale: f64,
    /// Bit 8: overridden tick size (`>= 0.0`).
    pub tick_size: f64,
    /// Bit 9: overridden center mark size.
    pub center_mark_size: f64,
    /// Bit 10: overridden dimension line color.
    pub dim_line_color: Color,
    /// Bit 11: overridden extension line color.
    pub ext_line_color: Color,
    /// Bit 12: overridden text color.
    pub text_color: Color,
    /// Bit 13: overridden dimension line weight.
    pub dim_line_weight: i16,
    /// Bit 14: overridden extension line weight.
    pub ext_line_weight: i16,
    /// Bit 15: overridden linear precision (`0..=12`).
    pub linear_precision: u8,
    /// Bit 16: overridden angular precision (`0..=12`).
    pub angular_precision: u8,
    /// Bit 17: overridden linear unit format.
    pub linear_unit_format: u8,
    /// Bit 18: overridden angular unit format.
    pub angular_unit_format: u8,
    /// Bit 19: overridden linear zero suppression.
    pub zero_suppression: u8,
    /// Bit 20: overridden angular zero suppression.
    pub angular_zero_suppression: u8,
    /// Bit 21: overridden decimal separator byte.
    pub decimal_separator: u8,
    /// Bit 22: overridden text vertical position.
    pub text_vertical_pos: u8,
    /// Bit 23: overridden text horizontal position.
    pub text_horizontal_pos: u8,
    /// Bit 24: overridden text alignment flags.
    pub text_alignment_flags: u8,
    /// Bit 25: overridden suppress flags.
    pub suppress_flags: u8,
    /// Bit 26: overridden prefix/suffix template (`DIMPOST`).
    pub post_fix: StringId,
    /// Bit 27: overridden first arrow block (`Option<BlockId>`).
    pub arrow_block_1: Option<BlockId>,
    /// Bit 28: overridden second arrow block (`Option<BlockId>`).
    pub arrow_block_2: Option<BlockId>,
    /// Bit 29: overridden dimension line linetype (`Option<LinetypeId>`).
    pub dim_linetype_id: Option<LinetypeId>,
    /// Bit 30: overridden first extension line linetype (`Option<LinetypeId>`).
    pub ext1_linetype_id: Option<LinetypeId>,
    /// Bit 31: overridden second extension line linetype (`Option<LinetypeId>`).
    pub ext2_linetype_id: Option<LinetypeId>,
}

impl Default for DimStyleOverrideValues {
    fn default() -> Self {
        Self {
            text_style_id: TextStyleId(0),
            text_height: 2.5,
            arrow_size: 2.5,
            ext_line_offset: 0.625,
            ext_line_extend: 1.25,
            text_gap: 0.625,
            scale_factor: 1.0,
            linear_scale: 1.0,
            tick_size: 0.0,
            center_mark_size: 2.5,
            dim_line_color: Color::ByBlock,
            ext_line_color: Color::ByBlock,
            text_color: Color::ByBlock,
            dim_line_weight: -2,
            ext_line_weight: -2,
            linear_precision: 2,
            angular_precision: 0,
            linear_unit_format: 2,
            angular_unit_format: 0,
            zero_suppression: 8,
            angular_zero_suppression: 0,
            decimal_separator: b'.',
            text_vertical_pos: 1,
            text_horizontal_pos: 0,
            text_alignment_flags: 0,
            suppress_flags: 0,
            post_fix: StringId(0),
            arrow_block_1: None,
            arrow_block_2: None,
            dim_linetype_id: None,
            ext1_linetype_id: None,
            ext2_linetype_id: None,
        }
    }
}

/// Compact bitmask per-entity dimension style overrides (zero heap allocation when `mask == 0`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DimStyleOverrides {
    /// Bitmask of overridden fields (`bits 0..=31`; `0` means no overrides).
    pub mask: u64,
    /// Boxed override values; invariant: `mask == 0` iff `values.is_none()`.
    pub values: Option<Box<DimStyleOverrideValues>>,
}

impl DimStyleOverrides {
    /// Returns an empty [`DimStyleOverrides`] with zero heap allocation.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            mask: 0,
            values: None,
        }
    }

    /// Returns `true` when no override bits are set.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.mask == 0
    }

    /// Ensures `values` is allocated and returns a mutable reference to it, setting `bit` in `mask`.
    pub fn set_bit_mut(&mut self, bit: u64) -> &mut DimStyleOverrideValues {
        self.mask |= bit;
        self.values
            .get_or_insert_with(|| Box::new(DimStyleOverrideValues::default()))
    }

    /// Validates mask/values invariants and every active overridden field.
    pub fn validate(&self) -> Result<()> {
        if (self.mask & !DIM_OVR_VALID_MASK) != 0 {
            return Err(Error::InvalidData(
                "dim_style_overrides contains unknown high bit(s) >= 32",
            ));
        }
        if self.mask == 0 {
            if self.values.is_some() {
                return Err(Error::InvalidData(
                    "dim_style_overrides must have values == None when mask == 0",
                ));
            }
            return Ok(());
        }
        let Some(v) = self.values.as_deref() else {
            return Err(Error::InvalidData(
                "dim_style_overrides must have values == Some when mask != 0",
            ));
        };
        if (self.mask & DIM_OVR_TEXT_HEIGHT) != 0
            && (!v.text_height.is_finite() || v.text_height <= 0.0)
        {
            return Err(Error::InvalidData("dim override text_height must be > 0"));
        }
        if (self.mask & DIM_OVR_ARROW_SIZE) != 0
            && (!v.arrow_size.is_finite() || v.arrow_size < 0.0)
        {
            return Err(Error::InvalidData("dim override arrow_size must be >= 0"));
        }
        if (self.mask & DIM_OVR_EXT_LINE_OFFSET) != 0
            && (!v.ext_line_offset.is_finite() || v.ext_line_offset < 0.0)
        {
            return Err(Error::InvalidData(
                "dim override ext_line_offset must be >= 0",
            ));
        }
        if (self.mask & DIM_OVR_EXT_LINE_EXTEND) != 0
            && (!v.ext_line_extend.is_finite() || v.ext_line_extend < 0.0)
        {
            return Err(Error::InvalidData(
                "dim override ext_line_extend must be >= 0",
            ));
        }
        if (self.mask & DIM_OVR_TEXT_GAP) != 0 {
            validate_finite_f64(v.text_gap, "dim override text_gap")?;
        }
        if (self.mask & DIM_OVR_SCALE_FACTOR) != 0
            && (!v.scale_factor.is_finite() || v.scale_factor < 0.0)
        {
            return Err(Error::InvalidData("dim override scale_factor must be >= 0"));
        }
        if (self.mask & DIM_OVR_LINEAR_SCALE) != 0
            && (!v.linear_scale.is_finite() || v.linear_scale == 0.0)
        {
            return Err(Error::InvalidData(
                "dim override linear_scale must be finite and non-zero",
            ));
        }
        if (self.mask & DIM_OVR_TICK_SIZE) != 0 && (!v.tick_size.is_finite() || v.tick_size < 0.0) {
            return Err(Error::InvalidData("dim override tick_size must be >= 0"));
        }
        if (self.mask & DIM_OVR_CENTER_MARK_SIZE) != 0 {
            validate_finite_f64(v.center_mark_size, "dim override center_mark_size")?;
        }
        if (self.mask & DIM_OVR_LINEAR_PRECISION) != 0 && v.linear_precision > 12 {
            return Err(Error::InvalidData(
                "dim override linear_precision must be <= 12",
            ));
        }
        if (self.mask & DIM_OVR_ANGULAR_PRECISION) != 0 && v.angular_precision > 12 {
            return Err(Error::InvalidData(
                "dim override angular_precision must be <= 12",
            ));
        }
        Ok(())
    }

    /// Appends canonical wire bytes (`mask: u64` + active fields in ascending bit order `0..=31`).
    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<()> {
        self.validate()?;
        out.extend_from_slice(&self.mask.to_le_bytes());
        let Some(v) = self.values.as_deref() else {
            return Ok(());
        };
        let m = self.mask;
        if (m & DIM_OVR_TEXT_STYLE_ID) != 0 {
            out.extend_from_slice(&v.text_style_id.0.to_le_bytes());
        }
        if (m & DIM_OVR_TEXT_HEIGHT) != 0 {
            out.extend_from_slice(&v.text_height.to_le_bytes());
        }
        if (m & DIM_OVR_ARROW_SIZE) != 0 {
            out.extend_from_slice(&v.arrow_size.to_le_bytes());
        }
        if (m & DIM_OVR_EXT_LINE_OFFSET) != 0 {
            out.extend_from_slice(&v.ext_line_offset.to_le_bytes());
        }
        if (m & DIM_OVR_EXT_LINE_EXTEND) != 0 {
            out.extend_from_slice(&v.ext_line_extend.to_le_bytes());
        }
        if (m & DIM_OVR_TEXT_GAP) != 0 {
            out.extend_from_slice(&v.text_gap.to_le_bytes());
        }
        if (m & DIM_OVR_SCALE_FACTOR) != 0 {
            out.extend_from_slice(&v.scale_factor.to_le_bytes());
        }
        if (m & DIM_OVR_LINEAR_SCALE) != 0 {
            out.extend_from_slice(&v.linear_scale.to_le_bytes());
        }
        if (m & DIM_OVR_TICK_SIZE) != 0 {
            out.extend_from_slice(&v.tick_size.to_le_bytes());
        }
        if (m & DIM_OVR_CENTER_MARK_SIZE) != 0 {
            out.extend_from_slice(&v.center_mark_size.to_le_bytes());
        }
        if (m & DIM_OVR_DIM_LINE_COLOR) != 0 {
            out.extend_from_slice(&v.dim_line_color.to_bytes());
        }
        if (m & DIM_OVR_EXT_LINE_COLOR) != 0 {
            out.extend_from_slice(&v.ext_line_color.to_bytes());
        }
        if (m & DIM_OVR_TEXT_COLOR) != 0 {
            out.extend_from_slice(&v.text_color.to_bytes());
        }
        if (m & DIM_OVR_DIM_LINE_WEIGHT) != 0 {
            out.extend_from_slice(&v.dim_line_weight.to_le_bytes());
        }
        if (m & DIM_OVR_EXT_LINE_WEIGHT) != 0 {
            out.extend_from_slice(&v.ext_line_weight.to_le_bytes());
        }
        if (m & DIM_OVR_LINEAR_PRECISION) != 0 {
            out.push(v.linear_precision);
        }
        if (m & DIM_OVR_ANGULAR_PRECISION) != 0 {
            out.push(v.angular_precision);
        }
        if (m & DIM_OVR_LINEAR_UNIT_FORMAT) != 0 {
            out.push(v.linear_unit_format);
        }
        if (m & DIM_OVR_ANGULAR_UNIT_FORMAT) != 0 {
            out.push(v.angular_unit_format);
        }
        if (m & DIM_OVR_ZERO_SUPPRESSION) != 0 {
            out.push(v.zero_suppression);
        }
        if (m & DIM_OVR_ANGULAR_ZERO_SUPPRESSION) != 0 {
            out.push(v.angular_zero_suppression);
        }
        if (m & DIM_OVR_DECIMAL_SEPARATOR) != 0 {
            out.push(v.decimal_separator);
        }
        if (m & DIM_OVR_TEXT_VERTICAL_POS) != 0 {
            out.push(v.text_vertical_pos);
        }
        if (m & DIM_OVR_TEXT_HORIZONTAL_POS) != 0 {
            out.push(v.text_horizontal_pos);
        }
        if (m & DIM_OVR_TEXT_ALIGNMENT_FLAGS) != 0 {
            out.push(v.text_alignment_flags);
        }
        if (m & DIM_OVR_SUPPRESS_FLAGS) != 0 {
            out.push(v.suppress_flags);
        }
        if (m & DIM_OVR_POST_FIX) != 0 {
            out.extend_from_slice(&v.post_fix.0.to_le_bytes());
        }
        if (m & DIM_OVR_ARROW_BLOCK_1) != 0 {
            write_opt_u32(out, v.arrow_block_1.map(|id| id.0));
        }
        if (m & DIM_OVR_ARROW_BLOCK_2) != 0 {
            write_opt_u32(out, v.arrow_block_2.map(|id| id.0));
        }
        if (m & DIM_OVR_DIM_LINETYPE_ID) != 0 {
            write_opt_u32(out, v.dim_linetype_id.map(|id| id.0));
        }
        if (m & DIM_OVR_EXT1_LINETYPE_ID) != 0 {
            write_opt_u32(out, v.ext1_linetype_id.map(|id| id.0));
        }
        if (m & DIM_OVR_EXT2_LINETYPE_ID) != 0 {
            write_opt_u32(out, v.ext2_linetype_id.map(|id| id.0));
        }
        Ok(())
    }

    /// Decodes a [`DimStyleOverrides`] from `bytes` starting at `*offset`, advancing `*offset`.
    pub fn decode_from_slice(bytes: &[u8], offset: &mut usize) -> Result<Self> {
        let mut cursor = TableCursor {
            bytes,
            pos: *offset,
        };
        let mask = cursor.read_u64()?;
        if (mask & !DIM_OVR_VALID_MASK) != 0 {
            return Err(Error::InvalidData(
                "dim_style_overrides contains unknown high bit(s) >= 32",
            ));
        }
        if mask == 0 {
            *offset = cursor.pos;
            return Ok(Self::empty());
        }
        let mut v = DimStyleOverrideValues::default();
        if (mask & DIM_OVR_TEXT_STYLE_ID) != 0 {
            v.text_style_id = TextStyleId(cursor.read_u32()?);
        }
        if (mask & DIM_OVR_TEXT_HEIGHT) != 0 {
            v.text_height = cursor.read_finite_f64("dim_ovr.text_height")?;
        }
        if (mask & DIM_OVR_ARROW_SIZE) != 0 {
            v.arrow_size = cursor.read_finite_f64("dim_ovr.arrow_size")?;
        }
        if (mask & DIM_OVR_EXT_LINE_OFFSET) != 0 {
            v.ext_line_offset = cursor.read_finite_f64("dim_ovr.ext_line_offset")?;
        }
        if (mask & DIM_OVR_EXT_LINE_EXTEND) != 0 {
            v.ext_line_extend = cursor.read_finite_f64("dim_ovr.ext_line_extend")?;
        }
        if (mask & DIM_OVR_TEXT_GAP) != 0 {
            v.text_gap = cursor.read_finite_f64("dim_ovr.text_gap")?;
        }
        if (mask & DIM_OVR_SCALE_FACTOR) != 0 {
            v.scale_factor = cursor.read_finite_f64("dim_ovr.scale_factor")?;
        }
        if (mask & DIM_OVR_LINEAR_SCALE) != 0 {
            v.linear_scale = cursor.read_finite_f64("dim_ovr.linear_scale")?;
        }
        if (mask & DIM_OVR_TICK_SIZE) != 0 {
            v.tick_size = cursor.read_finite_f64("dim_ovr.tick_size")?;
        }
        if (mask & DIM_OVR_CENTER_MARK_SIZE) != 0 {
            v.center_mark_size = cursor.read_finite_f64("dim_ovr.center_mark_size")?;
        }
        if (mask & DIM_OVR_DIM_LINE_COLOR) != 0 {
            v.dim_line_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
        }
        if (mask & DIM_OVR_EXT_LINE_COLOR) != 0 {
            v.ext_line_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
        }
        if (mask & DIM_OVR_TEXT_COLOR) != 0 {
            v.text_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
        }
        if (mask & DIM_OVR_DIM_LINE_WEIGHT) != 0 {
            v.dim_line_weight = cursor.read_i16()?;
        }
        if (mask & DIM_OVR_EXT_LINE_WEIGHT) != 0 {
            v.ext_line_weight = cursor.read_i16()?;
        }
        if (mask & DIM_OVR_LINEAR_PRECISION) != 0 {
            v.linear_precision = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_ANGULAR_PRECISION) != 0 {
            v.angular_precision = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_LINEAR_UNIT_FORMAT) != 0 {
            v.linear_unit_format = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_ANGULAR_UNIT_FORMAT) != 0 {
            v.angular_unit_format = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_ZERO_SUPPRESSION) != 0 {
            v.zero_suppression = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_ANGULAR_ZERO_SUPPRESSION) != 0 {
            v.angular_zero_suppression = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_DECIMAL_SEPARATOR) != 0 {
            v.decimal_separator = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_TEXT_VERTICAL_POS) != 0 {
            v.text_vertical_pos = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_TEXT_HORIZONTAL_POS) != 0 {
            v.text_horizontal_pos = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_TEXT_ALIGNMENT_FLAGS) != 0 {
            v.text_alignment_flags = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_SUPPRESS_FLAGS) != 0 {
            v.suppress_flags = cursor.read_u8()?;
        }
        if (mask & DIM_OVR_POST_FIX) != 0 {
            v.post_fix = StringId(cursor.read_u32()?);
        }
        if (mask & DIM_OVR_ARROW_BLOCK_1) != 0 {
            v.arrow_block_1 = cursor.read_opt_u32()?.map(BlockId);
        }
        if (mask & DIM_OVR_ARROW_BLOCK_2) != 0 {
            v.arrow_block_2 = cursor.read_opt_u32()?.map(BlockId);
        }
        if (mask & DIM_OVR_DIM_LINETYPE_ID) != 0 {
            v.dim_linetype_id = cursor.read_opt_u32()?.map(LinetypeId);
        }
        if (mask & DIM_OVR_EXT1_LINETYPE_ID) != 0 {
            v.ext1_linetype_id = cursor.read_opt_u32()?.map(LinetypeId);
        }
        if (mask & DIM_OVR_EXT2_LINETYPE_ID) != 0 {
            v.ext2_linetype_id = cursor.read_opt_u32()?.map(LinetypeId);
        }
        let overrides = Self {
            mask,
            values: Some(Box::new(v)),
        };
        overrides.validate()?;
        *offset = cursor.pos;
        Ok(overrides)
    }
}

/// Multi-leader style definition stored in [`ExtendedTables`] (`CXTB`).
#[derive(Debug, Clone, PartialEq)]
pub struct MLeaderStyle {
    /// Unique multi-leader style identifier.
    pub id: MLeaderStyleId,
    /// Interned style name.
    pub name: StringId,
    /// Text style used by MText content (`Hard` ref).
    pub text_style_id: TextStyleId,
    /// Optional arrowhead block (`Hard` ref when `Some`).
    pub arrow_block_id: Option<BlockId>,
    /// Optional content block (`Hard` ref when `Some`).
    pub content_block_id: Option<BlockId>,
    /// Optional leader line linetype (`Hard` ref when `Some`).
    pub leader_linetype_id: Option<LinetypeId>,
    /// Leader line color.
    pub leader_color: Color,
    /// MText content color.
    pub text_color: Color,
    /// Leader lineweight.
    pub leader_lineweight: i16,
    /// Leader type (`0 = None`, `1 = Straight`, `2 = Spline`).
    pub leader_type: u8,
    /// Content type (`0 = None`, `1 = Block`, `2 = MText`).
    pub content_type: u8,
    /// Arrowhead size (`>= 0.0`).
    pub arrow_size: f64,
    /// MText height (`> 0.0`).
    pub text_height: f64,
    /// Dogleg length (`>= 0.0`).
    pub dogleg_length: f64,
    /// Landing gap (`>= 0.0`).
    pub landing_gap: f64,
    /// Whether landing is enabled.
    pub enable_landing: bool,
    /// Whether dogleg is enabled.
    pub enable_dogleg: bool,
    /// Overall multi-leader scale (`> 0.0`).
    pub scale: f64,
}

impl MLeaderStyle {
    /// Validates numeric and enum invariants on this [`MLeaderStyle`].
    pub fn validate(&self) -> Result<()> {
        if self.leader_type > 2 {
            return Err(Error::InvalidData(
                "mleader_style.leader_type must be 0, 1, or 2",
            ));
        }
        if self.content_type > 2 {
            return Err(Error::InvalidData(
                "mleader_style.content_type must be 0, 1, or 2",
            ));
        }
        if !self.arrow_size.is_finite() || self.arrow_size < 0.0 {
            return Err(Error::InvalidData("mleader_style.arrow_size must be >= 0"));
        }
        if !self.text_height.is_finite() || self.text_height <= 0.0 {
            return Err(Error::InvalidData("mleader_style.text_height must be > 0"));
        }
        if !self.dogleg_length.is_finite() || self.dogleg_length < 0.0 {
            return Err(Error::InvalidData(
                "mleader_style.dogleg_length must be >= 0",
            ));
        }
        if !self.landing_gap.is_finite() || self.landing_gap < 0.0 {
            return Err(Error::InvalidData("mleader_style.landing_gap must be >= 0"));
        }
        if !self.scale.is_finite() || self.scale <= 0.0 {
            return Err(Error::InvalidData("mleader_style.scale must be > 0"));
        }
        Ok(())
    }
}

/// Table style definition stored in [`ExtendedTables`] (`CXTB`).
#[derive(Debug, Clone, PartialEq)]
pub struct TableStyle {
    /// Unique table style identifier.
    pub id: TableStyleId,
    /// Interned style name.
    pub name: StringId,
    /// Default cell text style (`Hard` ref).
    pub text_style_id: TextStyleId,
    /// Flow direction (`0 = Down`, `1 = Up`).
    pub flow_direction: u8,
    /// Horizontal cell margin (`>= 0.0`).
    pub horizontal_cell_margin: f64,
    /// Vertical cell margin (`>= 0.0`).
    pub vertical_cell_margin: f64,
    /// Whether the title row is suppressed.
    pub title_suppressed: bool,
    /// Whether the header row is suppressed.
    pub header_suppressed: bool,
    /// Title row text height (`> 0.0`).
    pub title_text_height: f64,
    /// Header row text height (`> 0.0`).
    pub header_text_height: f64,
    /// Data row text height (`> 0.0`).
    pub data_text_height: f64,
    /// Grid border color.
    pub grid_color: Color,
    /// Default text color.
    pub text_color: Color,
    /// Optional default cell background fill color.
    pub fill_color: Option<Color>,
}

impl TableStyle {
    /// Validates numeric and enum invariants on this [`TableStyle`].
    pub fn validate(&self) -> Result<()> {
        if self.flow_direction > 1 {
            return Err(Error::InvalidData(
                "table_style.flow_direction must be 0 (Down) or 1 (Up)",
            ));
        }
        if !self.horizontal_cell_margin.is_finite() || self.horizontal_cell_margin < 0.0 {
            return Err(Error::InvalidData(
                "table_style.horizontal_cell_margin must be >= 0",
            ));
        }
        if !self.vertical_cell_margin.is_finite() || self.vertical_cell_margin < 0.0 {
            return Err(Error::InvalidData(
                "table_style.vertical_cell_margin must be >= 0",
            ));
        }
        if !self.title_text_height.is_finite() || self.title_text_height <= 0.0 {
            return Err(Error::InvalidData(
                "table_style.title_text_height must be > 0",
            ));
        }
        if !self.header_text_height.is_finite() || self.header_text_height <= 0.0 {
            return Err(Error::InvalidData(
                "table_style.header_text_height must be > 0",
            ));
        }
        if !self.data_text_height.is_finite() || self.data_text_height <= 0.0 {
            return Err(Error::InvalidData(
                "table_style.data_text_height must be > 0",
            ));
        }
        Ok(())
    }
}

/// Container for the 3 CADF v0.2 extended style tables (`CXTB` chunk).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ExtendedTables {
    /// Dimension style table.
    pub dim_styles: Vec<DimStyle>,
    /// Multi-leader style table.
    pub mleader_styles: Vec<MLeaderStyle>,
    /// Table style table.
    pub table_styles: Vec<TableStyle>,
}

impl ExtendedTables {
    /// Returns `true` when all extended style tables are empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dim_styles.is_empty() && self.mleader_styles.is_empty() && self.table_styles.is_empty()
    }

    /// Looks up a [`DimStyle`] by [`DimStyleId`].
    #[must_use]
    pub fn dim_style(&self, id: DimStyleId) -> Option<&DimStyle> {
        self.dim_styles.iter().find(|s| s.id == id)
    }

    /// Looks up an [`MLeaderStyle`] by [`MLeaderStyleId`].
    #[must_use]
    pub fn mleader_style(&self, id: MLeaderStyleId) -> Option<&MLeaderStyle> {
        self.mleader_styles.iter().find(|s| s.id == id)
    }

    /// Looks up a [`TableStyle`] by [`TableStyleId`].
    #[must_use]
    pub fn table_style(&self, id: TableStyleId) -> Option<&TableStyle> {
        self.table_styles.iter().find(|s| s.id == id)
    }

    /// Validates unique IDs, bounds, and numeric invariants across all extended tables.
    pub fn validate(&self) -> Result<()> {
        if self.dim_styles.len() > MAX_TABLE_ENTRIES {
            return Err(Error::BudgetExceeded {
                resource: "dim_styles",
                limit: MAX_TABLE_ENTRIES as u64,
                requested: self.dim_styles.len() as u64,
            });
        }
        if self.mleader_styles.len() > MAX_TABLE_ENTRIES {
            return Err(Error::BudgetExceeded {
                resource: "mleader_styles",
                limit: MAX_TABLE_ENTRIES as u64,
                requested: self.mleader_styles.len() as u64,
            });
        }
        if self.table_styles.len() > MAX_TABLE_ENTRIES {
            return Err(Error::BudgetExceeded {
                resource: "table_styles",
                limit: MAX_TABLE_ENTRIES as u64,
                requested: self.table_styles.len() as u64,
            });
        }

        let mut dim_ids = BTreeSet::new();
        for style in &self.dim_styles {
            if !dim_ids.insert(style.id) {
                return Err(Error::InvalidData("duplicate DimStyleId in ExtendedTables"));
            }
            style.validate()?;
        }

        let mut mleader_ids = BTreeSet::new();
        for style in &self.mleader_styles {
            if !mleader_ids.insert(style.id) {
                return Err(Error::InvalidData(
                    "duplicate MLeaderStyleId in ExtendedTables",
                ));
            }
            style.validate()?;
        }

        let mut table_ids = BTreeSet::new();
        for style in &self.table_styles {
            if !table_ids.insert(style.id) {
                return Err(Error::InvalidData(
                    "duplicate TableStyleId in ExtendedTables",
                ));
            }
            style.validate()?;
        }

        Ok(())
    }

    /// Encodes all extended tables into deterministic canonical `CXTB v1` little-endian bytes
    /// (entries sorted ascending by ID).
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;

        let mut dim_styles: Vec<&DimStyle> = self.dim_styles.iter().collect();
        dim_styles.sort_unstable_by_key(|s| s.id);
        let mut mleader_styles: Vec<&MLeaderStyle> = self.mleader_styles.iter().collect();
        mleader_styles.sort_unstable_by_key(|s| s.id);
        let mut table_styles: Vec<&TableStyle> = self.table_styles.iter().collect();
        table_styles.sort_unstable_by_key(|s| s.id);

        // Estimate capacity with fallible reservation
        let est_bytes = 20usize
            .saturating_add(dim_styles.len().saturating_mul(180))
            .saturating_add(mleader_styles.len().saturating_mul(96))
            .saturating_add(table_styles.len().saturating_mul(80));
        let mut out = try_vec_with_capacity::<u8>(est_bytes)?;

        out.extend_from_slice(&EXTENDED_TABLES_MAGIC);
        out.extend_from_slice(&EXTENDED_TABLES_VERSION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());

        // 1. DimStyles
        write_len_u32(&mut out, dim_styles.len())?;
        for s in dim_styles {
            out.extend_from_slice(&s.id.0.to_le_bytes());
            out.extend_from_slice(&s.name.0.to_le_bytes());
            out.extend_from_slice(&s.text_style_id.0.to_le_bytes());
            write_opt_u32(&mut out, s.dim_linetype_id.map(|id| id.0));
            write_opt_u32(&mut out, s.ext1_linetype_id.map(|id| id.0));
            write_opt_u32(&mut out, s.ext2_linetype_id.map(|id| id.0));
            write_opt_u32(&mut out, s.arrow_block_1.map(|id| id.0));
            write_opt_u32(&mut out, s.arrow_block_2.map(|id| id.0));
            write_opt_u32(&mut out, s.leader_arrow_block.map(|id| id.0));
            out.extend_from_slice(&s.text_height.to_le_bytes());
            out.extend_from_slice(&s.arrow_size.to_le_bytes());
            out.extend_from_slice(&s.ext_line_offset.to_le_bytes());
            out.extend_from_slice(&s.ext_line_extend.to_le_bytes());
            out.extend_from_slice(&s.text_gap.to_le_bytes());
            out.extend_from_slice(&s.scale_factor.to_le_bytes());
            out.extend_from_slice(&s.linear_scale.to_le_bytes());
            out.extend_from_slice(&s.tick_size.to_le_bytes());
            out.extend_from_slice(&s.center_mark_size.to_le_bytes());
            out.extend_from_slice(&s.dim_line_increment.to_le_bytes());
            out.extend_from_slice(&s.rounding.to_le_bytes());
            out.extend_from_slice(&s.dim_line_color.to_bytes());
            out.extend_from_slice(&s.ext_line_color.to_bytes());
            out.extend_from_slice(&s.text_color.to_bytes());
            out.extend_from_slice(&s.dim_line_weight.to_le_bytes());
            out.extend_from_slice(&s.ext_line_weight.to_le_bytes());
            out.push(s.linear_precision);
            out.push(s.angular_precision);
            out.push(s.linear_unit_format);
            out.push(s.angular_unit_format);
            out.push(s.zero_suppression);
            out.push(s.angular_zero_suppression);
            out.push(s.decimal_separator);
            out.push(s.text_vertical_pos);
            out.push(s.text_horizontal_pos);
            out.push(s.text_alignment_flags);
            out.push(s.suppress_flags);
            out.extend_from_slice(&s.post_fix.0.to_le_bytes());
            out.push(u8::from(s.alt_units_enabled));
            out.extend_from_slice(&s.alt_scale.to_le_bytes());
            out.push(s.alt_precision);
            out.extend_from_slice(&s.alt_post_fix.0.to_le_bytes());
        }

        // 2. MLeaderStyles
        write_len_u32(&mut out, mleader_styles.len())?;
        for s in mleader_styles {
            out.extend_from_slice(&s.id.0.to_le_bytes());
            out.extend_from_slice(&s.name.0.to_le_bytes());
            out.extend_from_slice(&s.text_style_id.0.to_le_bytes());
            write_opt_u32(&mut out, s.arrow_block_id.map(|id| id.0));
            write_opt_u32(&mut out, s.content_block_id.map(|id| id.0));
            write_opt_u32(&mut out, s.leader_linetype_id.map(|id| id.0));
            out.extend_from_slice(&s.leader_color.to_bytes());
            out.extend_from_slice(&s.text_color.to_bytes());
            out.extend_from_slice(&s.leader_lineweight.to_le_bytes());
            out.push(s.leader_type);
            out.push(s.content_type);
            out.extend_from_slice(&s.arrow_size.to_le_bytes());
            out.extend_from_slice(&s.text_height.to_le_bytes());
            out.extend_from_slice(&s.dogleg_length.to_le_bytes());
            out.extend_from_slice(&s.landing_gap.to_le_bytes());
            out.push(u8::from(s.enable_landing));
            out.push(u8::from(s.enable_dogleg));
            out.extend_from_slice(&s.scale.to_le_bytes());
        }

        // 3. TableStyles
        write_len_u32(&mut out, table_styles.len())?;
        for s in table_styles {
            out.extend_from_slice(&s.id.0.to_le_bytes());
            out.extend_from_slice(&s.name.0.to_le_bytes());
            out.extend_from_slice(&s.text_style_id.0.to_le_bytes());
            out.push(s.flow_direction);
            out.extend_from_slice(&s.horizontal_cell_margin.to_le_bytes());
            out.extend_from_slice(&s.vertical_cell_margin.to_le_bytes());
            out.push(u8::from(s.title_suppressed));
            out.push(u8::from(s.header_suppressed));
            out.extend_from_slice(&s.title_text_height.to_le_bytes());
            out.extend_from_slice(&s.header_text_height.to_le_bytes());
            out.extend_from_slice(&s.data_text_height.to_le_bytes());
            out.extend_from_slice(&s.grid_color.to_bytes());
            out.extend_from_slice(&s.text_color.to_bytes());
            write_opt_color(&mut out, s.fill_color);
        }

        Ok(out)
    }

    /// Decodes a `CXTB v1` extended tables chunk with full validation and DoS bounds.
    pub fn decode(bytes: &[u8], limits: &Limits, budget: &mut WorkBudget) -> Result<Self> {
        if bytes.len() as u64 > limits.max_chunk_uncompressed_len {
            return Err(Error::BudgetExceeded {
                resource: "chunk_uncompressed_len",
                limit: limits.max_chunk_uncompressed_len,
                requested: bytes.len() as u64,
            });
        }
        let mut cursor = TableCursor::new(bytes);
        if cursor.read_exact::<4>()? != EXTENDED_TABLES_MAGIC {
            return Err(Error::InvalidData("invalid ExtendedTables chunk magic"));
        }
        if cursor.read_u16()? != EXTENDED_TABLES_VERSION {
            return Err(Error::InvalidData(
                "unsupported ExtendedTables chunk version",
            ));
        }
        let reserved = cursor.read_u16()?;
        if reserved != 0 {
            return Err(Error::InvalidData(
                "non-zero reserved field in ExtendedTables header",
            ));
        }

        // 1. DimStyles
        let dim_count = read_bounded_count(&mut cursor, "dim_styles", MAX_TABLE_ENTRIES, budget)?;
        let mut dim_styles = try_vec_with_capacity::<DimStyle>(dim_count)?;
        for _ in 0..dim_count {
            let id = DimStyleId(cursor.read_u32()?);
            let name = StringId(cursor.read_u32()?);
            let text_style_id = TextStyleId(cursor.read_u32()?);
            let dim_linetype_id = cursor.read_opt_u32()?.map(LinetypeId);
            let ext1_linetype_id = cursor.read_opt_u32()?.map(LinetypeId);
            let ext2_linetype_id = cursor.read_opt_u32()?.map(LinetypeId);
            let arrow_block_1 = cursor.read_opt_u32()?.map(BlockId);
            let arrow_block_2 = cursor.read_opt_u32()?.map(BlockId);
            let leader_arrow_block = cursor.read_opt_u32()?.map(BlockId);
            let text_height = cursor.read_finite_f64("dim_style.text_height")?;
            let arrow_size = cursor.read_finite_f64("dim_style.arrow_size")?;
            let ext_line_offset = cursor.read_finite_f64("dim_style.ext_line_offset")?;
            let ext_line_extend = cursor.read_finite_f64("dim_style.ext_line_extend")?;
            let text_gap = cursor.read_finite_f64("dim_style.text_gap")?;
            let scale_factor = cursor.read_finite_f64("dim_style.scale_factor")?;
            let linear_scale = cursor.read_finite_f64("dim_style.linear_scale")?;
            let tick_size = cursor.read_finite_f64("dim_style.tick_size")?;
            let center_mark_size = cursor.read_finite_f64("dim_style.center_mark_size")?;
            let dim_line_increment = cursor.read_finite_f64("dim_style.dim_line_increment")?;
            let rounding = cursor.read_finite_f64("dim_style.rounding")?;
            let dim_line_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
            let ext_line_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
            let text_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
            let dim_line_weight = cursor.read_i16()?;
            let ext_line_weight = cursor.read_i16()?;
            let linear_precision = cursor.read_u8()?;
            let angular_precision = cursor.read_u8()?;
            let linear_unit_format = cursor.read_u8()?;
            let angular_unit_format = cursor.read_u8()?;
            let zero_suppression = cursor.read_u8()?;
            let angular_zero_suppression = cursor.read_u8()?;
            let decimal_separator = cursor.read_u8()?;
            let text_vertical_pos = cursor.read_u8()?;
            let text_horizontal_pos = cursor.read_u8()?;
            let text_alignment_flags = cursor.read_u8()?;
            let suppress_flags = cursor.read_u8()?;
            let post_fix = StringId(cursor.read_u32()?);
            let alt_units_enabled = cursor.read_bool("dim_style.alt_units_enabled")?;
            let alt_scale = cursor.read_finite_f64("dim_style.alt_scale")?;
            let alt_precision = cursor.read_u8()?;
            let alt_post_fix = StringId(cursor.read_u32()?);
            dim_styles.push(DimStyle {
                id,
                name,
                text_style_id,
                dim_linetype_id,
                ext1_linetype_id,
                ext2_linetype_id,
                arrow_block_1,
                arrow_block_2,
                leader_arrow_block,
                text_height,
                arrow_size,
                ext_line_offset,
                ext_line_extend,
                text_gap,
                scale_factor,
                linear_scale,
                tick_size,
                center_mark_size,
                dim_line_increment,
                rounding,
                dim_line_color,
                ext_line_color,
                text_color,
                dim_line_weight,
                ext_line_weight,
                linear_precision,
                angular_precision,
                linear_unit_format,
                angular_unit_format,
                zero_suppression,
                angular_zero_suppression,
                decimal_separator,
                text_vertical_pos,
                text_horizontal_pos,
                text_alignment_flags,
                suppress_flags,
                post_fix,
                alt_units_enabled,
                alt_scale,
                alt_precision,
                alt_post_fix,
            });
        }

        // 2. MLeaderStyles
        let mleader_count =
            read_bounded_count(&mut cursor, "mleader_styles", MAX_TABLE_ENTRIES, budget)?;
        let mut mleader_styles = try_vec_with_capacity::<MLeaderStyle>(mleader_count)?;
        for _ in 0..mleader_count {
            let id = MLeaderStyleId(cursor.read_u32()?);
            let name = StringId(cursor.read_u32()?);
            let text_style_id = TextStyleId(cursor.read_u32()?);
            let arrow_block_id = cursor.read_opt_u32()?.map(BlockId);
            let content_block_id = cursor.read_opt_u32()?.map(BlockId);
            let leader_linetype_id = cursor.read_opt_u32()?.map(LinetypeId);
            let leader_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
            let text_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
            let leader_lineweight = cursor.read_i16()?;
            let leader_type = cursor.read_u8()?;
            let content_type = cursor.read_u8()?;
            let arrow_size = cursor.read_finite_f64("mleader_style.arrow_size")?;
            let text_height = cursor.read_finite_f64("mleader_style.text_height")?;
            let dogleg_length = cursor.read_finite_f64("mleader_style.dogleg_length")?;
            let landing_gap = cursor.read_finite_f64("mleader_style.landing_gap")?;
            let enable_landing = cursor.read_bool("mleader_style.enable_landing")?;
            let enable_dogleg = cursor.read_bool("mleader_style.enable_dogleg")?;
            let scale = cursor.read_finite_f64("mleader_style.scale")?;
            mleader_styles.push(MLeaderStyle {
                id,
                name,
                text_style_id,
                arrow_block_id,
                content_block_id,
                leader_linetype_id,
                leader_color,
                text_color,
                leader_lineweight,
                leader_type,
                content_type,
                arrow_size,
                text_height,
                dogleg_length,
                landing_gap,
                enable_landing,
                enable_dogleg,
                scale,
            });
        }

        // 3. TableStyles
        let table_count =
            read_bounded_count(&mut cursor, "table_styles", MAX_TABLE_ENTRIES, budget)?;
        let mut table_styles = try_vec_with_capacity::<TableStyle>(table_count)?;
        for _ in 0..table_count {
            let id = TableStyleId(cursor.read_u32()?);
            let name = StringId(cursor.read_u32()?);
            let text_style_id = TextStyleId(cursor.read_u32()?);
            let flow_direction = cursor.read_u8()?;
            let horizontal_cell_margin =
                cursor.read_finite_f64("table_style.horizontal_cell_margin")?;
            let vertical_cell_margin =
                cursor.read_finite_f64("table_style.vertical_cell_margin")?;
            let title_suppressed = cursor.read_bool("table_style.title_suppressed")?;
            let header_suppressed = cursor.read_bool("table_style.header_suppressed")?;
            let title_text_height = cursor.read_finite_f64("table_style.title_text_height")?;
            let header_text_height = cursor.read_finite_f64("table_style.header_text_height")?;
            let data_text_height = cursor.read_finite_f64("table_style.data_text_height")?;
            let grid_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
            let text_color = Color::from_bytes(cursor.read_exact::<4>()?)?;
            let fill_color = cursor.read_opt_color()?;
            table_styles.push(TableStyle {
                id,
                name,
                text_style_id,
                flow_direction,
                horizontal_cell_margin,
                vertical_cell_margin,
                title_suppressed,
                header_suppressed,
                title_text_height,
                header_text_height,
                data_text_height,
                grid_color,
                text_color,
                fill_color,
            });
        }

        if cursor.remaining() != 0 {
            return Err(Error::InvalidData(
                "unexpected trailing bytes in ExtendedTables chunk",
            ));
        }

        let ext = Self {
            dim_styles,
            mleader_styles,
            table_styles,
        };
        ext.validate()?;
        Ok(ext)
    }
}

fn write_opt_u32(out: &mut Vec<u8>, value: Option<u32>) {
    match value {
        None => out.push(0),
        Some(v) => {
            out.push(1);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
}

fn write_opt_color(out: &mut Vec<u8>, value: Option<Color>) {
    match value {
        None => out.push(0),
        Some(c) => {
            out.push(1);
            out.extend_from_slice(&c.to_bytes());
        }
    }
}

pub(crate) fn validate_finite_f64(value: f64, label: &'static str) -> Result<f64> {
    if !value.is_finite() {
        return Err(Error::InvalidData(label));
    }
    Ok(value)
}

pub(crate) fn validate_finite_point2(point: [f64; 2], label: &'static str) -> Result<[f64; 2]> {
    validate_finite_f64(point[0], label)?;
    validate_finite_f64(point[1], label)?;
    Ok(point)
}

pub(crate) fn validate_finite_point3(point: [f64; 3], label: &'static str) -> Result<[f64; 3]> {
    validate_finite_f64(point[0], label)?;
    validate_finite_f64(point[1], label)?;
    validate_finite_f64(point[2], label)?;
    Ok(point)
}

fn write_len_u32(out: &mut Vec<u8>, len: usize) -> Result<()> {
    let val = u32::try_from(len).map_err(|_| Error::InvalidData("table length exceeds u32"))?;
    out.extend_from_slice(&val.to_le_bytes());
    Ok(())
}

fn read_bounded_count(
    cursor: &mut TableCursor<'_>,
    resource: &'static str,
    max: usize,
    budget: &mut WorkBudget,
) -> Result<usize> {
    let count = try_u64_to_usize(u64::from(cursor.read_u32()?))?;
    if count > max {
        return Err(Error::BudgetExceeded {
            resource,
            limit: max as u64,
            requested: count as u64,
        });
    }
    budget.pay(count as u64)?;
    Ok(count)
}

struct TableCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> TableCursor<'a> {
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

    fn read_bool(&mut self, label: &'static str) -> Result<bool> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::InvalidData(label)),
        }
    }

    fn read_opt_u32(&mut self) -> Result<Option<u32>> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(self.read_u32()?)),
            _ => Err(Error::InvalidData("invalid Option<u32> presence tag")),
        }
    }

    fn read_opt_color(&mut self) -> Result<Option<Color>> {
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(Color::from_bytes(self.read_exact::<4>()?)?)),
            _ => Err(Error::InvalidData("invalid Option<Color> presence tag")),
        }
    }

    fn read_finite_f64(&mut self, label: &'static str) -> Result<f64> {
        let val = f64::from_le_bytes(self.read_exact::<8>()?);
        validate_finite_f64(val, label)
    }

    fn read_finite_point3(&mut self, label: &'static str) -> Result<[f64; 3]> {
        let x = self.read_finite_f64(label)?;
        let y = self.read_finite_f64(label)?;
        let z = self.read_finite_f64(label)?;
        Ok([x, y, z])
    }
}
