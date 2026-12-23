//! What a caller chooses for a Motion JPEG 2000 file and its tracks.

use super::*;
use crate::file_writer::Channels;

/// What a Motion JPEG 2000 file says of the whole movie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mj2WriteOptions {
    /// Units per second of movie time, in which edits are measured. Not zero.
    pub timescale: u32,
    /// When the movie and its tracks were made and last changed, in seconds
    /// since the start of 1904 in UTC. Zero until the caller sets it.
    pub creation_time: u64,
    /// The transformation of the whole presentation.
    pub matrix: Mj2Matrix,
    /// The preferred volume, an 8.8 fixed-point number: 0x100 is full.
    pub volume: i16,
}

impl Mj2WriteOptions {
    /// Describe a movie of `timescale` units per second, at full volume and
    /// without a transformation.
    #[must_use]
    pub const fn new(timescale: u32) -> Self {
        Self {
            timescale,
            creation_time: 0,
            matrix: Mj2Matrix::IDENTITY,
            volume: 0x100,
        }
    }

    /// Returns these options with `creation_time` replaced.
    #[must_use]
    pub const fn with_creation_time(mut self, creation_time: u64) -> Self {
        self.creation_time = creation_time;
        self
    }

    /// Returns these options with `matrix` replaced.
    #[must_use]
    pub const fn with_matrix(mut self, matrix: Mj2Matrix) -> Self {
        self.matrix = matrix;
        self
    }

    /// Returns these options with `volume` replaced.
    #[must_use]
    pub const fn with_volume(mut self, volume: i16) -> Self {
        self.volume = volume;
        self
    }
}

/// What a track of either kind says of its place in the movie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mj2TrackOptions {
    /// Whether the track is enabled. A disabled one is to be treated as if it
    /// were not there.
    pub enabled: bool,
    /// Whether the track takes part in the presentation, and in a preview of
    /// it.
    pub in_movie: bool,
    /// Tracks of one non-zero group are alternatives to each other.
    pub alternate_group: i16,
    /// The language of the media, three small letters of ISO 639-2.
    pub language: [u8; 3],
}

impl Default for Mj2TrackOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl Mj2TrackOptions {
    /// Describe a track that is enabled, takes part in the presentation, is
    /// the alternative to no other and is in no stated language (`und`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            enabled: true,
            in_movie: true,
            alternate_group: 0,
            language: *b"und",
        }
    }

    /// Returns these options with `enabled` replaced.
    #[must_use]
    pub const fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Returns these options with `in_movie` replaced.
    #[must_use]
    pub const fn with_in_movie(mut self, in_movie: bool) -> Self {
        self.in_movie = in_movie;
        self
    }

    /// Returns these options with `alternate_group` replaced.
    #[must_use]
    pub const fn with_alternate_group(mut self, alternate_group: i16) -> Self {
        self.alternate_group = alternate_group;
        self
    }

    /// Returns these options with `language` replaced.
    #[must_use]
    pub const fn with_language(mut self, language: [u8; 3]) -> Self {
        self.language = language;
        self
    }

    fn check(&self) -> Result<()> {
        if !self.language.iter().all(u8::is_ascii_lowercase) {
            return refuse("language", "a language has three small letters");
        }
        Ok(())
    }
}

/// What a track of frames says of them.
///
/// Every frame of a track has one size and one set of components, which the
/// first frame gives. The colour, palette, channels and resolution are those
/// of a JP2 file and apply to each frame in the same way. They describe the
/// samples and convert nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mj2VideoOptions<'a> {
    /// Units per second in which the frames' durations are given. Not zero.
    pub timescale: u32,
    /// The colour of the frames: greyscale, sRGB, sYCC or a restricted ICC
    /// profile.
    pub color: FileColor<'a>,
    /// A palette, and the channels made with it.
    pub palette: Option<FilePalette<'a>>,
    /// A definition of every channel, or none where they are the colours in
    /// their order.
    pub channels: &'a [FileChannelDefinition],
    /// The resolutions of the reference grid. The track also states the
    /// default display resolution, or that of capture where there is no other,
    /// in pixels per inch, and 72 where there is neither.
    pub resolution: Option<ResolutionInfo>,
    /// Whether a frame is one codestream, or two of its fields, and their
    /// order.
    pub fields: Mj2FieldCoding,
    /// How the material was scanned before it was coded, for information.
    pub original_format: Option<Mj2OriginalFormat>,
    /// How the pictures combine with those behind them, or `None` for the mode
    /// that the opacity in `channels` calls for: `Alpha`,
    /// `PremultipliedBlackAlpha` or `ComponentAlpha`, and `Copy` without any.
    pub graphics_mode: Option<Mj2GraphicsMode>,
    /// The red, green and blue that [`Mj2GraphicsMode::Transparent`] leaves
    /// out. Zero for any other mode.
    pub opcolor: [u16; 3],
    /// The shape of a pixel, for information.
    pub pixel_aspect_ratio: Option<Mj2PixelAspectRatio>,
    /// The part of the picture to show.
    pub clean_aperture: Option<Mj2CleanAperture>,
    /// Width and height at which to show the pictures, as 16.16 fixed-point
    /// numbers, or `None` for those of the frame.
    pub display_size: Option<[u32; 2]>,
    /// The transformation of the pictures.
    pub matrix: Mj2Matrix,
    /// Depth in the composition. Lower numbers are nearer the viewer.
    pub layer: i16,
    /// The place of the track in the movie.
    pub track: Mj2TrackOptions,
}

impl<'a> Mj2VideoOptions<'a> {
    /// Describe a track of whole frames in `color`, with nothing optional.
    #[must_use]
    pub const fn new(timescale: u32, color: FileColor<'a>) -> Self {
        Self {
            timescale,
            color,
            palette: None,
            channels: &[],
            resolution: None,
            fields: Mj2FieldCoding::Whole,
            original_format: None,
            graphics_mode: None,
            opcolor: [0; 3],
            pixel_aspect_ratio: None,
            clean_aperture: None,
            display_size: None,
            matrix: Mj2Matrix::IDENTITY,
            layer: 0,
            track: Mj2TrackOptions::new(),
        }
    }

    /// Returns these options with a palette and the channels made with it.
    #[must_use]
    pub const fn with_palette(mut self, palette: FilePalette<'a>) -> Self {
        self.palette = Some(palette);
        self
    }

    /// Returns these options with a definition of every channel.
    #[must_use]
    pub const fn with_channels(mut self, channels: &'a [FileChannelDefinition]) -> Self {
        self.channels = channels;
        self
    }

    /// Returns these options with the resolutions of the reference grid.
    #[must_use]
    pub const fn with_resolution(mut self, resolution: ResolutionInfo) -> Self {
        self.resolution = Some(resolution);
        self
    }

    /// Returns these options with `fields` replaced.
    #[must_use]
    pub const fn with_fields(mut self, fields: Mj2FieldCoding) -> Self {
        self.fields = fields;
        self
    }

    /// Returns these options with the way the material was scanned.
    #[must_use]
    pub const fn with_original_format(mut self, original_format: Mj2OriginalFormat) -> Self {
        self.original_format = Some(original_format);
        self
    }

    /// Returns these options with a graphics mode, and the colour that
    /// [`Mj2GraphicsMode::Transparent`] leaves out.
    #[must_use]
    pub const fn with_graphics_mode(mut self, mode: Mj2GraphicsMode, opcolor: [u16; 3]) -> Self {
        self.graphics_mode = Some(mode);
        self.opcolor = opcolor;
        self
    }

    /// Returns these options with the shape of a pixel.
    #[must_use]
    pub const fn with_pixel_aspect_ratio(mut self, ratio: Mj2PixelAspectRatio) -> Self {
        self.pixel_aspect_ratio = Some(ratio);
        self
    }

    /// Returns these options with the part of the picture to show.
    #[must_use]
    pub const fn with_clean_aperture(mut self, aperture: Mj2CleanAperture) -> Self {
        self.clean_aperture = Some(aperture);
        self
    }

    /// Returns these options with a width and height at which to show the
    /// pictures, as 16.16 fixed-point numbers.
    #[must_use]
    pub const fn with_display_size(mut self, width: u32, height: u32) -> Self {
        self.display_size = Some([width, height]);
        self
    }

    /// Returns these options with `matrix` replaced.
    #[must_use]
    pub const fn with_matrix(mut self, matrix: Mj2Matrix) -> Self {
        self.matrix = matrix;
        self
    }

    /// Returns these options with `layer` replaced.
    #[must_use]
    pub const fn with_layer(mut self, layer: i16) -> Self {
        self.layer = layer;
        self
    }

    /// Returns these options with `track` replaced.
    #[must_use]
    pub const fn with_track(mut self, track: Mj2TrackOptions) -> Self {
        self.track = track;
        self
    }

    /// The JP2 header box of the frames. Part 3, 6.1 (page 10), asks for that
    /// of ISO/IEC 15444-1, whatever the kind of the codestreams.
    pub(super) fn header(&self) -> FileWriteOptions<'a> {
        let mut header = FileWriteOptions::new(FileFormat::Jp2, self.color);
        header.palette = self.palette;
        header.channels = self.channels;
        header.resolution = self.resolution;
        header
    }

    /// What the pictures hold (Part 3, 6.1, pages 10 to 12).
    pub(super) fn depth(&self) -> Result<u16> {
        let opacity = |channel: &FileChannelDefinition| {
            matches!(
                channel.kind,
                FileChannelKind::Opacity | FileChannelKind::PremultipliedOpacity
            )
        };
        Ok(if self.channels.iter().any(opacity) {
            0x20
        } else if Channels::of(FileFormat::Jp2, self.color)?.count == 1 {
            0x28
        } else {
            0x18
        })
    }

    /// The graphics mode that the opacity of the frames calls for: one of the
    /// whole image has its own mode for each kind, and those of single colours
    /// have another (Part 3, 4.6, page 10).
    fn mode_of_channels(&self) -> Mj2GraphicsMode {
        let mut mode = Mj2GraphicsMode::Copy;
        for channel in self.channels {
            match (channel.kind, channel.association) {
                (FileChannelKind::Opacity, FileChannelAssociation::Image) => {
                    return Mj2GraphicsMode::Alpha;
                }
                (FileChannelKind::PremultipliedOpacity, FileChannelAssociation::Image) => {
                    return Mj2GraphicsMode::PremultipliedBlackAlpha;
                }
                (
                    FileChannelKind::Opacity | FileChannelKind::PremultipliedOpacity,
                    FileChannelAssociation::Color(_),
                ) => mode = Mj2GraphicsMode::ComponentAlpha,
                _ => {}
            }
        }
        mode
    }

    pub(super) fn mode(&self) -> Mj2GraphicsMode {
        self.graphics_mode
            .unwrap_or_else(|| self.mode_of_channels())
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.timescale == 0 {
            return refuse("timescale", "a timescale must not be zero");
        }
        self.track.check()?;
        Channels::of(FileFormat::Jp2, self.color)?;

        let called_for = self.mode_of_channels();
        match self.mode() {
            // Part 3, 4.6 (page 10): this can be used to prevent alpha
            // composition.
            Mj2GraphicsMode::Copy => {}
            Mj2GraphicsMode::Transparent if called_for == Mj2GraphicsMode::Copy => {}
            Mj2GraphicsMode::Other(_) => {
                return Err(unsupported(
                    UnsupportedFeature::ContainerBox,
                    "ISO/IEC 15444-3 does not define this graphics mode (4.6)",
                ));
            }
            mode if mode == called_for => {}
            _ => {
                return refuse(
                    "graphics_mode",
                    "the mode must be the one that the opacity among the channels calls for, or that which copies (ISO/IEC 15444-3 4.6)",
                );
            }
        }
        if self.opcolor != [0; 3] && self.mode() != Mj2GraphicsMode::Transparent {
            return refuse("opcolor", "only the transparent mode has a colour");
        }
        if let Some(ratio) = self.pixel_aspect_ratio
            && [ratio.horizontal_spacing, ratio.vertical_spacing].contains(&0)
        {
            return refuse("pixel_aspect_ratio", "a pixel's sides must not be zero");
        }
        if let Some(aperture) = self.clean_aperture {
            // Part 12, 12.1.4 (page 191): fields of 32 bits with a sign.
            let positive = 1..=i32::MAX as u32;
            let values = [
                aperture.width[0],
                aperture.width[1],
                aperture.height[0],
                aperture.height[1],
                aperture.horizontal_offset.1,
                aperture.vertical_offset.1,
            ];
            if !values.iter().all(|value| positive.contains(value)) {
                return refuse(
                    "clean_aperture",
                    "a size or a denominator must be from 1 to 2147483647",
                );
            }
        }
        if self.display_size.is_some_and(|size| size.contains(&0)) {
            return refuse("display_size", "a picture must have a width and a height");
        }
        Ok(())
    }
}

/// How the values of uncompressed audio are stored (Part 3, 6.1, page 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mj2AudioEncoding {
    /// Offset binary (`raw `): silence is half of the range.
    OffsetBinary,
    /// Two's complement, most significant byte first (`twos`): silence is
    /// zero.
    TwosComplement,
}

/// What a track of uncompressed audio says of its samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Mj2AudioOptions {
    /// How the values are stored.
    pub encoding: Mj2AudioEncoding,
    /// Channels, whose values are interleaved. Two are left and right. Not
    /// zero.
    pub channels: u16,
    /// Bits in the value of one channel: 8 or 16.
    pub bits_per_sample: u16,
    /// Samples per second, 1 to 65535. This is also the track's timescale.
    pub sample_rate: u32,
    /// Place in the stereo field, an 8.8 fixed-point number from -1 (left) to
    /// 1 (right).
    pub balance: i16,
    /// Relative volume, an 8.8 fixed-point number: 0x100 is full.
    pub volume: i16,
    /// The place of the track in the movie.
    pub track: Mj2TrackOptions,
}

impl Mj2AudioOptions {
    /// Describe a track of audio in the centre, at full volume.
    #[must_use]
    pub const fn new(
        encoding: Mj2AudioEncoding,
        channels: u16,
        bits_per_sample: u16,
        sample_rate: u32,
    ) -> Self {
        Self {
            encoding,
            channels,
            bits_per_sample,
            sample_rate,
            balance: 0,
            volume: 0x100,
            track: Mj2TrackOptions::new(),
        }
    }

    /// Returns these options with `balance` replaced.
    #[must_use]
    pub const fn with_balance(mut self, balance: i16) -> Self {
        self.balance = balance;
        self
    }

    /// Returns these options with `volume` replaced.
    #[must_use]
    pub const fn with_volume(mut self, volume: i16) -> Self {
        self.volume = volume;
        self
    }

    /// Returns these options with `track` replaced.
    #[must_use]
    pub const fn with_track(mut self, track: Mj2TrackOptions) -> Self {
        self.track = track;
        self
    }

    /// The bytes of a sample, which has a value for each channel.
    pub(super) fn sample_bytes(&self) -> u32 {
        u32::from(self.channels) * u32::from(self.bits_per_sample / 8)
    }

    pub(super) fn check(&self) -> Result<()> {
        self.track.check()?;
        if self.channels == 0 {
            return refuse("channels", "audio must have a channel");
        }
        if !matches!(self.bits_per_sample, 8 | 16) {
            return Err(unsupported(
                UnsupportedFeature::ContainerBox,
                "ISO/IEC 15444-3 describes uncompressed audio of 8 and 16 bits alone (6.1)",
            ));
        }
        if self.sample_rate == 0 {
            return refuse("sample_rate", "a sample rate must not be zero");
        }
        // Part 12, 12.2.3 (page 195): where nothing in the samples states a
        // higher rate, it takes a sample entry of a version that ISO/IEC
        // 15444-3 does not know.
        if self.sample_rate > u32::from(u16::MAX) {
            return Err(unsupported(
                UnsupportedFeature::ContainerBox,
                "the audio sample entry of ISO/IEC 15444-3 cannot state a rate above 65535 samples a second",
            ));
        }
        if !(-0x100..=0x100).contains(&self.balance) {
            return refuse("balance", "a balance is from -1 to 1, or -256 to 256 here");
        }
        Ok(())
    }
}
