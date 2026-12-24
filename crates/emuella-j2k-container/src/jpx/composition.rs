//! The Composition box: how large the picture is that the compositing layers
//! make together, and the instructions that place and time them (M.11.10, pages
//! 208 to 212).

use super::boxes_in_file::{CROSS_REFERENCE, Item, Reader};
use super::{COMPOSITION_OPTIONS, FREE, INSTRUCTION_SET, JpxRule, PLACED, Result};
use alloc::borrow::Cow;
use alloc::vec::Vec;

/// Bits of the Ityp field, each for the parameters that every instruction of
/// the box then has (Table M.38, page 210).
pub(super) const OFFSET: u16 = 1;
pub(super) const SIZE: u16 = 1 << 1;
pub(super) const TIMING: u16 = 1 << 3;
pub(super) const CROP: u16 = 1 << 5;
pub(super) const ROTATION: u16 = 1 << 6;
const KNOWN: u16 = OFFSET | SIZE | TIMING | CROP | ROTATION;
/// Each group of parameters with its length in bytes, in the order of an
/// instruction (Figure M.27, page 210).
const PARAMETERS: [(u16, usize); 5] = [
    (OFFSET, 8),
    (SIZE, 8),
    (TIMING, 8),
    (CROP, 16),
    (ROTATION, 4),
];

/// The greatest LIFE and NEXT-USE. For LIFE it is a pause.
pub(super) const MAXIMUM: u32 = u32::MAX >> 1;

/// The instructions have parameters of a length that nothing says.
const RESERVED_PARAMETERS: &str = "an inst box has instruction parameters that are reserved";
const RESERVED_ROTATION: &str = "an instruction of an inst box has a reserved rotation, or a flip \
                                 of an orientation that it does not specify";

/// The Composition box (M.11.10, pages 208 to 212).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxComposition<'a> {
    /// The width of the picture that the layers are rendered into.
    pub width: u32,
    /// Its height.
    pub height: u32,
    /// How many times all of the instructions are repeated once they have been
    /// executed, or `None` to repeat them without end.
    pub repeats: Option<u8>,
    /// The Instruction Set boxes, in order. There is one at least.
    pub instruction_sets: Vec<JpxInstructionSet<'a>>,
}

/// An Instruction Set box (M.11.10.2, pages 209 and 210).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxInstructionSet<'a> {
    /// How many times the instructions of this set are repeated once they have
    /// been executed, before those of the next set, or `None` to repeat them
    /// without end.
    pub repeats: Option<u16>,
    /// The milliseconds that [`JpxInstruction::life`] counts: 0 when the
    /// instructions have no life.
    pub tick: u32,
    /// The Ityp field.
    pub(super) kind: u16,
    /// Whole instructions, unless `reserved` says otherwise.
    pub(super) data: Cow<'a, [u8]>,
    /// What is reserved in the set.
    pub(super) reserved: Option<&'static str>,
}

/// What an instruction does with one compositing layer, with the defaults of
/// what it does not say (M.11.10.2.1, pages 210 to 212).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxInstruction {
    /// Where the top left corner goes in the picture: across, and down.
    pub offset: (u32, u32),
    /// The width and height that the layer is scaled to, once it is cropped
    /// and turned. `None` to leave it as large as it is then.
    pub size: Option<(u32, u32)>,
    /// Whether the layer stays in the picture for the instructions after this
    /// one.
    pub persist: bool,
    /// The ticks until the next instruction: 0 to execute both together, and
    /// `None` to wait for the user.
    pub life: Option<u32>,
    /// The instruction that has the same layer again, counted from this one, or
    /// 0 when none has.
    pub next_use: u32,
    /// The part of the layer to use, or `None` for all of it.
    pub crop: Option<JpxCrop>,
    /// How to turn what is cropped.
    pub rotation: JpxRotation,
}

/// A rectangle of a compositing layer, in its samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct JpxCrop {
    /// The distance of its left edge from that of the layer.
    pub x: u32,
    /// The distance of its top edge from that of the layer.
    pub y: u32,
    /// Its width.
    pub width: u32,
    /// Its height.
    pub height: u32,
}

/// The ROT field (Table M.40bis, page 212).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct JpxRotation {
    /// How many quarters of a turn clockwise, 0 to 3.
    pub quarter_turns: u8,
    /// Whether left and right are exchanged after that.
    pub flipped: bool,
}

impl JpxInstructionSet<'_> {
    /// What the set has that the standard reserves, so that its instructions
    /// cannot be executed. With parameters that are reserved, nothing says where
    /// one instruction ends, and the set has none for the methods below. With a
    /// rotation that is reserved, [`Self::instruction`] gives `None` for the
    /// instruction that has it.
    #[must_use]
    pub const fn reserved(&self) -> Option<&'static str> {
        self.reserved
    }

    /// The number of instructions, without repetitions.
    #[must_use]
    pub fn len(&self) -> usize {
        if self.kind & !KNOWN != 0 {
            return 0;
        }
        // A set of no kind has no data.
        self.data.len() / length(self.kind).max(1)
    }

    /// Whether the set has no instructions.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Instruction `index` of the set.
    #[must_use]
    pub fn instruction(&self, index: usize) -> Option<JpxInstruction> {
        let (instruction, rotated) = self.fields(index)?;
        rotated.then_some(instruction)
    }

    /// Instruction `index`, and whether its rotation is one that is defined.
    fn fields(&self, index: usize) -> Option<(JpxInstruction, bool)> {
        if index >= self.len() {
            return None;
        }
        let length = length(self.kind);
        let fields = &self.data[index * length..][..length];
        let mut fields = fields
            .as_chunks::<4>()
            .0
            .iter()
            .map(|field| u32::from_be_bytes(*field));
        let has = |group: u16| self.kind & group != 0;
        let mut pair = |group: u16| match has(group) {
            true => Some((fields.next()?, fields.next()?)),
            false => None,
        };
        let offset = pair(OFFSET).unwrap_or_default();
        let size = pair(SIZE);
        let (timing, next_use) = pair(TIMING).unwrap_or((!MAXIMUM, 0));
        let corner = pair(CROP);
        let area = pair(CROP);
        let rotation = match has(ROTATION) {
            true => rotation(fields.next()?),
            false => Some(JpxRotation::default()),
        };
        let life = timing & MAXIMUM;
        let instruction = JpxInstruction {
            offset,
            size,
            persist: timing & !MAXIMUM != 0,
            life: (life != MAXIMUM).then_some(life),
            next_use,
            crop: corner.zip(area).map(|((x, y), (width, height))| JpxCrop {
                x,
                y,
                width,
                height,
            }),
            rotation: rotation.unwrap_or_default(),
        };
        Some((instruction, rotation.is_some()))
    }

    /// The instructions of the set, without repetitions, up to any that
    /// [`Self::reserved`] is about.
    pub fn instructions(&self) -> impl Iterator<Item = JpxInstruction> + '_ {
        (0..self.len()).map_while(|index| self.instruction(index))
    }
}

/// The bytes of an instruction in a set of the Ityp `kind`.
fn length(kind: u16) -> usize {
    PARAMETERS
        .iter()
        .filter(|(group, _)| kind & group != 0)
        .map(|(_, length)| length)
        .sum()
}

/// What a ROT field says, or `None` for one that is reserved, or that flips
/// without saying how it turns.
fn rotation(field: u32) -> Option<JpxRotation> {
    let flipped = field & 0x10 != 0;
    match field & !0x10 {
        0 if !flipped => Some(JpxRotation::default()),
        turns @ 1..=4 => Some(JpxRotation {
            quarter_turns: turns as u8 - 1,
            flipped,
        }),
        _ => None,
    }
}

/// Read the Composition box `item`, whose boxes are the options and then the
/// instruction sets.
pub(super) fn composition<'a>(
    reader: &mut Reader<'a>,
    item: &Item<'a>,
) -> Result<JpxComposition<'a>> {
    let mut composition = None;
    for child in reader.children(item)? {
        let reference = (child.kind() == CROSS_REFERENCE).then_some(child.record.header_offset);
        if let Some(offset) = reference {
            reader.depart(JpxRule::CrossReferencePlace, offset);
        }
        reader.resolved(&child, |reader, child| {
            // The text has a reader take a box from elsewhere for a header, and
            // not for a composition. What is skipped anyway is no doubt.
            if let (COMPOSITION_OPTIONS | INSTRUCTION_SET, Some(offset)) = (child.kind(), reference)
            {
                reader.doubt(JpxRule::CrossReferencePlace, offset);
            }
            match (child.kind(), &mut composition) {
                (COMPOSITION_OPTIONS, composition @ None) => *composition = Some(options(child)?),
                (COMPOSITION_OPTIONS, _) => {
                    return Err(child.error("a second copt box is in the comp box"));
                }
                (_, None) => {
                    return Err(child.error("the comp box does not begin with a copt box"));
                }
                (INSTRUCTION_SET, Some(composition)) => {
                    composition.instruction_sets.push(instruction_set(child)?);
                }
                (FREE, _) => {}
                (kind, _) if PLACED.contains(&kind) => {
                    return Err(child.misplaced("in the comp box"));
                }
                // M.12 (page 228).
                _ => {}
            }
            Ok(())
        })?;
    }
    composition
        .filter(|composition| !composition.instruction_sets.is_empty())
        .ok_or_else(|| item.error("the comp box does not have a copt box and an inst box"))
}

/// M.11.10.1 (pages 208 and 209).
fn options<'a>(item: &Item<'_>) -> Result<JpxComposition<'a>> {
    if item.len() != 9 {
        return Err(item.error("the length of the copt box is not 9 bytes"));
    }
    let (height, width) = (item.u32(0)?, item.u32(4)?);
    if height == 0 || width == 0 {
        return Err(item.error("the copt box gives the picture no width or no height"));
    }
    let [repeats] = item.field(8)?;
    Ok(JpxComposition {
        width,
        height,
        repeats: (repeats != u8::MAX).then_some(repeats),
        instruction_sets: Vec::new(),
    })
}

/// M.11.10.2 (pages 209 to 212). A set that uses what is reserved is read, and
/// says so.
pub(super) fn instruction_set<'a>(item: &Item<'a>) -> Result<JpxInstructionSet<'a>> {
    let (kind, repeats, tick) = (item.u16(0)?, item.u16(2)?, item.u32(4)?);
    let mut set = JpxInstructionSet {
        repeats: (repeats != u16::MAX).then_some(repeats),
        tick: if kind & TIMING == 0 { 0 } else { tick },
        kind,
        data: item.payload(8)?,
        reserved: None,
    };
    if kind & !KNOWN != 0 {
        set.reserved = Some(RESERVED_PARAMETERS);
        return Ok(set);
    }
    let whole = match length(kind) {
        0 => set.data.is_empty(),
        length => set.data.len().is_multiple_of(length),
    };
    if !whole {
        return Err(item.error("the length of an inst box does not fit its instructions"));
    }
    for index in 0..set.len() {
        let Some((instruction, rotated)) = set.fields(index) else {
            break;
        };
        if instruction.next_use > MAXIMUM {
            return Err(item.error("an instruction of an inst box has a NEXT-USE beyond its range"));
        }
        if !rotated {
            set.reserved = Some(RESERVED_ROTATION);
        }
    }
    Ok(set)
}
