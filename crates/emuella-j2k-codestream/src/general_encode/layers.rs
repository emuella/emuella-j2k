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
    /// The passes of a high-throughput code-block are its cleanup,
    /// significance propagation and magnitude refinement passes: one or all
    /// three, as [`One`](Self::One) gives it.
    Passes(&'a [u8]),
    /// One layer for each number, 1 to 65535 of them. The number is the most
    /// bytes that the codestream may have if it holds that layer and those
    /// before it alone, headers and markers counted, so the numbers never
    /// fall. `u64::MAX` as the last stands for every coding pass, or for the
    /// best frame that fits under a cinema
    /// [`GeneralEncodeProfile`](super::GeneralEncodeProfile).
    ///
    /// The encoder chooses the passes that lower the squared error of the
    /// samples most for their bytes, in fractions of each component's range.
    /// A layer never exceeds its number, and falls short of it where the next
    /// pass does not fit.
    /// [`GeneralEncodeError::LayerTargetTooSmall`] refuses a number that the
    /// headers and markers alone exceed. A cinema profile's limit for a frame
    /// takes the place of a number above it, there too.
    ///
    /// High-throughput code-blocks do not build on their coding passes as
    /// classic ones do. To refine one, a layer codes it anew and more finely,
    /// and what earlier layers hold of it is of no more use, so several layers
    /// take more bytes for the same quality than one. A decoder must take
    /// several HT sets in a code-block to read them, which not all do; with one
    /// layer there is only one set.
    Bytes(&'a [u64]),
    /// As [`Bytes`](Self::Bytes), with each size given in thousandths of a bit
    /// for each sample of every component, rounded down to a whole byte.
    /// Without subsampling, 1000 is one bit a pixel for one component and
    /// three bits for three.
    MillibitsPerSample(&'a [u32]),
    /// One layer for each number, 1 to 65535 of them. The number is the least
    /// peak signal-to-noise ratio, in thousandths of a decibel, that the image
    /// is to have when it is decoded from that layer and those before it
    /// alone, so the numbers never fall. 0 asks for nothing, and `u32::MAX`
    /// for every coding pass.
    ///
    /// The ratio is that of all samples of all components together: -10 times
    /// the decimal logarithm of their mean squared error, each error taken as
    /// a fraction of the largest value of its component's precision. The
    /// encoder does not decode the image. It works the error out from the
    /// coefficients, for a decoder that reconstructs each to the middle of its
    /// interval, so what a decoder gives may be several decibels below the
    /// number, most of all in very smooth images. No bound is proved;
    /// `docs/general-encode.md` has the shortfalls measured.
    ///
    /// The encoder reaches each number with the passes that lower the error
    /// most for their bytes.
    /// [`GeneralEncodeError::LayerTargetTooHigh`] refuses a number that every
    /// pass together does not reach, as quantisation allows. That depends on
    /// the samples, so [`requirements`](super::requirements) does not tell.
    ///
    /// High-throughput code-blocks take several HT sets, as under
    /// [`Bytes`](Self::Bytes).
    PsnrMillidecibels(&'a [u32]),
}

/// The sizes that layers of a target size may reach.
#[derive(Clone, Copy)]
pub(super) enum Targets<'a> {
    Bytes(&'a [u64]),
    MillibitsPerSample(&'a [u32]),
}

impl Targets<'_> {
    /// The most bytes of the codestream up to `layer`, for an image of so many
    /// component samples.
    pub(super) fn bytes(&self, layer: u16, samples: u64) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes[usize::from(layer)],
            Self::MillibitsPerSample(rates) => {
                let millibits = u128::from(samples) * u128::from(rates[usize::from(layer)]);
                u64::try_from(millibits / 8000).unwrap_or(u64::MAX)
            }
        }
    }
}

/// The number of layers that have a number each (SGcod, Table A.14, PDF page
/// 48).
fn count<T: PartialOrd>(numbers: &[T], falling: &'static str) -> Result<u16> {
    let refuse = |message| Err(invalid("quality_layers", message));
    match u16::try_from(numbers.len()) {
        Ok(0) | Err(_) => refuse("there must be 1 to 65535 layers"),
        Ok(_) if !numbers.is_sorted() => refuse(falling),
        Ok(count) => Ok(count),
    }
}

impl<'a> GeneralEncodeLayers<'a> {
    /// The layers to write, if they can be written.
    pub(super) fn checked(&self) -> Result<Layers<'a>> {
        const SMALLER: &str = "a layer's target cannot be below that of the one before";
        Ok(match *self {
            Self::One => Layers::One,
            Self::Passes(passes) => Layers::Passes {
                passes,
                count: count(
                    passes,
                    "a layer cannot hold fewer passes than the one before",
                )?,
            },
            Self::Bytes(bytes) => Layers::Rated {
                count: count(bytes, SMALLER)?,
                targets: Targets::Bytes(bytes),
            },
            Self::MillibitsPerSample(rates) => Layers::Rated {
                count: count(rates, SMALLER)?,
                targets: Targets::MillibitsPerSample(rates),
            },
            Self::PsnrMillidecibels(targets) => Layers::Quality {
                count: count(targets, SMALLER)?,
                targets,
            },
        })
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
    /// The layer that each [`Segment`] names.
    Rated {
        targets: Targets<'a>,
        count: u16,
    },
    /// The same, for targets in thousandths of a decibel.
    Quality {
        targets: &'a [u32],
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

/// How closely Tier-1 has to tell what it coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Detail {
    /// Codeword segments, which no layer divides.
    Segments,
    /// Every coding pass as a [`Segment`] of its own, and at most so many of a
    /// code-block.
    Passes(u8),
    /// The same of all passes, with what it takes to end the block at any.
    Cuts,
    /// The same, with the error that each number of passes leaves.
    CutsAndErrors,
}

impl Detail {
    /// Whether a block may end at any pass once it is coded.
    pub(super) fn has_cuts(self) -> bool {
        matches!(self, Self::Cuts | Self::CutsAndErrors)
    }
}

impl Layers<'_> {
    pub(super) fn count(&self) -> u16 {
        match *self {
            Self::One => 1,
            Self::Passes { count, .. }
            | Self::Rated { count, .. }
            | Self::Quality { count, .. } => count,
            #[cfg(test)]
            Self::Each { count, .. } => count,
        }
    }

    /// What the layers need to know of the coded data. A layer may end within
    /// a codeword segment unless there is only one.
    pub(super) fn detail(&self) -> Detail {
        match *self {
            Self::One => Detail::Segments,
            Self::Passes { passes, .. } => Detail::Passes(passes.last().copied().unwrap_or(0)),
            Self::Rated { .. } => Detail::Cuts,
            Self::Quality { .. } => Detail::CutsAndErrors,
            #[cfg(test)]
            Self::Each { .. } => Detail::Passes(u8::MAX),
        }
    }

    /// How many of `own`, the segments of `block`, the layers up to `layer`
    /// hold.
    fn held(&self, block: &CodedBlock, own: &[Segment], layer: u16) -> usize {
        let most = match *self {
            Self::One => block.passes,
            Self::Passes { passes, .. } => passes[usize::from(layer)],
            Self::Rated { .. } | Self::Quality { .. } => {
                return own.partition_point(|segment| segment.layer <= layer);
            }
            #[cfg(test)]
            Self::Each { passes, .. } => passes(block, layer),
        };
        let mut passes = 0_u8;
        own.iter()
            .take_while(|segment| {
                passes = passes.saturating_add(segment.passes);
                passes <= most
            })
            .count()
    }

    /// The first layer that has a pass of `block`, or the number of layers if
    /// none has.
    pub(super) fn first(&self, block: &CodedBlock, segments: &[Segment]) -> Result<u16> {
        let (mut low, mut high) = (0, self.count());
        let Some(first) = block.own(segments)?.get(..1) else {
            return Ok(high);
        };
        if let Self::Rated { .. } | Self::Quality { .. } = self {
            return Ok(first[0].layer.min(high));
        }
        while low < high {
            let middle = low.midpoint(high);
            if self.held(block, first, middle) == 0 {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low)
    }

    /// The segments of `block`, among `segments`, that the layers before
    /// `layer` hold, and those that it adds.
    fn divide<'s>(
        &self,
        block: &CodedBlock,
        segments: &'s [Segment],
        layer: u16,
    ) -> Result<(&'s [Segment], &'s [Segment])> {
        let own = block.own(segments)?;
        let held = |layer| self.held(block, own, layer);
        let start = layer.checked_sub(1).map_or(0, held);
        let added = own
            .get(start..held(layer))
            .ok_or(GeneralEncodeError::Internal {
                message: "a quality layer holds less than the one before",
            })?;
        Ok((&own[..start], added))
    }

    /// The coding passes that `layer` adds of `block`, whose segments are among
    /// `segments`.
    pub(super) fn added<'s>(
        &self,
        block: &CodedBlock,
        segments: &'s [Segment],
        layer: u16,
    ) -> Result<&'s [Segment]> {
        Ok(self.divide(block, segments, layer)?.1)
    }

    /// Where the bytes of those are, and how many.
    pub(super) fn contribution(
        &self,
        block: &CodedBlock,
        segments: &[Segment],
        layer: u16,
    ) -> Result<Contribution> {
        let (before, added) = self.divide(block, segments, layer)?;
        Ok(Contribution {
            offset: block.offset + bytes(before),
            length: bytes(added),
        })
    }
}

/// How many bytes `segments` have in all.
pub(super) fn bytes(segments: &[Segment]) -> usize {
    segments.iter().map(|segment| segment.length as usize).sum()
}

/// The bytes that one packet holds of one code-block.
#[derive(Debug, Clone, Copy)]
pub(super) struct Contribution {
    /// Where they are in the coded data.
    pub(super) offset: usize,
    pub(super) length: usize,
}

#[cfg(test)]
mod tests;
