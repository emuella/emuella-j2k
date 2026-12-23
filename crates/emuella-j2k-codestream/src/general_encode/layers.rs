//! Quality layers (B.8, PDF page 88): which coding passes of a code-block each
//! layer adds, and where their bytes are.

use super::packet::{CodedBlock, Segment};
use super::{GeneralEncodeError, Result, invalid};

/// The quality layers of a codestream, and what each holds. The layers build
/// on one another: a reader of the first few decodes the image from them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeLayers<'a> {
    /// One layer with every coding pass.
    #[default]
    One,
    /// One layer for each number, 1 to 65535 of them. The number is how many
    /// coding passes, from its first, every code-block has in that layer and
    /// those before it together, so the numbers never fall. A code-block that
    /// has fewer passes ends with its last, and 255 stands for all in any.
    /// Passes past the last number are left out of the codestream, and the
    /// last one kept ends its codeword as the code-block style says.
    ///
    /// Every component must use
    /// [`GeneralEncodeBlockCoder::Classic`](super::GeneralEncodeBlockCoder::Classic).
    Passes(&'a [u8]),
}

impl<'a> GeneralEncodeLayers<'a> {
    /// The layers to write, if they can be written.
    pub(super) fn checked(&self) -> Result<Layers<'a>> {
        match *self {
            Self::One => Ok(Layers::One),
            Self::Passes(passes) => {
                let refuse = |message| Err(invalid("quality_layers", message));
                let count = match u16::try_from(passes.len()) {
                    Ok(count @ 1..) => count,
                    // SGcod, Table A.14 (PDF page 48).
                    _ => return refuse("there must be 1 to 65535 layers"),
                };
                if !passes.is_sorted() {
                    return refuse("a layer cannot hold fewer passes than the one before");
                }
                Ok(Layers::Passes { passes, count })
            }
        }
    }
}

/// Checked quality layers.
#[derive(Clone, Copy)]
pub(super) enum Layers<'a> {
    One,
    Passes {
        passes: &'a [u8],
        count: u16,
    },
    /// The passes that a function of the code-block and the layer gives, never
    /// fewer than in the layer before.
    #[cfg(test)]
    Each {
        passes: fn(&CodedBlock, u16) -> u8,
        count: u16,
    },
}

impl Layers<'_> {
    pub(super) fn count(&self) -> u16 {
        match *self {
            Self::One => 1,
            Self::Passes { count, .. } => count,
            #[cfg(test)]
            Self::Each { count, .. } => count,
        }
    }

    /// The most coding passes that the layers hold of any code-block, if one
    /// may end within a codeword segment, so that every pass needs a length of
    /// its own.
    pub(super) fn most_passes(&self) -> Option<u8> {
        match *self {
            Self::One => None,
            Self::Passes { passes, .. } => passes.last().copied(),
            #[cfg(test)]
            Self::Each { .. } => Some(u8::MAX),
        }
    }

    /// The most passes of `block` that the layers up to `layer` hold.
    fn passes(&self, block: &CodedBlock, layer: u16) -> u8 {
        match *self {
            Self::One => block.passes,
            Self::Passes { passes, .. } => passes[usize::from(layer)],
            #[cfg(test)]
            Self::Each { passes, .. } => passes(block, layer),
        }
    }

    /// The first layer that has a pass of `block`, or the number of layers if
    /// none has.
    pub(super) fn first(&self, block: &CodedBlock, segments: &[Segment]) -> Result<u16> {
        let (mut low, mut high) = (0, self.count());
        let Some(first) = block.own(segments)?.first() else {
            return Ok(high);
        };
        while low < high {
            let middle = low.midpoint(high);
            if self.passes(block, middle) < first.passes {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low)
    }

    /// What `layer` adds of `block`, whose segments are among `segments`.
    pub(super) fn contribution<'s>(
        &self,
        block: &CodedBlock,
        segments: &'s [Segment],
        layer: u16,
    ) -> Result<Contribution<'s>> {
        let own = block.own(segments)?;
        let held = |layer| {
            let most = self.passes(block, layer);
            let mut passes = 0_u8;
            own.iter()
                .take_while(|segment| {
                    passes = passes.saturating_add(segment.passes);
                    passes <= most
                })
                .count()
        };
        let start = layer.checked_sub(1).map_or(0, held);
        let segments = own
            .get(start..held(layer))
            .ok_or(GeneralEncodeError::Internal {
                message: "a quality layer holds less than the one before",
            })?;
        Ok(Contribution {
            segments,
            offset: block.offset + bytes(&own[..start]),
            length: bytes(segments),
        })
    }
}

fn bytes(segments: &[Segment]) -> usize {
    segments.iter().map(|segment| segment.length as usize).sum()
}

/// What one packet holds of one code-block.
#[derive(Debug, Clone, Copy)]
pub(super) struct Contribution<'a> {
    /// The coding passes, none if the packet leaves the block out.
    pub(super) segments: &'a [Segment],
    /// Where their bytes are in the coded data.
    pub(super) offset: usize,
    pub(super) length: usize,
}

#[cfg(test)]
mod tests;
