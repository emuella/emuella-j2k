//! What a JP2 or JPH file, a layer of a JPX file or the frames of a Motion JPEG
//! 2000 file say of their picture besides the codestream.

use super::values::{choice, list};
use crate::arguments::{Arguments, number, set};
use crate::read_input;
use crate::source::{Kind, Source, Space};
use emuella_j2k_core::{
    FileChannelAssociation, FileChannelDefinition, FileChannelKind, FileChannelSource, FileColor,
    FileFormat, FileMetadata, FilePalette, FileWriteOptions, GridResolution, Mj2VideoOptions,
    ResolutionInfo,
};
use std::path::{Path, PathBuf};

/// The options of a command line that describe a file.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FileOptions {
    color: Option<Color>,
    icc_profile: Option<PathBuf>,
    channels: Option<Vec<FileChannelDefinition>>,
    capture: Option<GridResolution>,
    display: Option<GridResolution>,
    metadata: Vec<Metadata>,
    /// The first of these options that was given.
    first: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Color {
    Grayscale,
    Srgb,
    Sycc,
    Unspecified,
    Icc,
    AnyIcc,
}

#[derive(Debug, PartialEq, Eq)]
enum Metadata {
    Xml(PathBuf),
    Uuid([u8; 16], PathBuf),
    UuidInfo(Vec<[u8; 16]>, String),
    IntellectualProperty(PathBuf),
}

/// A file's description, with what it borrows from the source and from other
/// files.
#[derive(Debug)]
pub(super) struct Description<'a> {
    pub(super) color: FileColor<'a>,
    palette: Option<FilePalette<'a>>,
    pub(super) channels: Vec<FileChannelDefinition>,
    pub(super) resolution: Option<ResolutionInfo>,
    metadata: Vec<FileMetadata<'a>>,
}

/// The channels of a palette's columns, which every index component maps to.
const COLUMNS: [FileChannelSource; 4] = {
    const fn column(column: u8) -> FileChannelSource {
        FileChannelSource::Palette {
            component: 0,
            column,
        }
    }
    [column(0), column(1), column(2), column(3)]
};

impl FileOptions {
    /// Take the value of the option `name`, if it is one of these.
    pub(super) fn take(&mut self, name: &str, arguments: &mut Arguments) -> Result<bool, String> {
        match name {
            "--color" => {
                let choices = [
                    ("grayscale", Color::Grayscale),
                    ("srgb", Color::Srgb),
                    ("sycc", Color::Sycc),
                    ("unspecified", Color::Unspecified),
                    ("icc", Color::Icc),
                    ("any-icc", Color::AnyIcc),
                ];
                let value = choice(&arguments.value(name)?, name, &choices)?;
                set(&mut self.color, name, value)?;
            }
            "--icc-profile" => {
                let value = arguments.value(name)?.into();
                set(&mut self.icc_profile, name, value)?;
            }
            "--channels" => {
                let value = list(&arguments.value(name)?, |item| channel(item, name))?;
                set(&mut self.channels, name, value)?;
            }
            "--capture-resolution" => {
                let value = resolution(&arguments.value(name)?, name)?;
                set(&mut self.capture, name, value)?;
            }
            "--display-resolution" => {
                let value = resolution(&arguments.value(name)?, name)?;
                set(&mut self.display, name, value)?;
            }
            "--xml" => {
                let path = arguments.value(name)?.into();
                self.metadata.push(Metadata::Xml(path));
            }
            "--uuid" => {
                let value = arguments.value(name)?;
                let (id, path) = value
                    .split_once('=')
                    .ok_or_else(|| format!("{name}: {value:?} is not UUID=FILE"))?;
                let id = uuid(id, name)?;
                self.metadata.push(Metadata::Uuid(id, path.into()));
            }
            "--uuid-info" => {
                let value = arguments.value(name)?;
                let (ids, url) = value
                    .split_once('=')
                    .ok_or_else(|| format!("{name}: {value:?} is not UUID,...=URL"))?;
                let ids = list(ids, |id| uuid(id, name))?;
                self.metadata.push(Metadata::UuidInfo(ids, url.to_owned()));
            }
            "--intellectual-property" => {
                let path = arguments.value(name)?.into();
                self.metadata.push(Metadata::IntellectualProperty(path));
            }
            _ => return Ok(false),
        }
        self.first.get_or_insert_with(|| name.to_owned());
        Ok(true)
    }

    /// Refuse options that contradict each other, or that a `raw` codestream has
    /// no place for.
    pub(super) fn check(&self, raw: bool) -> Result<(), String> {
        if let (true, Some(name)) = (raw, &self.first) {
            return Err(format!(
                "{name} is for JP2, JPH, JPX and Motion JPEG 2000 files, and OUTPUT is a raw codestream"
            ));
        }
        let profile = matches!(self.color, None | Some(Color::Icc | Color::AnyIcc));
        if self.icc_profile.is_some() && !profile {
            return Err("--icc-profile goes with --color icc or any-icc".to_owned());
        }
        Ok(())
    }

    /// Refuse metadata, which a Motion JPEG 2000 file is not given here.
    pub(super) fn check_movie(&self) -> Result<(), String> {
        let name = match self.metadata.first() {
            None => return Ok(()),
            Some(Metadata::Xml(_)) => "--xml",
            Some(Metadata::Uuid(..)) => "--uuid",
            Some(Metadata::UuidInfo(..)) => "--uuid-info",
            Some(Metadata::IntellectualProperty(_)) => "--intellectual-property",
        };
        Err(format!("{name} is not for Motion JPEG 2000 files"))
    }

    /// The files that the options name.
    pub(super) fn files(&self) -> impl Iterator<Item = &Path> {
        let metadata = self.metadata.iter().filter_map(|metadata| match metadata {
            Metadata::Xml(path)
            | Metadata::Uuid(_, path)
            | Metadata::IntellectualProperty(path) => Some(path),
            Metadata::UuidInfo(..) => None,
        });
        let files = self.icc_profile.iter().chain(metadata);
        files.map(PathBuf::as_path)
    }

    /// The contents of [`Self::files`].
    pub(super) fn read_files(&self) -> Result<Vec<Vec<u8>>, String> {
        self.files().map(read_input).collect()
    }

    /// These options for one layer, whose colour, channels and resolutions are
    /// those of `every` layer where they do not say. Metadata is what they say
    /// alone.
    pub(super) fn over(&self, every: &Self) -> Self {
        let color = if self.color.is_some() || self.icc_profile.is_some() {
            self
        } else {
            every
        };
        Self {
            color: color.color,
            icc_profile: color.icc_profile.clone(),
            channels: self.channels.as_ref().or(every.channels.as_ref()).cloned(),
            capture: self.capture.or(every.capture),
            display: self.display.or(every.display),
            metadata: Vec::new(),
            first: None,
        }
    }

    /// Whether the options say what the channels are.
    pub(super) fn has_channels(&self) -> bool {
        self.channels.is_some()
    }

    /// How many channels the options say something of.
    pub(super) fn channel_count(&self) -> usize {
        self.channels.as_ref().map_or(0, Vec::len)
    }

    /// Whether components 0 to 2 are red, green and blue as far as the options
    /// and `kind`, of what was read, tell.
    pub(super) fn rgb(&self, kind: Kind) -> bool {
        let color = match self.color {
            Some(Color::Srgb) => true,
            Some(Color::Icc | Color::AnyIcc) | None => kind == Kind::Rgb,
            Some(Color::Grayscale | Color::Sycc | Color::Unspecified) => false,
        };
        let in_order = |channels: &Vec<FileChannelDefinition>| {
            (0..3).all(|index| {
                channels
                    .iter()
                    .filter(|each| each.channel == index)
                    .all(|each| *each == FileChannelDefinition::color(index, index + 1))
            })
        };
        color && self.channels.as_ref().is_none_or(in_order)
    }

    /// Describe a file of `source`, with the contents of [`Self::files`].
    pub(super) fn describe<'a>(
        &'a self,
        source: &'a Source,
        files: impl IntoIterator<Item = &'a [u8]>,
    ) -> Result<Description<'a>, String> {
        let mut files = files.into_iter();
        let given = self.icc_profile.as_ref().and_then(|_| files.next());
        let color = match self.color {
            Some(Color::Grayscale) => FileColor::Grayscale,
            Some(Color::Srgb) => FileColor::Srgb,
            Some(Color::Sycc) => FileColor::Sycc,
            Some(Color::Unspecified) => FileColor::Unspecified,
            Some(color @ (Color::Icc | Color::AnyIcc)) => {
                let embedded = match &source.space {
                    Space::Profile(profile) => Some(profile.as_slice()),
                    _ => None,
                };
                let profile = given.or(embedded).ok_or(
                    "--color icc and any-icc need an --icc-profile, or a PNG file that has one",
                )?;
                if color == Color::Icc {
                    FileColor::RestrictedIccProfile(profile)
                } else {
                    FileColor::AnyIccProfile(profile)
                }
            }
            None if given.is_some() => FileColor::RestrictedIccProfile(given.unwrap_or_default()),
            None => match (&source.space, source.kind) {
                (Space::Profile(profile), _) => FileColor::RestrictedIccProfile(profile),
                (Space::Other(reason), _) => {
                    return Err(format!(
                        "{reason}; choose a --color or an --icc-profile for the file"
                    ));
                }
                (Space::Srgb, Kind::Grey) => FileColor::Grayscale,
                (Space::Srgb, Kind::Rgb) => FileColor::Srgb,
                (Space::Srgb, Kind::Component) => {
                    return Err(
                        "PGX files and raw codestreams do not say what their colours are; choose a --color"
                            .to_owned(),
                    );
                }
            },
        };
        let palette = source.palette.as_ref().map(|palette| {
            let mapping = &COLUMNS[..palette.columns.len().min(COLUMNS.len())];
            FilePalette::new(&palette.columns, &palette.values, mapping)
        });
        let channels = match &self.channels {
            Some(channels) => channels.clone(),
            None if source.opacity => {
                let colors = if source.kind == Kind::Rgb { 3 } else { 1 };
                let unspecified = color == FileColor::Unspecified;
                (0..colors)
                    .map(|channel| {
                        if unspecified {
                            let kind = FileChannelKind::Unspecified;
                            let association = FileChannelAssociation::None;
                            FileChannelDefinition::new(channel, kind, association)
                        } else {
                            FileChannelDefinition::color(channel, channel + 1)
                        }
                    })
                    .chain([FileChannelDefinition::opacity(colors)])
                    .collect()
            }
            None => Vec::new(),
        };
        let resolution = (self.capture.is_some() || self.display.is_some())
            .then(|| ResolutionInfo::new(self.capture, self.display));
        Ok(Description {
            color,
            palette,
            channels,
            resolution,
            metadata: self.boxes(files),
        })
    }

    /// The metadata, with the contents of [`Self::files`].
    pub(super) fn metadata<'a>(
        &'a self,
        files: impl IntoIterator<Item = &'a [u8]>,
    ) -> Vec<FileMetadata<'a>> {
        self.boxes(files.into_iter().skip(self.icc_profile.iter().count()))
    }

    /// The metadata, with the contents of the files of that alone.
    fn boxes<'a>(&'a self, mut files: impl Iterator<Item = &'a [u8]>) -> Vec<FileMetadata<'a>> {
        let metadata = self.metadata.iter().map(|metadata| match metadata {
            Metadata::Xml(_) => FileMetadata::Xml(files.next().unwrap_or_default()),
            Metadata::Uuid(id, _) => FileMetadata::Uuid {
                id: *id,
                data: files.next().unwrap_or_default(),
            },
            Metadata::UuidInfo(ids, url) => FileMetadata::UuidInfo { ids, url },
            Metadata::IntellectualProperty(_) => {
                FileMetadata::IntellectualProperty(files.next().unwrap_or_default())
            }
        });
        metadata.collect()
    }

    /// Whether the colour of a file is the profile that `source` came with,
    /// because no option says otherwise.
    pub(super) fn embedded(&self, source: &Source) -> bool {
        self.color.is_none()
            && self.icc_profile.is_none()
            && matches!(source.space, Space::Profile(_))
    }
}

impl Description<'_> {
    pub(super) fn options(&self, format: FileFormat) -> FileWriteOptions<'_> {
        let mut options = FileWriteOptions::new(format, self.color)
            .with_channels(&self.channels)
            .with_metadata(&self.metadata);
        if let Some(palette) = self.palette {
            options = options.with_palette(palette);
        }
        if let Some(resolution) = self.resolution {
            options = options.with_resolution(resolution);
        }
        options
    }

    /// The description of a track of frames, in units of which `timescale` are
    /// a second.
    pub(super) fn track(&self, timescale: u32) -> Mj2VideoOptions<'_> {
        let mut options = Mj2VideoOptions::new(timescale, self.color).with_channels(&self.channels);
        if let Some(palette) = self.palette {
            options = options.with_palette(palette);
        }
        if let Some(resolution) = self.resolution {
            options = options.with_resolution(resolution);
        }
        options
    }

    /// Refuse a picture of `count` channels that has more than its colourspace
    /// has colours, unless something says what they are: each would be a colour,
    /// and a reader cannot show one that the colourspace does not have.
    pub(super) fn check_channels(&self, count: usize) -> Result<(), String> {
        let colors = match self.color {
            FileColor::Grayscale => 1,
            FileColor::Srgb | FileColor::Sycc => 3,
            FileColor::RestrictedIccProfile(profile) | FileColor::AnyIccProfile(profile) => {
                match profile_colors(profile) {
                    Some(colors) => colors,
                    // The library, or a reader, says what is wrong with it.
                    None => return Ok(()),
                }
            }
            // The others do not say how many they have.
            _ => return Ok(()),
        };
        if self.channels.is_empty() && count > colors {
            return Err(format!(
                "has {count} channels, and its colourspace has {colors}; name another with --color, or say with --channels what each channel is"
            ));
        }
        Ok(())
    }

    /// Whether another picture has the same colours, palette and channels.
    pub(super) fn is_like(&self, other: &Description<'_>) -> bool {
        (self.color, self.palette, &self.channels) == (other.color, other.palette, &other.channels)
    }
}

/// How many colours the data colour space in the header of an ICC profile has,
/// if it is one that the specification of profiles names.
fn profile_colors(profile: &[u8]) -> Option<usize> {
    match profile.get(16..20)? {
        b"GRAY" => Some(1),
        b"CMYK" => Some(4),
        b"XYZ " | b"Lab " | b"Luv " | b"YCbr" | b"Yxy " | b"RGB " | b"HSV " | b"HLS " | b"CMY " => {
            Some(3)
        }
        [digit, b'C', b'L', b'R'] => char::from(*digit)
            .to_digit(16)
            .filter(|count| *count > 1 && !digit.is_ascii_lowercase())
            .map(|count| count as usize),
        _ => None,
    }
}

/// `CHANNEL=KIND[:ASSOCIATION]`, of which a colour needs the last and the
/// others belong to the whole image without it.
fn channel(value: &str, name: &str) -> Result<FileChannelDefinition, String> {
    let (index, definition) = value
        .split_once('=')
        .ok_or_else(|| format!("{name}: {value:?} is not CHANNEL=KIND[:ASSOCIATION]"))?;
    let (kind, association) = match definition.split_once(':') {
        Some((kind, association)) => (kind, Some(association)),
        None => (definition, None),
    };
    let choices = [
        ("color", FileChannelKind::Color),
        ("opacity", FileChannelKind::Opacity),
        (
            "premultiplied-opacity",
            FileChannelKind::PremultipliedOpacity,
        ),
        ("application", FileChannelKind::ApplicationDefined),
        ("unspecified", FileChannelKind::Unspecified),
    ];
    let kind = choice(kind, name, &choices)?;
    let association = match association {
        Some("image") => FileChannelAssociation::Image,
        Some("none") => FileChannelAssociation::None,
        Some(color) => FileChannelAssociation::Color(number(color, name)?),
        None if kind == FileChannelKind::Color => {
            return Err(format!(
                "{name}: {value:?} needs the colour's number, as in {index}=color:1"
            ));
        }
        None if kind == FileChannelKind::Unspecified => FileChannelAssociation::None,
        None => FileChannelAssociation::Image,
    };
    let index = number(index, name)?;
    Ok(FileChannelDefinition::new(index, kind, association))
}

/// `HORIZONTAL,VERTICAL`, or one density for both.
fn resolution(value: &str, name: &str) -> Result<GridResolution, String> {
    let (horizontal, vertical) = value.split_once(',').unwrap_or((value, value));
    Ok(GridResolution::new(
        density(vertical, name)?,
        density(horizontal, name)?,
    ))
}

/// Samples a metre, `N[/D][eEXPONENT]`, or an inch, `Ndpi`.
fn density(value: &str, name: &str) -> Result<(u16, u16, i8), String> {
    if let Some(dots) = value.strip_suffix("dpi") {
        // An inch is 254/10000 of a metre.
        return Ok((number(dots, name)?, 254, 4));
    }
    let (fraction, exponent) = match value.split_once('e') {
        Some((fraction, exponent)) => {
            let digits = exponent.strip_prefix('-').unwrap_or(exponent);
            number::<u8>(digits, name)?;
            let exponent = exponent
                .parse()
                .map_err(|_| format!("{name}: {value:?} has an exponent outside -128 to 127"))?;
            (fraction, exponent)
        }
        None => (value, 0),
    };
    let (numerator, denominator) = fraction.split_once('/').unwrap_or((fraction, "1"));
    Ok((
        number(numerator, name)?,
        number(denominator, name)?,
        exponent,
    ))
}

/// 32 hexadecimal digits, all together or with hyphens where a UUID has them.
fn uuid(value: &str, name: &str) -> Result<[u8; 16], String> {
    let hyphens = [8, 13, 18, 23];
    let digits = match value.len() {
        32 => value.to_owned(),
        36 if hyphens.iter().all(|at| value.as_bytes()[*at] == b'-') => value.replace('-', ""),
        _ => String::new(),
    };
    let hexadecimal = digits.len() == 32 && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    hexadecimal
        .then(|| u128::from_str_radix(&digits, 16).ok())
        .flatten()
        .map(u128::to_be_bytes)
        .ok_or_else(|| format!("{name}: {value:?} is not a UUID"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arguments::Argument;

    fn options(line: &[&str]) -> Result<FileOptions, String> {
        let mut arguments = Arguments::new(line.iter().map(Into::into).collect());
        let mut options = FileOptions::default();
        while let Some(argument) = arguments.next()? {
            let Argument::Option(name) = argument else {
                panic!("{argument:?}");
            };
            assert!(options.take(&name, &mut arguments)?, "{name}");
        }
        options.check(false)?;
        Ok(options)
    }

    #[test]
    fn channels_are_defined() {
        use FileChannelAssociation::{Color, Image, None};
        let options = options(&[
            "--channels=0=color:2,1=opacity,2=premultiplied-opacity:3,3=application:none,4=unspecified",
        ])
        .unwrap();
        assert_eq!(
            options.channels.unwrap(),
            [
                FileChannelDefinition::new(0, FileChannelKind::Color, Color(2)),
                FileChannelDefinition::new(1, FileChannelKind::Opacity, Image),
                FileChannelDefinition::new(2, FileChannelKind::PremultipliedOpacity, Color(3)),
                FileChannelDefinition::new(3, FileChannelKind::ApplicationDefined, None),
                FileChannelDefinition::new(4, FileChannelKind::Unspecified, None),
            ]
        );
    }

    #[test]
    fn a_resolution_is_a_density_a_metre_or_an_inch() {
        for (value, vertical, horizontal) in [
            ("11811", (11811, 1, 0), (11811, 1, 0)),
            ("3/7e-2,5e3", (5, 1, 3), (3, 7, -2)),
            ("300dpi", (300, 254, 4), (300, 254, 4)),
            ("1e-128,1e127", (1, 1, 127), (1, 1, -128)),
        ] {
            assert_eq!(
                resolution(value, "--n"),
                Ok(GridResolution::new(vertical, horizontal)),
                "{value}"
            );
        }
    }

    #[test]
    fn a_uuid_has_one_of_two_forms() {
        let bytes = std::array::from_fn(|index| index as u8 * 0x11);
        for value in [
            "00112233445566778899aabbccddeeff",
            "00112233-4455-6677-8899-AABBCCDDEEFF",
        ] {
            assert_eq!(uuid(value, "--n"), Ok(bytes), "{value}");
        }
        for value in [
            "",
            "0011223344556677",
            "0011223-34455-6677-8899-aabbccddeeff",
            "00112233-4455-6677-8899-aabbccddee-f",
            "+0112233445566778899aabbccddeeff",
            "\u{e9}0112233445566778899aabbccddeef",
        ] {
            assert!(uuid(value, "--n").is_err(), "{value}");
        }
    }

    #[test]
    fn values_out_of_place_are_refused() {
        for (line, message) in [
            (&["--color=rgb"][..], "is not one of grayscale"),
            (
                &["--color=srgb", "--icc-profile=p"],
                "goes with --color icc",
            ),
            (&["--channels=0"], "CHANNEL=KIND"),
            (&["--channels=0=alpha"], "is not one of color"),
            (&["--channels=0=color"], "the colour's number"),
            (&["--channels=0=opacity:all"], "not a whole number"),
            (&["--channels=x=opacity"], "not a whole number"),
            (&["--capture-resolution=65536"], "not a whole number"),
            (&["--capture-resolution=1e128"], "-128 to 127"),
            (&["--capture-resolution=1e+1"], "not a whole number"),
            (&["--display-resolution=1,2,3"], "not a whole number"),
            (&["--display-resolution=1/"], "not a whole number"),
            (&["--uuid=file"], "UUID=FILE"),
            (&["--uuid=1=file"], "not a UUID"),
            (&["--uuid-info=http://a"], "UUID,...=URL"),
        ] {
            let error = options(line).unwrap_err();
            assert!(error.contains(message), "{line:?}: {error}");
        }
        let raw = options(&["--xml=a", "--color=srgb"]).unwrap().check(true);
        assert!(raw.unwrap_err().starts_with("--xml is for JP2"));
    }
}
