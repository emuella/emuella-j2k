//! Constructors of the types that a description of a file is made of. The
//! reader of the file and its writer share the types.

use super::composition::{CROP, MAXIMUM, OFFSET, ROTATION, SIZE, TIMING};
use super::{
    JpxChannelDefinition, JpxChannelFormat, JpxColorMethod, JpxColorSpecification,
    JpxCompositingGroup, JpxComposition, JpxCrop, JpxImageHeader, JpxInstruction,
    JpxInstructionSet, JpxLayerExtension, JpxLayerHeader, JpxMetadata, JpxMetadataBox,
    JpxMetadataPlace, JpxPalette, JpxPixelFormat, JpxRegisteredCodestream, JpxRegistration,
    JpxRequirement, JpxRequirements, JpxRotation, JpxSampleFormat, JpxVendorRequirement, headers,
};
use alloc::borrow::Cow;
use alloc::vec::Vec;

impl JpxSampleFormat {
    /// Samples of 1 to 38 bits.
    #[must_use]
    pub const fn new(bits_per_sample: u8, signed: bool) -> Self {
        Self {
            bits_per_sample,
            signed,
        }
    }
}

impl JpxImageHeader {
    /// The header of a JPEG 2000 codestream whose components are all of
    /// `sample_format`, or of different ones when it is `None`. The colourspace
    /// is known, and the image has no intellectual property rights.
    #[must_use]
    pub const fn new(
        width: u32,
        height: u32,
        components: u16,
        sample_format: Option<JpxSampleFormat>,
    ) -> Self {
        Self {
            width,
            height,
            components,
            sample_format,
            compression_type: headers::JPEG_2000,
            unknown_color_space: false,
            intellectual_property: false,
        }
    }

    /// Say whether the colourspace is unknown.
    #[must_use]
    pub const fn with_unknown_color_space(mut self, unknown: bool) -> Self {
        self.unknown_color_space = unknown;
        self
    }

    /// Say whether a box states intellectual property rights in the image.
    #[must_use]
    pub const fn with_intellectual_property(mut self, stated: bool) -> Self {
        self.intellectual_property = stated;
        self
    }
}

impl<'a> JpxPalette<'a> {
    /// A palette of `entries` rows, with the values as [`Self::values`] has
    /// them.
    #[must_use]
    pub fn new(
        entries: u16,
        columns: Vec<JpxSampleFormat>,
        values: impl Into<Cow<'a, [u8]>>,
    ) -> Self {
        Self {
            entries,
            columns,
            values: values.into(),
        }
    }
}

impl<'a> JpxColorSpecification<'a> {
    /// Colour by `method`, of precedence 0 and with an exact approximation.
    #[must_use]
    pub const fn new(method: JpxColorMethod<'a>) -> Self {
        Self {
            method,
            precedence: 0,
            approximation: 1,
        }
    }

    /// Colour in the enumerated colourspace `space`, with its defaults.
    #[must_use]
    pub const fn enumerated(space: u32) -> Self {
        Self::new(JpxColorMethod::Enumerated {
            space,
            parameters: Cow::Borrowed(&[]),
        })
    }

    /// Set the precedence among the specifications of one layer, of which a
    /// reader is to prefer the greatest.
    #[must_use]
    pub const fn with_precedence(mut self, precedence: i8) -> Self {
        self.precedence = precedence;
        self
    }

    /// Set how near the specification is to the colour: 1 for exact, 2 for
    /// exact but for the limits of the method, 3 for approximate and 4 for
    /// poor (Table M.23, page 195).
    #[must_use]
    pub const fn with_approximation(mut self, approximation: u8) -> Self {
        self.approximation = approximation;
        self
    }
}

impl JpxChannelDefinition {
    /// What channel `channel` is, by the numbers of [`Self::kind`] and
    /// [`Self::association`].
    #[must_use]
    pub const fn new(channel: u16, kind: u16, association: u16) -> Self {
        Self {
            channel,
            kind,
            association,
        }
    }
}

impl JpxRegistration {
    /// Codestreams on a grid of `grid` fractional points, across and down, in a
    /// step.
    #[must_use]
    pub const fn new(grid: (u16, u16), codestreams: Vec<JpxRegisteredCodestream>) -> Self {
        Self { grid, codestreams }
    }
}

impl JpxRegisteredCodestream {
    /// Codestream `codestream`, a step of whose reference grid is of
    /// `resolution` fractional points, and which begins `offset` of them from
    /// the origin of the layer.
    #[must_use]
    pub const fn new(codestream: u16, resolution: (u8, u8), offset: (u8, u8)) -> Self {
        Self {
            codestream,
            resolution,
            offset,
        }
    }
}

impl JpxPixelFormat {
    /// The samples of channel `channel` stand for `format`.
    #[must_use]
    pub const fn new(channel: u16, format: JpxChannelFormat) -> Self {
        Self { channel, format }
    }
}

impl JpxCrop {
    /// The part of a layer whose first point is (`x`, `y`).
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

impl JpxRotation {
    /// `quarter_turns` clockwise, from 0 to 3, and then an exchange of left and
    /// right if `flipped`.
    #[must_use]
    pub const fn new(quarter_turns: u8, flipped: bool) -> Self {
        Self {
            quarter_turns,
            flipped,
        }
    }
}

impl Default for JpxInstruction {
    /// Draw the whole layer at the origin, in its own size, to stay, with the
    /// layer not used again and no life.
    fn default() -> Self {
        Self {
            offset: (0, 0),
            size: None,
            persist: true,
            life: Some(0),
            next_use: 0,
            crop: None,
            rotation: JpxRotation::default(),
        }
    }
}

impl JpxInstruction {
    /// Draw at `offset`, across and down.
    #[must_use]
    pub const fn with_offset(mut self, offset: (u32, u32)) -> Self {
        self.offset = offset;
        self
    }

    /// Scale to `size`, across and down.
    #[must_use]
    pub const fn with_size(mut self, size: (u32, u32)) -> Self {
        self.size = Some(size);
        self
    }

    /// Set [`Self::persist`].
    #[must_use]
    pub const fn with_persist(mut self, persist: bool) -> Self {
        self.persist = persist;
        self
    }

    /// Set [`Self::life`].
    #[must_use]
    pub const fn with_life(mut self, life: Option<u32>) -> Self {
        self.life = life;
        self
    }

    /// Set [`Self::next_use`].
    #[must_use]
    pub const fn with_next_use(mut self, next_use: u32) -> Self {
        self.next_use = next_use;
        self
    }

    /// Draw only `crop` of the layer.
    #[must_use]
    pub const fn with_crop(mut self, crop: JpxCrop) -> Self {
        self.crop = Some(crop);
        self
    }

    /// Set [`Self::rotation`].
    #[must_use]
    pub const fn with_rotation(mut self, rotation: JpxRotation) -> Self {
        self.rotation = rotation;
        self
    }
}

impl JpxInstructionSet<'_> {
    /// A set of `instructions` that is executed once, with a tick of a
    /// millisecond when an instruction has any timing, or `None` when no
    /// Instruction Set box can have them (M.11.10.2, pages 209 to 212): there
    /// must be an instruction, all or none must have a size, and all or none a
    /// crop. No life or `next_use` is beyond 31 bits, and a life of `2^31 - 1`
    /// is written as `None`. No size or crop is empty, and there are at most 3
    /// quarter turns.
    ///
    /// The box gets only the fields that an instruction needs.
    #[must_use]
    pub fn new(instructions: &[JpxInstruction]) -> Option<Self> {
        let first = instructions.first()?;
        let default = JpxInstruction::default();
        let any = |test: fn(&JpxInstruction, &JpxInstruction) -> bool| {
            instructions.iter().any(|one| test(one, &default))
        };
        let mut kind = 0;
        for (group, there) in [
            (OFFSET, any(|one, default| one.offset != default.offset)),
            (SIZE, first.size.is_some()),
            (
                TIMING,
                any(|one, default| {
                    (one.persist, one.life, one.next_use)
                        != (default.persist, default.life, default.next_use)
                }),
            ),
            (CROP, first.crop.is_some()),
            (
                ROTATION,
                any(|one, default| one.rotation != default.rotation),
            ),
        ] {
            if there {
                kind |= group;
            }
        }
        // Without a field there would be no saying how many there are.
        if kind == 0 {
            kind = OFFSET;
        }
        let empty = |(width, height): (u32, u32)| width == 0 || height == 0;
        let mut data = Vec::new();
        for one in instructions {
            let crop = one.crop.map(|crop| (crop.width, crop.height));
            if one.size.is_some() != first.size.is_some()
                || crop.is_some() != first.crop.is_some()
                || one.size.into_iter().chain(crop).any(empty)
                || one.life.is_some_and(|life| life >= MAXIMUM)
                || one.next_use > MAXIMUM
                || one.rotation.quarter_turns > 3
            {
                return None;
            }
            let mut put = |fields: &[u32]| {
                data.extend(fields.iter().flat_map(|field| field.to_be_bytes()));
            };
            if kind & OFFSET != 0 {
                put(&[one.offset.0, one.offset.1]);
            }
            if let Some(size) = one.size {
                put(&[size.0, size.1]);
            }
            if kind & TIMING != 0 {
                let persist = if one.persist { !MAXIMUM } else { 0 };
                put(&[persist | one.life.unwrap_or(MAXIMUM), one.next_use]);
            }
            if let Some(crop) = one.crop {
                put(&[crop.x, crop.y, crop.width, crop.height]);
            }
            if kind & ROTATION != 0 {
                let flip = if one.rotation.flipped { 0x10 } else { 0 };
                put(&[flip | (u32::from(one.rotation.quarter_turns) + 1)]);
            }
        }
        Some(Self {
            repeats: Some(0),
            tick: u32::from(kind & TIMING != 0),
            kind,
            data: Cow::Owned(data),
            reserved: None,
        })
    }

    /// Set [`Self::repeats`]: at most 65534, or `None` for no end.
    #[must_use]
    pub const fn with_repeats(mut self, repeats: Option<u16>) -> Self {
        self.repeats = repeats;
        self
    }

    /// Set [`Self::tick`]. It must be 0 when no instruction has any timing.
    #[must_use]
    pub const fn with_tick(mut self, tick: u32) -> Self {
        self.tick = tick;
        self
    }
}

impl<'a> JpxComposition<'a> {
    /// A picture of `width` by `height` points that `instruction_sets` make
    /// once.
    #[must_use]
    pub const fn new(
        width: u32,
        height: u32,
        instruction_sets: Vec<JpxInstructionSet<'a>>,
    ) -> Self {
        Self {
            width,
            height,
            repeats: Some(0),
            instruction_sets,
        }
    }

    /// Set [`Self::repeats`]: at most 254, or `None` for no end.
    #[must_use]
    pub const fn with_repeats(mut self, repeats: Option<u8>) -> Self {
        self.repeats = repeats;
        self
    }
}

impl<'a> JpxLayerExtension<'a> {
    /// `codestream_headers` and the headers of `groups`, `repetitions` times.
    /// Each group is its layer headers and its instruction sets. The numbers of
    /// the first codestream and layer are 0 until a file is read.
    #[must_use]
    pub fn new(
        repetitions: u32,
        codestream_headers: Vec<super::JpxCodestreamHeader<'a>>,
        groups: Vec<(Vec<JpxLayerHeader<'a>>, Vec<JpxInstructionSet<'a>>)>,
    ) -> Self {
        let mut layer_headers = Vec::new();
        let groups: Vec<_> = groups
            .into_iter()
            .map(|(headers, instruction_sets)| {
                let first = layer_headers.len();
                layer_headers.extend(headers);
                JpxCompositingGroup {
                    layer_headers: first..layer_headers.len(),
                    instruction_sets,
                }
            })
            .collect();
        let threads = groups
            .iter()
            .filter(|group| !group.instruction_sets.is_empty())
            .count();
        Self {
            repetitions,
            codestream_headers,
            layer_headers,
            groups,
            threads,
            frames: None,
            start: (threads != 0).then_some(0),
            first_codestream: 0,
            first_layer: 0,
        }
    }

    /// Set when the first picture of each thread is to be shown, and how many
    /// pictures each thread adds. Only the last extension of a file can leave
    /// their number out.
    #[must_use]
    pub const fn with_timing(mut self, start: u32, frames: Option<u32>) -> Self {
        self.start = Some(start);
        self.frames = frames;
        self
    }
}

impl JpxRequirements {
    /// The box of `standard` and `vendor` features. A mask has as many bytes as
    /// the greatest needs, of 1, 2, 4 and 8.
    #[must_use]
    pub const fn new(
        fully_understand: u64,
        display: u64,
        standard: Vec<JpxRequirement>,
        vendor: Vec<JpxVendorRequirement>,
    ) -> Self {
        Self {
            fully_understand,
            display,
            standard,
            vendor,
        }
    }
}

impl JpxRequirement {
    /// Feature `feature`, of the subexpressions in `mask`.
    #[must_use]
    pub const fn new(feature: u16, mask: u64) -> Self {
        Self { feature, mask }
    }
}

impl JpxVendorRequirement {
    /// The feature `id` of a vendor, of the subexpressions in `mask`.
    #[must_use]
    pub const fn new(id: [u8; 16], mask: u64) -> Self {
        Self { id, mask }
    }
}

impl<'a> JpxMetadataBox<'a> {
    /// A box of `box_type` at `place`, in no other metadata box.
    #[must_use]
    pub const fn new(
        place: JpxMetadataPlace,
        box_type: [u8; 4],
        contents: JpxMetadata<'a>,
    ) -> Self {
        Self {
            place,
            parent: None,
            box_type,
            contents,
        }
    }

    /// Put the box in the Association or Grouping box at `parent` of the same
    /// list, which must come before this one and be of the same place.
    #[must_use]
    pub const fn with_parent(mut self, parent: usize) -> Self {
        self.parent = Some(parent);
        self
    }
}
