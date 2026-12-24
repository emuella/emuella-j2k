//! The structure of a JPX file: its codestreams, the headers that describe
//! them and the compositing layers, and the metadata.
//!
//! Clauses that name no part are of ISO/IEC 15444-2:2021 (retrieval revision
//! `cfb91bb6371f797e23b4a589faa555746fef4be6`), and those that name Part 1 are
//! of ISO/IEC 15444-1:2024. Pages are PDF pages. `docs/jpx.md` lists every box
//! read, the readings chosen where the text is unclear, and what is refused.
//!
//! [`read_jpx`] walks the boxes once and decodes nothing. A file that breaks
//! one of the rules of [`JpxRule`] is still described, with a list of them.
//! [`read_codestream`] gives the bytes of one codestream, unless a broken rule
//! leaves a picture of the file in doubt.

use crate::{
    BoxRecord, ContainerError, FileTypeBox, FourCc, ResolutionBox, boxes, checked_slice,
    file_metadata::parse_url, parse_file_type, resolution_fields, validate_resolution,
    validate_signature,
};
use alloc::borrow::Cow;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

mod boxes_in_file;
mod build;
mod composition;
mod extensions;
mod headers;
#[cfg(test)]
mod tests;
pub mod write;

use boxes_in_file::{
    CROSS_REFERENCE, FRAGMENT_LIST, Item, Reader, fragment_list, join, name, placed, within,
};

pub use composition::{JpxComposition, JpxCrop, JpxInstruction, JpxInstructionSet, JpxRotation};
pub use extensions::{JpxCompositingGroup, JpxLayerExtension, layer_codestreams};

const BRAND_JPX: FourCc = FourCc::new(*b"jpx ");
/// The brands of the JPX baselines (M.9.2, pages 175 to 177).
const BASELINES: [FourCc; 2] = [FourCc::new(*b"jpxb"), FourCc::new(*b"jhxb")];

const REQUIREMENTS: FourCc = FourCc::new(*b"rreq");
const DATA_REFERENCES: FourCc = FourCc::new(*b"dtbl");
const FRAGMENT_TABLE: FourCc = FourCc::new(*b"ftbl");
const CODESTREAM_HEADER: FourCc = FourCc::new(*b"jpch");
const LAYER_HEADER: FourCc = FourCc::new(*b"jplh");
const COLOR_GROUP: FourCc = FourCc::new(*b"cgrp");
const OPACITY: FourCc = FourCc::new(*b"opct");
const REGISTRATION: FourCc = FourCc::new(*b"creg");
const PIXEL_FORMAT: FourCc = FourCc::new(*b"pxfm");
const COMPOSITION: FourCc = FourCc::new(*b"comp");
const COMPOSITION_OPTIONS: FourCc = FourCc::new(*b"copt");
const INSTRUCTION_SET: FourCc = FourCc::new(*b"inst");
const LAYER_EXTENSIONS: FourCc = FourCc::new(*b"jclx");
const LAYER_EXTENSIONS_INFO: FourCc = FourCc::new(*b"jlxi");
const MULTIPLE_CODESTREAMS: FourCc = FourCc::new(*b"j2cx");
const MULTIPLE_CODESTREAMS_INFO: FourCc = FourCc::new(*b"j2ci");
const MEDIA_DATA: FourCc = FourCc::new(*b"mdat");
const FREE: FourCc = FourCc::new(*b"free");

const ASSOCIATION: FourCc = FourCc::new(*b"asoc");
const GROUP: FourCc = FourCc::new(*b"grp ");
const NUMBER_LIST: FourCc = FourCc::new(*b"nlst");
const LABEL: FourCc = FourCc::new(*b"lbl ");
const BINARY_FILTER: FourCc = FourCc::new(*b"bfil");
/// Metadata boxes whose contents are given as they are: an XML, UUID Info,
/// Intellectual Property, ROI Description, Digital Signature, MPEG-7 Binary or
/// Desired Reproductions box, and a Decomposed XML or XML Header box under
/// either of the types that the text gives it (`docs/jpx.md`).
const PLAIN_METADATA: [FourCc; 11] = [
    boxes::XML,
    boxes::UUID_INFO,
    boxes::INTELLECTUAL_PROPERTY,
    FourCc::new(*b"roid"),
    FourCc::new(*b"chck"),
    FourCc::new(*b"mp7b"),
    FourCc::new(*b"drep"),
    FourCc::new(*b"dxml"),
    FourCc::new(*b"xmld"),
    FourCc::new(*b"hxml"),
    FourCc::new(*b"xmlh"),
];
/// Boxes that only a particular place in the file has, so that anywhere else
/// they are an error and not a box to skip.
const PLACED: [FourCc; 32] = [
    boxes::SIGNATURE,
    boxes::FILE_TYPE,
    boxes::JP2_HEADER,
    boxes::IMAGE_HEADER,
    boxes::BITS_PER_COMPONENT,
    boxes::COLOR_SPECIFICATION,
    boxes::PALETTE,
    boxes::COMPONENT_MAPPING,
    boxes::CHANNEL_DEFINITION,
    boxes::RESOLUTION,
    boxes::CONTIGUOUS_CODESTREAM,
    REQUIREMENTS,
    DATA_REFERENCES,
    FRAGMENT_TABLE,
    FRAGMENT_LIST,
    CROSS_REFERENCE,
    CODESTREAM_HEADER,
    LAYER_HEADER,
    COLOR_GROUP,
    OPACITY,
    REGISTRATION,
    PIXEL_FORMAT,
    COMPOSITION,
    COMPOSITION_OPTIONS,
    INSTRUCTION_SET,
    LAYER_EXTENSIONS,
    LAYER_EXTENSIONS_INFO,
    MULTIPLE_CODESTREAMS,
    MULTIPLE_CODESTREAMS_INFO,
    NUMBER_LIST,
    FourCc::new(*b"gtso"),
    FourCc::new(*b"url "),
];

/// The result of reading a JPX file.
pub type Result<T> = core::result::Result<T, JpxError>;

/// Why a JPX file, or a codestream of one, was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxError {
    /// The file is malformed, or uses what is not read.
    Container(ContainerError),
    /// The file needs more than [`JpxLimits`] admits.
    LimitExceeded {
        /// The field of [`JpxLimits`].
        limit: &'static str,
        /// What the file had reached.
        requested: u64,
        /// The limit's value.
        maximum: u64,
    },
    /// Storage for this many bytes could not be had.
    Allocation(usize),
}

impl From<ContainerError> for JpxError {
    fn from(error: ContainerError) -> Self {
        Self::Container(error)
    }
}

/// What reading a JPX file may take.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxLimits {
    /// The most boxes, those that are referred to counted each time. Defaults
    /// to 65536.
    pub max_boxes: usize,
    /// The most bytes of headers and metadata that are read again because a
    /// box refers to them or because they are defaults, and the most bytes of
    /// a codestream whose fragments have to be joined. Defaults to 256 MiB.
    pub max_bytes: u64,
}

impl JpxLimits {
    /// Returns these limits with `max_boxes` replaced.
    #[must_use]
    pub const fn with_max_boxes(mut self, max_boxes: usize) -> Self {
        self.max_boxes = max_boxes;
        self
    }

    /// Returns these limits with `max_bytes` replaced.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }
}

impl Default for JpxLimits {
    fn default() -> Self {
        Self {
            max_boxes: 65_536,
            max_bytes: 256 << 20,
        }
    }
}

/// A rule of ISO/IEC 15444-2:2021 that a file can break and still be
/// described. [`JpxFile::departures`] lists those that it breaks, and says of
/// each whether it leaves a picture in doubt. `docs/jpx.md` has the reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum JpxRule {
    /// M.8 (page 175): the minor version of a file of the `jpx ` brand is 1.
    MinorVersion,
    /// M.11.1 (page 182): the Reader Requirements box follows the File Type
    /// box immediately.
    RequirementsAfterFileType,
    /// M.11.1 (pages 182 to 185): the Reader Requirements box lists the
    /// features that the file uses. Only features 13 and 14, codestreams in
    /// fragments that are in order and out of order, are looked for.
    FragmentsListed,
    /// M.9.2.5 (page 177): in a file that claims a JPX baseline, the fragments
    /// of the first compositing layer's codestream are in the file in the
    /// order in which its table lists them.
    BaselineFragmentOrder,
    /// M.9.2.7 (page 177): in a file that claims a JPX baseline, the JP2 Header
    /// box is before the first codestream, Fragment Table, Media Data,
    /// Codestream Header and Compositing Layer Header box.
    BaselineHeaderPosition,
    /// M.11.4 (page 188): a Cross-Reference box is in a Codestream Header,
    /// Compositing Layer Header or Association box. This is of one in a Colour
    /// Group or Composition box.
    CrossReferencePlace,
    /// M.11.21 (page 223): in a Compositing Layer Extensions box, nothing is
    /// between the Codestream Header boxes and the last compositing group but
    /// the boxes of the groups. This is of metadata there.
    ExtensionMetadataPlace,
}

impl JpxRule {
    /// The clause that has the rule.
    #[must_use]
    pub const fn clause(self) -> &'static str {
        match self {
            Self::MinorVersion => "M.8",
            Self::RequirementsAfterFileType | Self::FragmentsListed => "M.11.1",
            Self::BaselineFragmentOrder => "M.9.2.5",
            Self::BaselineHeaderPosition => "M.9.2.7",
            Self::CrossReferencePlace => "M.11.4",
            Self::ExtensionMetadataPlace => "M.11.21",
        }
    }
}

impl fmt::Display for JpxRule {
    /// What a file does that breaks the rule.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MinorVersion => "the minor version of the File Type box is not 1",
            Self::RequirementsAfterFileType => {
                "the Reader Requirements box does not follow the File Type box immediately"
            }
            Self::FragmentsListed => {
                "the Reader Requirements box does not list how codestreams are fragmented"
            }
            Self::BaselineFragmentOrder => {
                "the fragments of the first codestream are out of order in a JPX baseline file"
            }
            Self::BaselineHeaderPosition => {
                "the JP2 Header box is too late in the file for a JPX baseline file"
            }
            Self::CrossReferencePlace => {
                "a Cross-Reference box is in a Colour Group or Composition box"
            }
            Self::ExtensionMetadataPlace => {
                "metadata is before or among the groups of a Compositing Layer Extensions box"
            }
        })
    }
}

/// A rule that a file breaks, and where it first does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxDeparture {
    /// The rule.
    pub rule: JpxRule,
    /// The position in the file of the first box that breaks it.
    pub offset: u64,
    /// The position of the first box that breaks it in a way that leaves a
    /// picture in doubt, because the text admits readings that give different
    /// ones. No codestream and no picture of such a file is given. `None` when
    /// every picture is certain in spite of the departure.
    pub doubt: Option<u64>,
}

/// The structure of a JPX file, borrowed from its bytes.
///
/// Codestreams and compositing layers are numbered from 0. The headers of
/// each are as the file has them, and the methods give what applies to one
/// with the defaults of the JP2 Header box (M.5.2.1, page 165).
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct JpxFile<'a> {
    /// The brand of the File Type box.
    pub brand: [u8; 4],
    /// Its minor version.
    pub minor_version: u32,
    /// Its compatibility list, which has `jpx `.
    pub compatible_brands: Vec<[u8; 4]>,
    /// The Reader Requirements box.
    pub requirements: JpxRequirements,
    /// The codestreams, in file order.
    pub codestreams: Vec<JpxCodestream>,
    /// How many of [`Self::codestreams`], the first ones, are at the top level
    /// of the file. The rest are in Multiple Codestream boxes.
    pub top_level_codestreams: usize,
    /// What the JP2 Header box has for codestreams.
    pub default_codestream_header: JpxCodestreamHeader<'a>,
    /// What the JP2 Header box has for compositing layers.
    pub default_layer_header: JpxLayerHeader<'a>,
    /// The Codestream Header boxes at the top level, each for the codestream
    /// of its number. There is none, or one for each codestream that has none
    /// in [`Self::extensions`].
    pub codestream_headers: Vec<JpxCodestreamHeader<'a>>,
    /// The Compositing Layer Header boxes at the top level, each for the layer
    /// of its number. There can be fewer than layers.
    pub layer_headers: Vec<JpxLayerHeader<'a>>,
    /// The number of compositing layers, without those that Compositing Layer
    /// Extensions boxes define.
    pub layers: usize,
    /// Whether a Composition box says how to compose the layers:
    /// [`Self::composition`] has what it says.
    pub has_composition: bool,
    /// The Composition box. Its instructions are for [`Self::layers`]. Those of
    /// [`Self::extensions`] are for others.
    pub composition: Option<JpxComposition<'a>>,
    /// The number of Compositing Layer Extensions boxes.
    pub layer_extensions: usize,
    /// Those boxes, in order. Their layers follow [`Self::layers`], and
    /// [`Self::layer_count`] counts all.
    pub extensions: Vec<JpxLayerExtension<'a>>,
    /// The URLs of the Data Reference box. Reference 1 is the first.
    pub data_references: Vec<&'a str>,
    /// The metadata boxes, each before those inside it.
    pub metadata: Vec<JpxMetadataBox<'a>>,
    /// The layers, those of the extensions included, when there are any.
    all_layers: usize,
    departures: Vec<JpxDeparture>,
    input: Input<'a>,
    max_bytes: u64,
}

/// The bytes of the file, which a description of it does not print.
#[derive(Clone, Copy)]
struct Input<'a>(&'a [u8]);

impl fmt::Debug for Input<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bytes", self.0.len())
    }
}

/// The Reader Requirements box (M.11.1, pages 182 to 185). The features and
/// their masks are as the file has them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxRequirements {
    /// The Fully Understand Aspects mask.
    pub fully_understand: u64,
    /// The Decode Completely mask.
    pub display: u64,
    /// The standard features.
    pub standard: Vec<JpxRequirement>,
    /// The vendor features.
    pub vendor: Vec<JpxVendorRequirement>,
}

/// A standard feature that a file uses (Table M.14, pages 183 to 185).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxRequirement {
    /// The number of the feature.
    pub feature: u16,
    /// Its compatibility mask.
    pub mask: u64,
}

/// A vendor feature that a file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxVendorRequirement {
    /// The UUID of the feature.
    pub id: [u8; 16],
    /// Its compatibility mask.
    pub mask: u64,
}

/// Where a codestream is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxCodestream {
    /// In one Contiguous Codestream box.
    Contiguous {
        /// The position of its first byte in the file.
        offset: u64,
        /// Its length in bytes.
        length: u64,
    },
    /// In the fragments of a Fragment Table box, in this order.
    Fragmented(Vec<JpxFragment>),
}

/// A fragment of a codestream or of a box (M.11.3.1, pages 186 and 187).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxFragment {
    /// The position of its first byte in the file that has it.
    pub offset: u64,
    /// Its length in bytes.
    pub length: u32,
    /// 0 for a fragment in the JPX file itself, which is whole within it.
    /// Otherwise the number of the reference in the Data Reference box.
    pub data_reference: u16,
}

/// The boxes that describe a codestream (M.11.6, pages 190 and 191).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxCodestreamHeader<'a> {
    /// The Image Header box.
    pub image: Option<JpxImageHeader>,
    /// The Bits Per Component box, with one format for each component.
    pub component_formats: Option<Vec<JpxSampleFormat>>,
    /// The Palette box.
    pub palette: Option<JpxPalette<'a>>,
    /// The Component Mapping box, with one source for each channel.
    pub component_mapping: Option<Vec<JpxChannelSource>>,
}

/// The Image Header box (M.11.5.1, pages 188 to 190).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxImageHeader {
    /// Width of the image area.
    pub width: u32,
    /// Height of the image area.
    pub height: u32,
    /// Number of components.
    pub components: u16,
    /// The format of every component, or `None` when they differ.
    pub sample_format: Option<JpxSampleFormat>,
    /// How the codestream is compressed (Table M.19, page 189): 7 is JPEG 2000,
    /// the only one that is decoded.
    pub compression_type: u8,
    /// Whether the file says that it does not know the colourspace.
    pub unknown_color_space: bool,
    /// Whether the file says that it has rights information for the
    /// codestream.
    pub intellectual_property: bool,
}

/// Precision and sign of a component or a palette column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxSampleFormat {
    /// Bits of a sample, from 1 to 38.
    pub bits_per_sample: u8,
    /// Whether samples are signed.
    pub signed: bool,
}

/// The Palette box (ISO/IEC 15444-1:2024, I.5.3.4).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxPalette<'a> {
    /// Entries in each column, from 1 to 1024.
    pub entries: u16,
    /// The columns' formats.
    pub columns: Vec<JpxSampleFormat>,
    /// The values, entry by entry, each big-endian in as few bytes as its
    /// column's precision needs.
    pub values: Cow<'a, [u8]>,
}

/// What a channel is made from (ISO/IEC 15444-1:2024, I.5.3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxChannelSource {
    /// The samples of the component of this number.
    Component(u16),
    /// A column of the palette, which a component selects from.
    Palette {
        /// The component.
        component: u16,
        /// The column.
        column: u8,
    },
}

/// The boxes that describe a compositing layer (M.11.7, pages 191 and 192).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxLayerHeader<'a> {
    /// The Colour Specification boxes: those of the Colour Group box, or those
    /// of the JP2 Header box in its defaults. A box of a method that the
    /// standard does not list is left out, as M.11.7.2 (page 194) asks.
    pub color_specifications: Option<Vec<JpxColorSpecification<'a>>>,
    /// The Channel Definition box.
    pub channel_definitions: Option<Vec<JpxChannelDefinition>>,
    /// The Opacity box, which takes the place of any channel definitions.
    pub opacity: Option<JpxOpacity<'a>>,
    /// The Codestream Registration box.
    pub registration: Option<JpxRegistration>,
    /// The Resolution box.
    pub resolution: Option<ResolutionBox>,
    /// The Pixel Format box.
    pub pixel_formats: Option<Vec<JpxPixelFormat>>,
}

/// One way to interpret the colours of a layer (M.11.7.2, pages 193 to 195).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxColorSpecification<'a> {
    /// The method and what it needs.
    pub method: JpxColorMethod<'a>,
    /// Which specification to prefer: that of the highest precedence.
    pub precedence: i8,
    /// How close the specification is to the colourspace, from 1, exact, to
    /// 4, poor. 0 is unstated, in a file of another brand than `jpx `.
    pub approximation: u8,
}

/// How a [`JpxColorSpecification`] names a colourspace (M.11.7.3, pages 196 to
/// 199).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxColorMethod<'a> {
    /// By number.
    Enumerated {
        /// The number (Table M.25, pages 196 and 197).
        space: u32,
        /// The parameters of CIELab or CIEJab, when it has any but the
        /// defaults, or whatever follows a number that the table does not
        /// list.
        parameters: Cow<'a, [u8]>,
    },
    /// By an ICC profile of the kind that ISO/IEC 15444-1 defines.
    RestrictedIcc(Cow<'a, [u8]>),
    /// By any input ICC profile.
    AnyIcc(Cow<'a, [u8]>),
    /// By a method that a vendor defines.
    Vendor {
        /// The UUID of the method.
        id: [u8; 16],
        /// Its parameters.
        parameters: Cow<'a, [u8]>,
    },
    /// By code points of Rec. ITU-T H.273, as the file has them. Whether that
    /// text lists each value is not checked.
    Parameterized {
        /// ColourPrimaries.
        primaries: u16,
        /// TransferCharacteristics.
        transfer: u16,
        /// MatrixCoefficients.
        matrix: u16,
        /// VideoFullRangeFlag.
        full_range: bool,
    },
}

/// An entry of the Channel Definition box (M.11.7.5, pages 202 and 203).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxChannelDefinition {
    /// The number of the channel in its layer.
    pub channel: u16,
    /// 0 for colour, 1 for opacity, 2 for premultiplied opacity and 65535 for
    /// a channel of no stated kind.
    pub kind: u16,
    /// 0 for the whole image, 65535 for nothing, and otherwise the number of
    /// the colour.
    pub association: u16,
}

/// The Opacity box (M.11.7.6, pages 203 and 204).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxOpacity<'a> {
    /// The last channel is opacity, and the others are the colours in order.
    LastChannel,
    /// The same, with colours that are premultiplied.
    PremultipliedLastChannel,
    /// Samples of one colour are transparent.
    ChromaKey {
        /// The number of channels that the colour has.
        channels: u8,
        /// The value of each, in as many bytes as the channel's precision
        /// needs.
        values: Cow<'a, [u8]>,
    },
}

/// The Codestream Registration box (M.11.7.7, pages 204 to 206).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxRegistration {
    /// Fractional points, across and down, in one step of the layer's grid.
    pub grid: (u16, u16),
    /// The codestreams of the layer.
    pub codestreams: Vec<JpxRegisteredCodestream>,
}

/// A codestream of a compositing layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxRegisteredCodestream {
    /// Its number.
    pub codestream: u16,
    /// Fractional points, across and down, in one step of its reference grid.
    pub resolution: (u8, u8),
    /// Fractional points, across and down, to its first grid point. Less than
    /// those in a step of the layer's grid.
    pub offset: (u8, u8),
}

/// An entry of the Pixel Format box (M.11.7.8, pages 206 and 207).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxPixelFormat {
    /// The channel's number in the Component Mapping box, or that of its
    /// component.
    pub channel: u16,
    /// What its samples stand for.
    pub format: JpxChannelFormat,
}

/// What the bits of a sample stand for (Table M.35bis, page 207).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxChannelFormat {
    /// An integer.
    Integer,
    /// The mantissa of a number whose exponent is in another channel.
    Mantissa,
    /// The exponent of such numbers.
    Exponent,
    /// A fixed-point number.
    FixedPoint {
        /// The bits after the binary point.
        fraction_bits: u16,
    },
    /// A floating-point number.
    FloatingPoint {
        /// The bits of the mantissa.
        mantissa_bits: u16,
    },
}

/// A metadata box.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxMetadataBox<'a> {
    /// What the box, or the box that is around it at last, is in.
    pub place: JpxMetadataPlace,
    /// The box that it is in, when that is an Association or Grouping box, as
    /// a position in [`JpxFile::metadata`].
    pub parent: Option<usize>,
    /// The type of the box.
    pub box_type: [u8; 4],
    /// What it holds.
    pub contents: JpxMetadata<'a>,
}

/// What a metadata box is about when no Number List box says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum JpxMetadataPlace {
    /// At the top level of the file: all of it.
    File,
    /// In the JP2 Header box: all codestreams and layers.
    Jp2Header,
    /// In the Codestream Header box of this number.
    CodestreamHeader(usize),
    /// In the Compositing Layer Header box of this number, or in its Colour
    /// Group box.
    LayerHeader(usize),
    /// In the Fragment Table box of the codestream of this number.
    FragmentTable(usize),
    /// In a Multiple Codestream box.
    MultipleCodestreams,
    /// In the Compositing Layer Extensions box of this number, and in no header
    /// there: once, whatever the box repeats.
    LayerExtension(usize),
    /// In a Codestream Header box of a Compositing Layer Extensions box, and so
    /// of one codestream in each repetition.
    ExtensionCodestreamHeader {
        /// The number of the extension.
        extension: usize,
        /// The number of the header in it.
        header: usize,
    },
    /// In a Compositing Layer Header box of a Compositing Layer Extensions box,
    /// and so of one layer in each repetition.
    ExtensionLayerHeader {
        /// The number of the extension.
        extension: usize,
        /// The number of the header in it.
        header: usize,
    },
}

/// What a [`JpxMetadataBox`] holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxMetadata<'a> {
    /// An Association box (M.11.11, pages 212 to 214): the boxes that have it
    /// as their parent are associated with the first of them.
    Association,
    /// A Grouping box (M.11.25, page 227): the boxes that have it as their
    /// parent are as if they were beside it.
    Group,
    /// A Number List box (M.11.12, page 214).
    NumberList(Vec<JpxEntity>),
    /// A Label box (M.11.13, page 215).
    Label(String),
    /// A box that begins with a UUID: the UUID box of ISO/IEC 15444-1, or the
    /// Binary Filter box (M.11.14, pages 215 and 216).
    Identified {
        /// The UUID.
        id: [u8; 16],
        /// What follows it.
        data: Cow<'a, [u8]>,
    },
    /// The contents of any other metadata box, which are not looked into.
    Contents(Cow<'a, [u8]>),
}

/// What a Number List box stands for (Table M.42, page 214). The number is as
/// the file has it, and need not be one of the file's. In a Compositing Layer
/// Extensions box it follows the repetition: see [`JpxFile::entities`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum JpxEntity {
    /// The rendered result.
    RenderedResult,
    /// The codestream of this number.
    Codestream(u32),
    /// The compositing layer of this number.
    Layer(u32),
}

impl<'a> JpxFile<'a> {
    /// The rules that the file breaks, each once.
    #[must_use]
    pub fn departures(&self) -> &[JpxDeparture] {
        &self.departures
    }

    /// The Codestream Header box of codestream `index`, or an empty one when
    /// only defaults describe it. `None` when there is no such codestream.
    fn own_header(&self, index: usize) -> Option<Option<&JpxCodestreamHeader<'a>>> {
        let own = self.codestream_headers.get(index);
        let own = own.or_else(|| self.extended_codestream(index));
        (index < self.codestreams.len()).then_some(own)
    }

    /// The Image Header box that describes codestream `index`.
    ///
    /// This and the methods after it give `None` as well when there is no such
    /// codestream or layer. The numbers of both include those that Compositing
    /// Layer Extensions boxes give.
    #[must_use]
    pub fn image_header(&self, index: usize) -> Option<&JpxImageHeader> {
        let own = self.own_header(index)?;
        own.and_then(|own| own.image.as_ref())
            .or(self.default_codestream_header.image.as_ref())
    }

    /// The format of `component` of codestream `index`, after any component
    /// and point transformations.
    #[must_use]
    pub fn component_format(&self, index: usize, component: u16) -> Option<JpxSampleFormat> {
        let own = self.own_header(index)?;
        let image = self.image_header(index)?;
        if component >= image.components {
            return None;
        }
        image.sample_format.or_else(|| {
            formats(own, &self.default_codestream_header)?
                .get(usize::from(component))
                .copied()
        })
    }

    /// The Palette box that applies to codestream `index`.
    #[must_use]
    pub fn palette(&self, index: usize) -> Option<&JpxPalette<'a>> {
        let own = self.own_header(index)?;
        own.and_then(|own| own.palette.as_ref())
            .or(self.default_codestream_header.palette.as_ref())
    }

    /// The Component Mapping box that applies to codestream `index`. Without
    /// one, each component is a channel.
    #[must_use]
    pub fn component_mapping(&self, index: usize) -> Option<&[JpxChannelSource]> {
        let own = self.own_header(index)?;
        own.and_then(|own| own.component_mapping.as_deref())
            .or(self.default_codestream_header.component_mapping.as_deref())
    }

    /// The codestreams that make layer `index`, in the order of their channels
    /// (M.5.1.1 and M.5.1.2, page 164). None when there is no such layer, or
    /// when the boxes contradict one another on it: then the layer cannot be
    /// rendered, and that gives the reason.
    #[must_use]
    pub fn layer_codestreams(&self, index: usize) -> Vec<usize> {
        layer_codestreams(self, index).unwrap_or_default()
    }

    /// The Codestream Registration box of layer `index`. Every layer has one,
    /// or none does. The numbers are as they are in the file, and
    /// [`Self::layer_codestreams`] has the codestreams that they stand for,
    /// which differ in a Compositing Layer Extensions box.
    #[must_use]
    pub fn registration(&self, index: usize) -> Option<&JpxRegistration> {
        self.own_layer(index)?.registration.as_ref()
    }

    /// `pick` from the header of layer `index`, or from the defaults.
    fn of_layer<T: ?Sized>(
        &self,
        index: usize,
        pick: impl for<'f> Fn(&'f JpxLayerHeader<'a>) -> Option<&'f T>,
    ) -> Option<&T> {
        if index >= self.layer_count() {
            return None;
        }
        self.own_layer(index)
            .and_then(&pick)
            .or_else(|| pick(&self.default_layer_header))
    }

    /// The colour specifications that apply to layer `index`.
    #[must_use]
    pub fn color_specifications(&self, index: usize) -> &[JpxColorSpecification<'a>] {
        self.of_layer(index, |header| header.color_specifications.as_deref())
            .unwrap_or_default()
    }

    /// The channel definitions that apply to layer `index`: none when it has
    /// an Opacity box.
    #[must_use]
    pub fn channel_definitions(&self, index: usize) -> Option<&[JpxChannelDefinition]> {
        if self.opacity(index).is_some() {
            return None;
        }
        self.of_layer(index, |header| header.channel_definitions.as_deref())
    }

    /// The Opacity box of layer `index`, which has no default.
    #[must_use]
    pub fn opacity(&self, index: usize) -> Option<&JpxOpacity<'a>> {
        self.own_layer(index)?.opacity.as_ref()
    }

    /// The Resolution box that applies to layer `index`.
    #[must_use]
    pub fn resolution(&self, index: usize) -> Option<&ResolutionBox> {
        self.of_layer(index, |header| header.resolution.as_ref())
    }

    /// The Pixel Format box that applies to layer `index`.
    #[must_use]
    pub fn pixel_formats(&self, index: usize) -> Option<&[JpxPixelFormat]> {
        self.of_layer(index, |header| header.pixel_formats.as_deref())
    }
}

/// The Bits Per Component box that goes with the Image Header box in use. The
/// default one is of the default Image Header box, and not of another.
fn formats<'f>(
    own: Option<&'f JpxCodestreamHeader<'_>>,
    default: &'f JpxCodestreamHeader<'_>,
) -> Option<&'f [JpxSampleFormat]> {
    let default = own
        .is_none_or(|own| own.image.is_none())
        .then_some(default.component_formats.as_deref())
        .flatten();
    own.and_then(|own| own.component_formats.as_deref())
        .or(default)
}

/// Read the structure of a JPX file.
///
/// # Errors
/// [`ContainerError::Unsupported`] for a file whose File Type box does not
/// list `jpx `, for a Cross-Reference box to another file, and for superboxes
/// too deep in one another. [`ContainerError::InvalidBox`] or
/// [`ContainerError::TruncatedInput`] for a file that is malformed or cut
/// short, [`JpxError::LimitExceeded`] for one that needs more than `limits`
/// admits, and [`JpxError::Allocation`] for one that the system has no storage
/// for.
pub fn read_jpx<'a>(input: &'a [u8], limits: &JpxLimits) -> Result<JpxFile<'a>> {
    let mut reader = Reader::new(input, limits);
    let boxes = reader.children(&Item::file(input))?;
    let file_type = file_type(input, &boxes)?;
    let requirements = requirements(&mut reader, &boxes)?;
    let mut file = JpxFile {
        brand: file_type.brand.0,
        minor_version: file_type.minor_version,
        compatible_brands: file_type
            .compatible_brands
            .iter()
            .map(|brand| brand.0)
            .collect(),
        requirements,
        codestreams: Vec::new(),
        top_level_codestreams: 0,
        default_codestream_header: JpxCodestreamHeader::default(),
        default_layer_header: JpxLayerHeader::default(),
        codestream_headers: Vec::new(),
        layer_headers: Vec::new(),
        layers: 0,
        has_composition: false,
        composition: None,
        layer_extensions: 0,
        extensions: Vec::new(),
        data_references: Vec::new(),
        metadata: Vec::new(),
        all_layers: 0,
        departures: Vec::new(),
        input: Input(input),
        max_bytes: limits.max_bytes,
    };
    if file_type.brand == BRAND_JPX && file_type.minor_version != 1 {
        reader.depart(JpxRule::MinorVersion, boxes[1].record.header_offset);
    }
    top_level(&mut reader, &mut file, &boxes[2..])?;
    extensions::number(&mut file, &boxes)?;
    check_codestreams(&mut reader, &file, &boxes)?;
    check_layers(&mut file, &boxes)?;
    check_fragments(&mut reader, &file, &boxes);
    file.departures = reader.departures;
    Ok(file)
}

/// The Signature and File Type boxes, which begin every file (Part 1, I.5.1
/// and I.5.2).
fn file_type(input: &[u8], boxes: &[Item<'_>]) -> Result<FileTypeBox> {
    let [signature, file_type, ..] = boxes else {
        return Err(ContainerError::TruncatedInput {
            offset: input.len(),
            needed: 8,
            remaining: 0,
        }
        .into());
    };
    if signature.kind() != boxes::SIGNATURE || file_type.kind() != boxes::FILE_TYPE {
        return Err(signature.error("the file does not begin with a jP box and an ftyp box"));
    }
    validate_signature(input, &signature.record)?;
    let contents = parse_file_type(input, &file_type.record)?;
    if !contents.compatible_brands.contains(&BRAND_JPX) {
        return Err(file_type.unsupported("the ftyp box does not list the jpx brand"));
    }
    Ok(contents)
}

/// The one Reader Requirements box of the file.
fn requirements(reader: &mut Reader<'_>, boxes: &[Item<'_>]) -> Result<JpxRequirements> {
    let mut found = boxes
        .iter()
        .enumerate()
        .filter(|(_, one)| one.kind() == REQUIREMENTS);
    let Some((position, item)) = found.next() else {
        return Err(boxes[1].error("no rreq box follows the ftyp box"));
    };
    if let Some((_, second)) = found.next() {
        return Err(second.error("the file has a second rreq box"));
    }
    if position != 2 {
        reader.depart(
            JpxRule::RequirementsAfterFileType,
            item.record.header_offset,
        );
    }
    headers::requirements(item)
}

/// Read the boxes after the File Type box.
fn top_level<'a>(
    reader: &mut Reader<'a>,
    file: &mut JpxFile<'a>,
    items: &[Item<'a>],
) -> Result<()> {
    let mut header = false;
    let mut references = false;
    let mut nested = false;
    for item in items {
        match item.kind() {
            REQUIREMENTS | MEDIA_DATA | FREE => {}
            boxes::JP2_HEADER | DATA_REFERENCES | COMPOSITION => {
                let seen = match item.kind() {
                    boxes::JP2_HEADER => &mut header,
                    DATA_REFERENCES => &mut references,
                    _ => &mut file.has_composition,
                };
                if core::mem::replace(seen, true) {
                    return Err(
                        item.error(format!("the file has a second {} box", name(item.kind())))
                    );
                }
                match item.kind() {
                    boxes::JP2_HEADER => jp2_header(reader, file, item)?,
                    DATA_REFERENCES => file.data_references = data_references(reader, item)?,
                    _ => file.composition = Some(composition::composition(reader, item)?),
                }
            }
            CODESTREAM_HEADER | LAYER_HEADER if file.layer_extensions != 0 => {
                return Err(item.misplaced("after a jclx box"));
            }
            CODESTREAM_HEADER => {
                let place = JpxMetadataPlace::CodestreamHeader(file.codestream_headers.len());
                let own = codestream_header(reader, file, item, place)?;
                file.codestream_headers.push(own);
            }
            LAYER_HEADER => {
                let place = JpxMetadataPlace::LayerHeader(file.layer_headers.len());
                let own = layer_header(reader, file, item, place)?;
                file.layer_headers.push(own);
            }
            // M.11.21 (page 222).
            LAYER_EXTENSIONS
                if !file.has_composition
                    || file.codestream_headers.is_empty()
                    || file.layer_headers.is_empty() =>
            {
                return Err(item.misplaced("before the comp box, a jpch box and a jplh box"));
            }
            LAYER_EXTENSIONS => {
                file.layer_extensions += 1;
                extensions::extension(reader, file, item)?;
            }
            boxes::CONTIGUOUS_CODESTREAM | FRAGMENT_TABLE => {
                if nested {
                    return Err(item.misplaced("after a j2cx box"));
                }
                codestream(reader, file, item)?;
                file.top_level_codestreams += 1;
            }
            MULTIPLE_CODESTREAMS => {
                nested = true;
                multiple_codestreams(reader, file, item, 0)?;
            }
            _ => metadata(
                reader,
                &mut file.metadata,
                item,
                JpxMetadataPlace::File,
                None,
                0,
            )?,
        }
    }
    Ok(())
}

/// A Contiguous Codestream or Fragment Table box.
fn codestream<'a>(reader: &mut Reader<'a>, file: &mut JpxFile<'a>, item: &Item<'a>) -> Result<()> {
    let one = if item.kind() == FRAGMENT_TABLE {
        JpxCodestream::Fragmented(fragment_table(reader, file, item)?)
    } else {
        JpxCodestream::Contiguous {
            offset: item.record.data_offset as u64,
            length: item.len() as u64,
        }
    };
    file.codestreams.push(one);
    Ok(())
}

/// The fragments of a Fragment Table box, which other boxes can be beside
/// (M.11.3 and Figure M.9, page 186).
fn fragment_table<'a>(
    reader: &mut Reader<'a>,
    file: &mut JpxFile<'a>,
    item: &Item<'a>,
) -> Result<Vec<JpxFragment>> {
    let place = JpxMetadataPlace::FragmentTable(file.codestreams.len());
    let mut fragments = None;
    for child in reader.children(item)? {
        if child.kind() == FRAGMENT_LIST {
            let list = fragment_list(reader.input, &child.data, &child.record)?;
            if fragments.replace(list).is_some() {
                return Err(child.error("a second flst box is in one ftbl box"));
            }
        } else {
            metadata(reader, &mut file.metadata, &child, place, None, 0)?;
        }
    }
    fragments.ok_or_else(|| item.error("the ftbl box has no flst box"))
}

/// Read the Resolution box `item` into `slot` (Part 1, I.5.3.7, page 178).
fn resolution<'a>(
    reader: &mut Reader<'a>,
    found: &mut Vec<JpxMetadataBox<'a>>,
    slot: &mut Option<ResolutionBox>,
    item: &Item<'a>,
    place: JpxMetadataPlace,
) -> Result<()> {
    let mut grids = Vec::new();
    for child in reader.children(item)? {
        if !matches!(
            child.kind(),
            boxes::CAPTURE_RESOLUTION | boxes::DEFAULT_DISPLAY_RESOLUTION
        ) {
            metadata(reader, found, &child, place, None, 0)?;
            continue;
        }
        let fields = child
            .field::<10>(0)
            .ok()
            .filter(|_| child.len() == 10)
            .ok_or_else(|| child.error("the length of a resc or resd box is not 10 bytes"))?;
        grids.extend_from_slice(&18_u32.to_be_bytes());
        grids.extend_from_slice(&child.kind().0);
        grids.extend_from_slice(&fields);
        // No more than the two that there can be, and one to refuse.
        if grids.len() > 2 * 18 {
            break;
        }
    }
    // The two boxes alone, as the reader of JP2 files wants them.
    let record = BoxRecord {
        box_type: item.kind(),
        header_offset: 0,
        data_offset: 0,
        data_len: grids.len(),
        total_len: grids.len(),
    };
    let grids = validate_resolution(&grids, &record)
        .and_then(|()| resolution_fields(&grids, &record))
        .map_err(|error| placed(error, item.record.header_offset))?;
    headers::once(slot, item, grids)
}

/// A Multiple Codestream box (M.11.23 and M.11.24, pages 225 to 227).
fn multiple_codestreams<'a>(
    reader: &mut Reader<'a>,
    file: &mut JpxFile<'a>,
    item: &Item<'a>,
    depth: usize,
) -> Result<()> {
    let depth = reader.descend(item, depth)?;
    let children = reader.children(item)?;
    let Some((info, children)) = children
        .split_first()
        .filter(|(info, _)| info.kind() == MULTIPLE_CODESTREAMS_INFO && info.len() == 8)
    else {
        return Err(item.error("a j2cx box does not begin with a j2ci box of 8 bytes"));
    };
    let before = file.codestreams.len();
    let mut data = false;
    for child in children {
        match child.kind() {
            MEDIA_DATA | FREE => data = true,
            boxes::CONTIGUOUS_CODESTREAM | FRAGMENT_TABLE | MULTIPLE_CODESTREAMS if data => {
                return Err(child.misplaced("after an mdat or free box in a j2cx box"));
            }
            boxes::CONTIGUOUS_CODESTREAM | FRAGMENT_TABLE => codestream(reader, file, child)?,
            MULTIPLE_CODESTREAMS => multiple_codestreams(reader, file, child, depth)?,
            _ => metadata(
                reader,
                &mut file.metadata,
                child,
                JpxMetadataPlace::MultipleCodestreams,
                None,
                0,
            )?,
        }
    }
    if file.codestreams.len() - before != info.u32(0)? as usize {
        return Err(info.error("a j2cx box does not have the codestreams that its j2ci box counts"));
    }
    Ok(())
}

/// The JP2 Header box, whose boxes are defaults (M.11.5, page 188).
fn jp2_header<'a>(reader: &mut Reader<'a>, file: &mut JpxFile<'a>, item: &Item<'a>) -> Result<()> {
    let jpx_brand = file.brand == BRAND_JPX.0;
    for (position, child) in reader.children(item)?.iter().enumerate() {
        if child.kind() == boxes::IMAGE_HEADER && position != 0 {
            return Err(child.error("the ihdr box is not the first of the jp2h box"));
        }
        if child.kind() == boxes::COLOR_SPECIFICATION {
            let colors = &mut file.default_layer_header.color_specifications;
            let one = headers::color_specification(child, jpx_brand)?;
            colors.get_or_insert_default().extend(one);
        } else if child.kind() == boxes::RESOLUTION {
            resolution(
                reader,
                &mut file.metadata,
                &mut file.default_layer_header.resolution,
                child,
                JpxMetadataPlace::Jp2Header,
            )?;
        } else if !headers::codestream_box(&mut file.default_codestream_header, child)?
            && !headers::layer_box(&mut file.default_layer_header, child)?
        {
            metadata(
                reader,
                &mut file.metadata,
                child,
                JpxMetadataPlace::Jp2Header,
                None,
                0,
            )?;
        }
    }
    let colors = &file.default_layer_header.color_specifications;
    if headers::repeated_method(colors.as_deref().unwrap_or_default()) {
        return Err(item.error("the jp2h box has two colr boxes of one method that allows one"));
    }
    Ok(())
}

/// The URLs of the Data Reference box (M.11.2, page 186).
fn data_references<'a>(reader: &mut Reader<'a>, item: &Item<'a>) -> Result<Vec<&'a str>> {
    let count = usize::from(item.u16(0)?);
    let mut references = Vec::new();
    for one in reader.children_after(item, 2)? {
        if one.kind() != boxes::DATA_ENTRY_URL {
            return Err(one.misplaced("in a dtbl box"));
        }
        references.push(parse_url(reader.input, &one.record)?);
    }
    if references.len() != count {
        return Err(item.error("the dtbl box does not have the url boxes that it counts"));
    }
    Ok(references)
}

/// A Codestream Header box (M.11.6, pages 190 and 191).
fn codestream_header<'a>(
    reader: &mut Reader<'a>,
    file: &mut JpxFile<'a>,
    item: &Item<'a>,
    place: JpxMetadataPlace,
) -> Result<JpxCodestreamHeader<'a>> {
    let mut header = JpxCodestreamHeader::default();
    for child in reader.children(item)? {
        reader.resolved(&child, |reader, child| {
            if headers::codestream_box(&mut header, child)? {
                return Ok(());
            }
            metadata(reader, &mut file.metadata, child, place, None, 0)
        })?;
    }
    Ok(header)
}

/// A Compositing Layer Header box (M.11.7, pages 191 and 192).
fn layer_header<'a>(
    reader: &mut Reader<'a>,
    file: &mut JpxFile<'a>,
    item: &Item<'a>,
    place: JpxMetadataPlace,
) -> Result<JpxLayerHeader<'a>> {
    let jpx_brand = file.brand == BRAND_JPX.0;
    let mut header = JpxLayerHeader::default();
    for child in reader.children(item)? {
        reader.resolved(&child, |reader, child| {
            if child.kind() == COLOR_GROUP {
                if header.color_specifications.is_some() {
                    return Err(child.error("a second cgrp box is in one header"));
                }
                let found = &mut file.metadata;
                let colors = color_group(reader, found, child, place, jpx_brand)?;
                header.color_specifications = Some(colors);
                return Ok(());
            }
            if child.kind() == boxes::RESOLUTION {
                let slot = &mut header.resolution;
                return resolution(reader, &mut file.metadata, slot, child, place);
            }
            if headers::layer_box(&mut header, child)?
                || headers::own_layer_box(&mut header, child)?
            {
                return Ok(());
            }
            metadata(reader, &mut file.metadata, child, place, None, 0)
        })?;
    }
    if header.opacity.is_some() && header.channel_definitions.is_some() {
        return Err(item.error("a jplh box has both an opct and a cdef box"));
    }
    Ok(header)
}

/// A Colour Group box (M.11.7.1, pages 192 and 193).
fn color_group<'a>(
    reader: &mut Reader<'a>,
    found: &mut Vec<JpxMetadataBox<'a>>,
    item: &Item<'a>,
    place: JpxMetadataPlace,
    jpx_brand: bool,
) -> Result<Vec<JpxColorSpecification<'a>>> {
    let mut colors = Vec::new();
    for child in reader.children(item)? {
        if child.kind() == CROSS_REFERENCE {
            reader.depart(JpxRule::CrossReferencePlace, child.record.header_offset);
        }
        reader.resolved(&child, |reader, child| {
            if child.kind() == boxes::COLOR_SPECIFICATION {
                colors.extend(headers::color_specification(child, jpx_brand)?);
                return Ok(());
            }
            metadata(reader, found, child, place, None, 0)
        })?;
    }
    if headers::repeated_method(&colors) {
        return Err(item.error("a cgrp box has two colr boxes of one method that allows one"));
    }
    Ok(colors)
}

/// Add the metadata box `item`, and those inside it, to `found`. A box that is
/// not known is skipped (M.12, page 228).
fn metadata<'a>(
    reader: &mut Reader<'a>,
    found: &mut Vec<JpxMetadataBox<'a>>,
    item: &Item<'a>,
    place: JpxMetadataPlace,
    parent: Option<usize>,
    depth: usize,
) -> Result<()> {
    let kind = item.kind();
    let associated = parent.is_some();
    let contents = match kind {
        ASSOCIATION => JpxMetadata::Association,
        GROUP => JpxMetadata::Group,
        NUMBER_LIST if associated => JpxMetadata::NumberList(number_list(item)?),
        LABEL => JpxMetadata::Label(label(item)?),
        BINARY_FILTER | boxes::UUID => JpxMetadata::Identified {
            id: item.field(0)?,
            data: item.payload(16)?,
        },
        kind if PLAIN_METADATA.contains(&kind) => JpxMetadata::Contents(item.payload(0)?),
        kind if PLACED.contains(&kind) => {
            return Err(item.misplaced("where this one is"));
        }
        _ => return Ok(()),
    };
    let position = found.len();
    let superbox = matches!(contents, JpxMetadata::Association | JpxMetadata::Group);
    found.push(JpxMetadataBox {
        place,
        parent,
        box_type: kind.0,
        contents,
    });
    if !superbox {
        return Ok(());
    }
    let depth = reader.descend(item, depth)?;
    let children = reader.children(item)?;
    if kind == ASSOCIATION && children.len() < 2 {
        return Err(item.error("an asoc box has fewer than two boxes"));
    }
    for (index, child) in children.iter().enumerate() {
        reader.resolved(child, |reader, child| {
            if kind == ASSOCIATION && index == 0 && child.kind() == GROUP {
                return Err(child.misplaced("the first of an asoc box"));
            }
            metadata(reader, found, child, place, Some(position), depth)
        })?;
    }
    Ok(())
}

/// M.11.12 (page 214).
fn number_list(item: &Item<'_>) -> Result<Vec<JpxEntity>> {
    let (numbers, rest) = item.contents()?.as_chunks::<4>();
    if numbers.is_empty() || !rest.is_empty() {
        return Err(item.error("the length of an nlst box does not fit its numbers"));
    }
    numbers
        .iter()
        .map(|&[kind, high, middle, low]| {
            let number = u32::from_be_bytes([0, high, middle, low]);
            match (kind, number) {
                (0, 0) => Ok(JpxEntity::RenderedResult),
                (1, number) => Ok(JpxEntity::Codestream(number)),
                (2, number) => Ok(JpxEntity::Layer(number)),
                _ => Err(item.error("an nlst box has a reserved number")),
            }
        })
        .collect()
}

/// M.11.13 (page 215).
fn label(item: &Item<'_>) -> Result<String> {
    core::str::from_utf8(item.contents()?)
        .ok()
        .filter(|text| {
            !text
                .chars()
                .any(|one| one.is_control() || matches!(one, '/' | ';' | '?' | ':' | '#'))
        })
        .map(ToString::to_string)
        .ok_or_else(|| item.error("a lbl box is not UTF-8 text without the characters it excludes"))
}

/// The numbers of codestreams and of their headers agree, and each header
/// with its defaults is complete.
fn check_codestreams(
    reader: &mut Reader<'_>,
    file: &JpxFile<'_>,
    items: &[Item<'_>],
) -> Result<()> {
    if file.top_level_codestreams == 0 {
        return Err(items[1].error("the file has no codestream outside j2cx boxes"));
    }
    let headers = items.iter().filter(|one| one.kind() == CODESTREAM_HEADER);
    // With extensions, they are counted already.
    if let Some(first) = headers.clone().next()
        && file.extensions.is_empty()
        && file.codestream_headers.len() != file.codestreams.len()
    {
        return Err(first.error("the file does not have a jpch box for each codestream"));
    }
    if file.codestream_headers.is_empty() {
        return check_header(reader, file, None, &items[1]);
    }
    for (item, own) in headers.zip(&file.codestream_headers) {
        check_header(reader, file, Some(own), item)?;
    }
    let extensions = items.iter().filter(|one| one.kind() == LAYER_EXTENSIONS);
    for (item, extension) in extensions.zip(&file.extensions) {
        for own in &extension.codestream_headers {
            check_header(reader, file, Some(own), item)?;
        }
    }
    Ok(())
}

/// What describes a codestream with the header `own` is whole and agrees with
/// itself.
fn check_header(
    reader: &mut Reader<'_>,
    file: &JpxFile<'_>,
    own: Option<&JpxCodestreamHeader<'_>>,
    item: &Item<'_>,
) -> Result<()> {
    let own_image = own.and_then(|own| own.image.as_ref());
    let Some(image) = own_image.or(file.default_codestream_header.image.as_ref()) else {
        return Err(item.error("no ihdr box describes a codestream"));
    };
    let default = &file.default_codestream_header;
    let formats = formats(own, default);
    // Components that differ need the box beside the ihdr box (M.11.5.1, page
    // 189), and others can have it (M.11.5.2, page 190).
    let beside = if own_image.is_some() {
        own
    } else {
        Some(default)
    };
    let needed = image.sample_format.is_none();
    if needed && beside.is_none_or(|header| header.component_formats.is_none()) {
        return Err(item.error("an ihdr box of components that differ has no bpcc box beside it"));
    }
    if let Some(formats) = formats {
        reader.charge(formats.len() as u64)?;
        let one = image.sample_format;
        if formats.len() != usize::from(image.components)
            || one.is_some_and(|one| formats.iter().any(|format| *format != one))
        {
            return Err(item.error("a bpcc box does not agree with the ihdr box"));
        }
    }
    let palette = own
        .and_then(|own| own.palette.as_ref())
        .or(default.palette.as_ref());
    let mapping = own
        .and_then(|own| own.component_mapping.as_deref())
        .or(default.component_mapping.as_deref());
    let Some(mapping) = mapping else {
        return match palette {
            Some(_) => Err(item.error("a pclr box has no cmap box")),
            None => Ok(()),
        };
    };
    reader.charge(mapping.len() as u64 * 4)?;
    let columns = palette.map_or(0, |palette| palette.columns.len());
    let fits = |source: &JpxChannelSource| match *source {
        JpxChannelSource::Component(component) => component < image.components,
        JpxChannelSource::Palette { component, column } => {
            component < image.components && usize::from(column) < columns
        }
    };
    if !mapping.iter().all(fits) {
        return Err(item.error("a cmap box uses a component or palette column that is not there"));
    }
    Ok(())
}

/// Number the compositing layers (M.5.1.1, page 164, and M.11.7, page 192).
fn check_layers(file: &mut JpxFile<'_>, items: &[Item<'_>]) -> Result<()> {
    let mut headers = items.iter().filter(|one| one.kind() == LAYER_HEADER);
    let extended = file.extensions.iter().flat_map(|one| &one.layer_headers);
    let all = || file.layer_headers.iter().chain(extended.clone());
    let registered = all().filter(|header| header.registration.is_some()).count();
    if registered == 0 {
        if let Some(extra) = headers.nth(file.top_level_codestreams) {
            return Err(extra.error("there are more jplh boxes than codestreams and no creg box"));
        }
        file.layers = match file.layer_extensions {
            0 => file.codestreams.len(),
            _ => file.layer_headers.len(),
        };
    } else {
        file.layers = file.layer_headers.len();
        for (item, header) in headers.zip(&file.layer_headers) {
            let Some(registration) = &header.registration else {
                return Err(item.error("a jplh box has no creg box where another has one"));
            };
            if registration
                .codestreams
                .iter()
                .any(|one| usize::from(one.codestream) >= file.top_level_codestreams)
            {
                return Err(item.error("a creg box names a codestream that is not there"));
            }
        }
    }
    extensions::check_layers(file, items, registered != 0)?;
    let colored = |header: &JpxLayerHeader<'_>| header.color_specifications.is_some();
    let extended = file.extensions.iter().flat_map(|one| &one.layer_headers);
    let mut all = file.layer_headers.iter().chain(extended);
    if !colored(&file.default_layer_header) && !all.any(colored) {
        return Err(items[1].error("no colr box is in a jp2h or cgrp box"));
    }
    Ok(())
}

/// Whether the fragments are in the file in the order in which they are
/// listed.
fn in_order(fragments: &[JpxFragment]) -> bool {
    fragments
        .windows(2)
        .all(|pair| pair[0].offset.saturating_add(u64::from(pair[0].length)) <= pair[1].offset)
}

/// Note the rules on fragments, and on what a baseline file has first, that
/// the file breaks.
fn check_fragments(reader: &mut Reader<'_>, file: &JpxFile<'_>, items: &[Item<'_>]) {
    let position = |kinds: &[FourCc]| {
        items
            .iter()
            .find(|one| kinds.contains(&one.kind()))
            .map_or(0, |one| one.record.header_offset)
    };
    let lists = |feature: u16| {
        let standard = &file.requirements.standard;
        standard.iter().any(|one| one.feature == feature)
    };
    let (in_order_listed, out_of_order_listed) = (lists(13), lists(14));
    for codestream in &file.codestreams {
        let JpxCodestream::Fragmented(fragments) = codestream else {
            continue;
        };
        if fragments.iter().any(|one| one.data_reference != 0) {
            continue;
        }
        let listed = if in_order(fragments) {
            in_order_listed
        } else {
            out_of_order_listed
        };
        if !listed {
            reader.depart(JpxRule::FragmentsListed, position(&[REQUIREMENTS]));
        }
    }
    if !BASELINES
        .iter()
        .any(|brand| file.compatible_brands.contains(&brand.0))
    {
        return;
    }
    // A baseline's first layer uses the first codestream (M.9.2.2, page 176).
    if let Some(JpxCodestream::Fragmented(fragments)) = file.codestreams.first()
        && (!in_order(fragments) || fragments.iter().any(|one| one.data_reference != 0))
    {
        reader.depart(JpxRule::BaselineFragmentOrder, position(&[FRAGMENT_TABLE]));
    }
    let header = position(&[boxes::JP2_HEADER]);
    let first = position(&[
        boxes::CONTIGUOUS_CODESTREAM,
        FRAGMENT_TABLE,
        MEDIA_DATA,
        CODESTREAM_HEADER,
        LAYER_HEADER,
    ]);
    if header > first {
        reader.depart(JpxRule::BaselineHeaderPosition, header);
    }
}

/// The one place that keeps samples from a file that breaks a rule of
/// [`JpxRule`] in a way that leaves a picture in doubt. What is read as a JPX
/// file gives its codestreams only through [`read_codestream`], which asks here
/// first. A file that is also JP2 or JPH and is read as one does not come here.
///
/// # Errors
/// [`ContainerError::Unsupported`], with the first of [`JpxFile::departures`]
/// that has a [`JpxDeparture::doubt`], when there is any.
pub fn admit_samples(file: &JpxFile<'_>) -> Result<()> {
    let doubt = |one: &JpxDeparture| Some((*one, one.doubt?));
    let Some((departure, offset)) = file.departures.iter().find_map(doubt) else {
        return Ok(());
    };
    Err(ContainerError::Unsupported {
        offset: usize::try_from(offset).ok(),
        box_type: None,
        message: format!(
            "{}, against ISO/IEC 15444-2:2021 {}, which leaves a picture in doubt",
            departure.rule,
            departure.rule.clause()
        ),
    }
    .into())
}

/// The bytes of codestream `index`, borrowed from the file unless they are in
/// fragments that do not follow one another.
///
/// # Errors
/// [`ContainerError::Unsupported`] for a file that breaks a rule in a way that
/// leaves a picture in doubt ([`JpxDeparture::doubt`]), for a codestream with a
/// fragment in another file, and for one that is not of JPEG 2000.
/// [`ContainerError::InvalidBox`] when there is no such codestream, or when it is
/// not one of the size and the number of components that its Image Header box
/// states. The number is not compared for a codestream of Part 2, whose
/// transformations can change it.
/// [`JpxError::LimitExceeded`] when more bytes would have to be joined than the
/// limits of the reading admit, and [`JpxError::Allocation`] when the system has
/// no storage for them.
pub fn read_codestream<'a>(file: &JpxFile<'a>, index: usize) -> Result<Cow<'a, [u8]>> {
    admit_samples(file)?;
    let refused = |message: String| -> JpxError {
        ContainerError::Unsupported {
            offset: None,
            box_type: None,
            message,
        }
        .into()
    };
    let malformed = |message: String| -> JpxError {
        ContainerError::InvalidBox {
            offset: None,
            box_type: None,
            message,
        }
        .into()
    };
    let Some(codestream) = file.codestreams.get(index) else {
        return Err(malformed(format!(
            "there is no codestream {index} among the {} of the file",
            file.codestreams.len()
        )));
    };
    let header = file.image_header(index);
    if let Some(header) = header
        && header.compression_type != headers::JPEG_2000
    {
        return Err(refused(format!(
            "codestream {index} is of compression type {}, and only JPEG 2000, type 7, is decoded",
            header.compression_type
        )));
    }
    let bytes = match codestream {
        JpxCodestream::Contiguous { offset, length } => {
            let fits =
                |value: u64| usize::try_from(value).map_err(|_| ContainerError::SizeOverflow);
            Cow::Borrowed(checked_slice(file.input.0, fits(*offset)?, fits(*length)?)?)
        }
        JpxCodestream::Fragmented(fragments) => {
            if fragments.iter().any(|one| one.data_reference != 0) {
                return Err(refused(format!(
                    "codestream {index} has a fragment in another file"
                )));
            }
            join(file.input.0, fragments, file.max_bytes)?.1
        }
    };
    // Any codestream starts with SOC and SIZ (Part 1, A.5.1).
    let Some(size) = bytes.first_chunk::<42>() else {
        return Err(malformed(format!("codestream {index} has no whole header")));
    };
    let field =
        |at: usize| u32::from_be_bytes([size[at], size[at + 1], size[at + 2], size[at + 3]]);
    if field(0) != 0xff4f_ff51 {
        return Err(malformed(format!(
            "codestream {index} does not begin as one of JPEG 2000 does"
        )));
    }
    let area = |end: usize, start: usize| field(end).checked_sub(field(start));
    let part2 = size[6] & 0x80 != 0;
    if let Some(header) = header
        && (area(8, 16) != Some(header.width)
            || area(12, 20) != Some(header.height)
            || !part2 && size[40..42] != header.components.to_be_bytes())
    {
        return Err(malformed(format!(
            "codestream {index} is not of the size and components that its ihdr box states"
        )));
    }
    Ok(bytes)
}

/// The bytes of each codestream of `indices`, as [`read_codestream`] gives
/// them, with one limit for all of them that have to be joined.
///
/// # Errors
/// Those of [`read_codestream`], and [`JpxError::LimitExceeded`] when more
/// bytes would have to be joined for all of them together than the limits of
/// the reading admit.
pub fn read_codestreams<'a>(file: &JpxFile<'a>, indices: &[usize]) -> Result<Vec<Cow<'a, [u8]>>> {
    let mut joined = 0_u64;
    let mut read = Vec::new();
    for &index in indices {
        let bytes = read_codestream(file, index)?;
        if let Cow::Owned(bytes) = &bytes {
            joined += bytes.len() as u64;
            within("max_bytes", joined, file.max_bytes)?;
        }
        read.push(bytes);
    }
    Ok(read)
}
