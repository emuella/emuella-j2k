//! The 2K and 4K digital cinema profiles of ISO/IEC 15444-1:2024 A.10.1: what
//! Table A.46 (PDF pages 65 to 69) asks of a codestream, and equation A-8 (PDF
//! page 71) for how many bytes a frame may have.
//!
//! A profile never changes a parameter. What breaks a constraint is refused by
//! its name before any work, and a codestream that comes out too large when it
//! is written. Only a layer of a target size bends: the search for its passes
//! keeps to the profile's limits as well as to the target.

use core::ops::{Range, RangeInclusive};

use super::rate::{Choice, Search, own_passes};
use super::{
    Encoder, GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeError,
    GeneralEncodeImage, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodePacketHeaders,
    GeneralEncodeTileParts, GeneralEncodeVolume, Packet, ProgressionOrder, Result, TileGrid,
    check_limit, for_each_precinct, invalid, numbered,
};

/// The components of a frame.
pub(super) const COMPONENTS: usize = 3;
/// The most bits a second in the whole codestream, and in the tile-part that
/// holds a component at up to 2K.
const FRAME_BITS: u64 = 250_000_000;
const COMPONENT_BITS: u64 = 200_000_000;

/// How many frames there are in how many seconds, so that a rate such as
/// 24000 frames in 1001 seconds can be told exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GeneralEncodeFrameRate {
    /// How many frames there are, from 1.
    pub frames: u32,
    /// In how many seconds, from 1.
    pub seconds: u32,
}

impl GeneralEncodeFrameRate {
    /// `frames` in every `seconds`.
    #[must_use]
    pub const fn new(frames: u32, seconds: u32) -> Self {
        Self { frames, seconds }
    }

    /// Equation A-8, rounded down to a whole byte. None where a number is
    /// zero.
    const fn bytes(self, bits_a_second: u64) -> Option<u64> {
        if self.seconds == 0 {
            return None;
        }
        // Under 2^28 times 2^32.
        (bits_a_second * self.seconds as u64).checked_div(self.frames as u64 * 8)
    }
}

/// A profile of ISO/IEC 15444-1 that the codestream declares and keeps.
///
/// A profile changes no other parameter, and one that breaks a constraint of
/// it is refused by name: the caller sets every one. The
/// [general encoding guide](https://github.com/emuella/emuella-j2k/blob/main/docs/general-encode.md)
/// lists what each profile takes.
///
/// ```
/// use emuella_j2k_codestream::ProgressionOrder;
/// use emuella_j2k_codestream::general_encode::{
///     GeneralEncodeComponent, GeneralEncodeFrameRate, GeneralEncodeImage, GeneralEncodeLayers,
///     GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodeProfile, GeneralEncodeTileParts,
///     encode_with_markers,
/// };
///
/// // Three planes of 12-bit samples, two bytes each.
/// let plane = vec![0; 64 * 36 * 2];
/// let components = [GeneralEncodeComponent::new(12, false, &plane, 64 * 2); 3];
/// let image = GeneralEncodeImage::new(64, 36, &components);
///
/// let profile = GeneralEncodeProfile::Cinema2k(GeneralEncodeFrameRate::new(24, 1));
/// let mut precincts = [(8, 8); 33];
/// precincts[0] = (7, 7);
/// let options = GeneralEncodeOptions::default()
///     .with_profile(profile)
///     .with_code_block_exponents(5, 5)
///     .with_precinct_exponents(precincts)
///     .with_progression(ProgressionOrder::Cprl)
///     .with_tile_parts(GeneralEncodeTileParts::ByComponent)
///     .with_component_transform(true);
/// // As good as the profile has room for.
/// let markers = GeneralEncodeMarkers::default()
///     .with_tile_part_lengths(true)
///     .with_quality_layers(GeneralEncodeLayers::Bytes(&[u64::MAX]));
///
/// let codestream = encode_with_markers(&image, &options, &markers)?;
/// assert_eq!(codestream[6..8], [0, 3]);
/// assert!(codestream.len() as u64 <= profile.max_frame_bytes().unwrap());
/// # Ok::<(), emuella_j2k_codestream::general_encode::GeneralEncodeError>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GeneralEncodeProfile {
    /// None: any structure that the options describe.
    #[default]
    Unrestricted,
    /// The 2K digital cinema profile, `Rsiz` 3: up to 2048 by 1080 samples,
    /// and up to 60 frames a second.
    Cinema2k(GeneralEncodeFrameRate),
    /// The 4K digital cinema profile, `Rsiz` 4: up to 4096 by 2160 samples,
    /// and up to 30 frames a second. It holds the frame at up to 2K first.
    Cinema4k(GeneralEncodeFrameRate),
}

impl GeneralEncodeProfile {
    /// The most bytes that the profile lets the codestream of a frame have:
    /// 250 million bits a second. None if it has no limit, or if its frame
    /// rate has a zero.
    #[must_use]
    pub const fn max_frame_bytes(self) -> Option<u64> {
        match self {
            Self::Unrestricted => None,
            Self::Cinema2k(rate) | Self::Cinema4k(rate) => rate.bytes(FRAME_BITS),
        }
    }

    /// The most bytes that the profile lets one component have in a frame, at
    /// 200 million bits a second: in its only tile-part for 2K, and in the one
    /// that leaves out the highest resolution level for 4K. None as for
    /// [`max_frame_bytes`](Self::max_frame_bytes).
    #[must_use]
    pub const fn max_component_bytes(self) -> Option<u64> {
        match self {
            Self::Unrestricted => None,
            Self::Cinema2k(rate) | Self::Cinema4k(rate) => rate.bytes(COMPONENT_BITS),
        }
    }

    /// Rsiz of a codestream that needs no other capability (Table A.10, PDF
    /// page 43).
    pub(super) const fn capability(self) -> u16 {
        match self {
            Self::Unrestricted => 0,
            Self::Cinema2k(_) => 3,
            Self::Cinema4k(_) => 4,
        }
    }

    /// What the two profiles have apart.
    const fn rules(self) -> Option<Rules> {
        match self {
            Self::Unrestricted => None,
            Self::Cinema2k(rate) => Some(Rules {
                rate,
                most_frames: 60,
                size: (2048, 1080),
                levels: 0..=5,
                divided: false,
            }),
            Self::Cinema4k(rate) => Some(Rules {
                rate,
                most_frames: 30,
                size: (4096, 2160),
                levels: 1..=6,
                divided: true,
            }),
        }
    }
}

struct Rules {
    rate: GeneralEncodeFrameRate,
    /// The most frames a second.
    most_frames: u64,
    size: (u32, u32),
    levels: RangeInclusive<u8>,
    /// Whether the highest resolution level comes after all the others.
    divided: bool,
}

/// Refuse an otherwise admitted image that breaks a constraint of the options'
/// profile.
pub(super) fn check(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    grid: &TileGrid,
) -> Result<()> {
    let Some(rules) = options.profile.rules() else {
        return Ok(());
    };
    let require = |kept: bool, parameter, message| match kept {
        true => Ok(()),
        false => Err(invalid(parameter, message)),
    };
    let GeneralEncodeFrameRate { frames, seconds } = rules.rate;
    require(
        frames > 0 && seconds > 0,
        "frame_rate",
        "a frame rate has some frames in some seconds",
    )?;
    require(
        u64::from(frames) <= rules.most_frames * u64::from(seconds),
        "frame_rate",
        "a cinema profile has at most 60 frames a second at 2K, and 30 at 4K",
    )?;
    require(
        image.width <= rules.size.0 && image.height <= rules.size.1,
        "image size",
        "a cinema profile has at most 2048 by 1080 samples at 2K, and 4096 by 2160 at 4K",
    )?;
    require(
        image.origin == (0, 0),
        "image origin",
        "a cinema profile has the image at the origin",
    )?;
    // The tile grid starts no later than the image.
    require(
        grid.count() == 1,
        "tile_size",
        "a cinema profile has one tile for the whole image",
    )?;
    require(
        image.components.len() == COMPONENTS,
        "component count",
        "a cinema profile has three components",
    )?;
    check_components(image, options, &rules)?;
    require(
        options.progression == ProgressionOrder::Cprl,
        "progression",
        "a cinema profile has the CPRL progression",
    )?;
    require(
        options.tile_parts == GeneralEncodeTileParts::ByComponent,
        "tile_parts",
        "a cinema profile has tile-parts by component",
    )?;
    check_markers(image, options, markers, &rules)
}

fn check_components(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    rules: &Rules,
) -> Result<()> {
    let first = &image.components[0];
    let levels = first.coding(options).decomposition_levels;
    for (index, component) in numbered(image) {
        let require = |kept: bool, parameter, message| match kept {
            true => Ok(()),
            false => Err(GeneralEncodeError::InvalidParameter {
                parameter,
                component: Some(index),
                message,
            }),
        };
        require(
            component.separation() == (1, 1),
            "separation",
            "a cinema profile has no subsampled component",
        )?;
        require(
            component.bits_per_sample == 12,
            "bits_per_sample",
            "a cinema profile has samples of 12 bits",
        )?;
        require(
            !component.signed,
            "signed",
            "a cinema profile has unsigned samples",
        )?;
        let coding = component.coding(options);
        require(
            rules.levels.contains(&coding.decomposition_levels),
            "decomposition_levels",
            "a cinema profile has 0 to 5 decomposition levels at 2K, and 1 to 6 at 4K",
        )?;
        require(
            coding.decomposition_levels == levels,
            "decomposition_levels",
            "a cinema profile has as many decomposition levels in every component",
        )?;
        require(
            coding.block_coder == GeneralEncodeBlockCoder::Classic,
            "block_coder",
            "a cinema profile has classic code-blocks",
        )?;
        require(
            coding.code_block_style == GeneralEncodeCodeBlockStyle::NONE,
            "code_block_style",
            "a cinema profile has code-blocks without a style",
        )?;
        require(
            coding.code_block_exponents == (5, 5),
            "code_block_exponents",
            "a cinema profile has code-blocks of 32 by 32",
        )?;
        let (lowest, higher) = coding.precinct_exponents[..=usize::from(levels)].split_at(1);
        require(
            lowest == [(7, 7)] && higher.iter().all(|exponents| *exponents == (8, 8)),
            "precinct_exponents",
            "a cinema profile has precincts of 128 by 128 at the lowest resolution level, \
             and of 256 by 256 above",
        )?;
        // The table has the one filter "set accordingly" in every COD and COC.
        require(
            component.quantization.is_reversible() == first.quantization.is_reversible(),
            "quantization",
            "a cinema profile has the same wavelet transform in every component",
        )?;
        // RGN is not allowed.
        require(
            component.region.is_none(),
            "region",
            "a cinema profile has no region of interest",
        )?;
    }
    Ok(())
}

fn check_markers(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
    rules: &Rules,
) -> Result<()> {
    let levels = image.components[0].coding(options).decomposition_levels;
    // As the POC marker segment has them.
    let written = |volume: &GeneralEncodeVolume| GeneralEncodeVolume {
        end_component: volume.end_component.min(COMPONENTS as u16),
        end_layer: volume.end_layer.min(1),
        ..*volume
    };
    let volume = |first, end| {
        written(&GeneralEncodeVolume::new(ProgressionOrder::Cprl).with_resolutions(first, end))
    };
    let volumes = [volume(0, levels), volume(levels, levels + 1)];
    let volumes = if rules.divided { &volumes[..] } else { &[] };
    if !markers
        .progression_volumes
        .iter()
        .map(written)
        .eq(volumes.iter().copied())
    {
        return Err(invalid(
            "progression_volumes",
            "a cinema profile has none at 2K, and two in CPRL at 4K: \
             the highest resolution level after all the others",
        ));
    }
    if !markers.tile_progressions.is_empty() {
        return Err(invalid(
            "tile_progressions",
            "a cinema profile has no progression for a tile",
        ));
    }
    if markers.packet_headers != GeneralEncodePacketHeaders::BitStream {
        return Err(invalid(
            "packet_headers",
            "a cinema profile has the packet headers in the bit stream",
        ));
    }
    if !markers.tile_part_lengths {
        return Err(invalid(
            "tile_part_lengths",
            "a cinema profile needs the lengths of the tile-parts",
        ));
    }
    if markers.part2.is_used() {
        return Err(invalid(
            "part2",
            "a cinema profile has no extension of Part 2",
        ));
    }
    if markers.quality_layers.checked()?.count() != 1 {
        return Err(invalid(
            "quality_layers",
            "a cinema profile has one quality layer",
        ));
    }
    Ok(())
}

/// Refuse a finished codestream of so many `bytes` that is over a limit of
/// `profile`. `tile_parts` are tiles and lengths; the first of each component
/// has a limit.
pub(super) fn check_written(
    profile: GeneralEncodeProfile,
    bytes: usize,
    tile_parts: &[(u16, u32)],
) -> Result<()> {
    let (Some(frame), Some(component)) = (profile.max_frame_bytes(), profile.max_component_bytes())
    else {
        return Ok(());
    };
    check_limit("cinema frame bytes", bytes as u64, frame)?;
    for (_, length) in tile_parts.iter().take(COMPONENTS) {
        check_limit("cinema component bytes", u64::from(*length), component)?;
    }
    Ok(())
}

/// The limit of a component in the search for the passes of a layer.
pub(super) struct ComponentLimit {
    /// The most bytes in the packets of the tile-part, with their lengths in
    /// PLT.
    most: u64,
    /// The end of the resolution levels in the tile-part.
    resolutions: u8,
}

impl ComponentLimit {
    /// The limit of the encoder's profile, where `overhead` is what a
    /// tile-part has besides its packets and their lengths.
    pub(super) fn new(encoder: Encoder<'_>, overhead: u64) -> Option<Self> {
        let profile = encoder.options.profile;
        let levels = encoder.image.components[0]
            .coding(encoder.options)
            .decomposition_levels;
        Some(Self {
            most: profile.max_component_bytes()?.saturating_sub(overhead),
            resolutions: if profile.rules()?.divided {
                levels
            } else {
                levels + 1
            },
        })
    }

    fn has(&self, packet: &Packet) -> bool {
        packet.resolution < self.resolutions
    }

    /// Add the bytes of `packet` to those of its component's tile-part.
    pub(super) fn add(&self, packet: &Packet, bytes: u64, parts: &mut [u64; COMPONENTS]) {
        if self.has(packet) {
            parts[usize::from(packet.component)] += bytes;
        }
    }

    pub(super) fn is_kept(&self, parts: &[u64; COMPONENTS]) -> bool {
        parts.iter().all(|bytes| *bytes <= self.most)
    }

    /// Which code-blocks of the frame's only tile the tile-part of `component`
    /// has. They follow one another.
    fn blocks(&self, search: &Search<'_, '_>, component: usize) -> Result<Range<usize>> {
        let Encoder {
            image,
            options,
            grid,
            ..
        } = search.encoder;
        let (mut start, mut end) = (None, None);
        for_each_precinct(image, options, grid.image, |packet| {
            if usize::from(packet.component) == component && self.has(&packet) {
                start = start.or(Some(packet.first_block));
            } else if start.is_some() {
                end = end.or(Some(packet.first_block));
            }
            Ok(())
        })?;
        let all = search.uncut.len();
        Ok(start.unwrap_or(all)..end.unwrap_or(all))
    }

    /// Leave out, for all of the search, the passes for which a component's
    /// limit has no room: those worth the least for their bytes. The search
    /// can then take what is worth most of all that is left. One slope for the
    /// frame would cut every component as short as the largest needs.
    pub(super) fn apply(&self, search: &mut Search<'_, '_>) -> Result<()> {
        for component in 0..COMPONENTS {
            let own = self.blocks(search, component)?;
            let none = (Choice::NONE, 0);
            let choose = |search: &mut Search<'_, '_>, choice| search.choose_among(&own, choice);
            let found = search.best_choice(self.most, none, 0, choose, |search, _| {
                Ok(search.measure(0, false)?.parts[component])
            })?;
            let choice = found.choice;
            if choice == Choice::ALL {
                continue;
            }
            let tile = &mut search.tiles[0];
            let blocks = tile.blocks[own.clone()].iter_mut();
            for ((block, uncut), number) in blocks.zip(&mut search.uncut[own.clone()]).zip(own) {
                search.encoder.execution.check()?;
                let cuts = &tile.cuts[own_passes(block)];
                let kept = cuts.partition_point(|pass| choice.has(pass.slope, number as u64));
                uncut.shorten(block, &cuts[..kept], &tile.data);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
