//! How a codestream orders its packets, what its layers hold and which
//! markers it carries.

use super::values::{choice, list, pair, range, thousandths};
use crate::arguments::{Arguments, number, set};
use crate::read_input;
use emuella_j2k_core::{
    GeneralEncodeComment, GeneralEncodeFrameRate, GeneralEncodeLayers, GeneralEncodeMarkers,
    GeneralEncodeOptions, GeneralEncodePacketHeaders, GeneralEncodeProfile, GeneralEncodeTileParts,
    GeneralEncodeTileProgression, GeneralEncodeVolume, ProgressionOrder,
};
use std::path::{Path, PathBuf};

const PROGRESSIONS: [(&str, ProgressionOrder); 5] = [
    ("lrcp", ProgressionOrder::Lrcp),
    ("rlcp", ProgressionOrder::Rlcp),
    ("rpcl", ProgressionOrder::Rpcl),
    ("pcrl", ProgressionOrder::Pcrl),
    ("cprl", ProgressionOrder::Cprl),
];

/// The options of a command line that are about the codestream as a whole.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct StreamOptions {
    tile_size: Option<(u32, u32)>,
    tile_origin: Option<(u32, u32)>,
    tile_parts: Option<GeneralEncodeTileParts>,
    progression: Option<ProgressionOrder>,
    volumes: Vec<GeneralEncodeVolume>,
    /// Volumes of single tiles, by ascending tile.
    tile_volumes: Vec<(u16, Vec<GeneralEncodeVolume>)>,
    cinema: Option<Cinema>,
    frame_rate: Option<(u32, u32)>,
    layers: Option<Layers>,
    start_of_packet: Option<()>,
    end_of_packet_header: Option<()>,
    tile_part_lengths: Option<()>,
    packet_lengths: Option<()>,
    packet_headers: Option<GeneralEncodePacketHeaders>,
    comments: Vec<Comment>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cinema {
    TwoK,
    FourK,
}

#[derive(Debug, PartialEq, Eq)]
enum Layers {
    Passes(Vec<u8>),
    Bytes(Vec<u64>),
    MillibitsPerSample(Vec<u32>),
    PsnrMillidecibels(Vec<u32>),
}

#[derive(Debug, PartialEq, Eq)]
enum Comment {
    Latin(Vec<u8>),
    File(PathBuf),
}

/// What the markers of a codestream borrow.
#[derive(Debug)]
pub(super) struct Borrowed<'a> {
    comments: Vec<GeneralEncodeComment<'a>>,
    tile_progressions: Vec<GeneralEncodeTileProgression<'a>>,
}

impl StreamOptions {
    /// Take the value of the option `name`, if it is one of these.
    pub(super) fn take(&mut self, name: &str, arguments: &mut Arguments) -> Result<bool, String> {
        match name {
            "--tile-size" => {
                let value = pair(&arguments.value(name)?, name)?;
                set(&mut self.tile_size, name, value)?;
            }
            "--tile-origin" => {
                let [x, y] = arguments.numbers(name)?;
                set(&mut self.tile_origin, name, (x, y))?;
            }
            "--tile-parts" => {
                let choices = [
                    ("resolution", GeneralEncodeTileParts::ByResolution),
                    ("component", GeneralEncodeTileParts::ByComponent),
                ];
                let value = choice(&arguments.value(name)?, name, &choices)?;
                set(&mut self.tile_parts, name, value)?;
            }
            "--progression" => {
                let value = progression(&arguments.value(name)?, name)?;
                set(&mut self.progression, name, value)?;
            }
            "--volume" => self.volumes.push(volume(&arguments.value(name)?, name)?),
            "--tile-volume" => {
                let value = arguments.value(name)?;
                let (tile, rest) = value.split_once(':').ok_or_else(|| {
                    format!("{name}: {value:?} is not a tile, a colon and a volume")
                })?;
                let (tile, volume) = (number(tile, name)?, volume(rest, name)?);
                match self.tile_volumes.binary_search_by_key(&tile, |each| each.0) {
                    Ok(at) => self.tile_volumes[at].1.push(volume),
                    Err(at) => self.tile_volumes.insert(at, (tile, vec![volume])),
                }
            }
            "--profile" => {
                let choices = [("cinema2k", Cinema::TwoK), ("cinema4k", Cinema::FourK)];
                let value = choice(&arguments.value(name)?, name, &choices)?;
                set(&mut self.cinema, name, value)?;
            }
            "--frame-rate" => {
                let value = arguments.value(name)?;
                let (frames, seconds) = value.split_once('/').unwrap_or((&value, "1"));
                let value = (number(frames, name)?, number(seconds, name)?);
                set(&mut self.frame_rate, name, value)?;
            }
            "--passes" => {
                let value = list(&arguments.value(name)?, |item| {
                    all(item, u8::MAX, |item| number(item, name))
                })?;
                self.set_layers(Layers::Passes(value))?;
            }
            "--bytes" => {
                let value = list(&arguments.value(name)?, |item| {
                    all(item, u64::MAX, |item| number(item, name))
                })?;
                self.set_layers(Layers::Bytes(value))?;
            }
            "--rate" => {
                let value = list(&arguments.value(name)?, |item| thousandths(item, name))?;
                self.set_layers(Layers::MillibitsPerSample(value))?;
            }
            "--psnr" => {
                let value = list(&arguments.value(name)?, |item| {
                    all(item, u32::MAX, |item| thousandths(item, name))
                })?;
                self.set_layers(Layers::PsnrMillidecibels(value))?;
            }
            "--sop" => set(&mut self.start_of_packet, name, ())?,
            "--eph" => set(&mut self.end_of_packet_header, name, ())?,
            "--tlm" => set(&mut self.tile_part_lengths, name, ())?,
            "--plt" => set(&mut self.packet_lengths, name, ())?,
            "--packet-headers" => {
                let choices = [
                    ("main", GeneralEncodePacketHeaders::MainHeader),
                    ("tile-parts", GeneralEncodePacketHeaders::TilePartHeaders),
                ];
                let value = choice(&arguments.value(name)?, name, &choices)?;
                set(&mut self.packet_headers, name, value)?;
            }
            "--comment" => {
                let text = latin(&arguments.value(name)?).ok_or_else(|| {
                    format!("{name}: a comment has the characters of ISO/IEC 8859-15 alone")
                })?;
                self.comments.push(Comment::Latin(text));
            }
            "--comment-file" => {
                let path = arguments.value(name)?.into();
                self.comments.push(Comment::File(path));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn set_layers(&mut self, layers: Layers) -> Result<(), String> {
        match self.layers.replace(layers) {
            None => Ok(()),
            Some(_) => Err(
                "only one of --passes, --bytes, --rate and --psnr may be given, once".to_owned(),
            ),
        }
    }

    /// Take the frame rate for a movie, which leaves it to a profile as well.
    pub(super) fn movie_rate(&mut self) -> Result<(u32, u32), String> {
        let rate = match self.cinema {
            Some(_) => self.frame_rate,
            None => self.frame_rate.take(),
        };
        match rate {
            None => Err("a Motion JPEG 2000 file needs a --frame-rate".to_owned()),
            Some((0, _) | (_, 0)) => {
                Err("--frame-rate: neither number of a movie's rate is 0".to_owned())
            }
            Some(rate) => Ok(rate),
        }
    }

    /// Refuse options that need another.
    pub(super) fn check(&self) -> Result<(), String> {
        match (self.cinema, self.frame_rate) {
            (Some(_), None) => Err("--profile needs a --frame-rate".to_owned()),
            (None, Some(_)) => {
                Err("--frame-rate is for a --profile or a Motion JPEG 2000 file".to_owned())
            }
            _ => Ok(()),
        }
    }

    /// The files that comments are read from.
    pub(super) fn files(&self) -> impl Iterator<Item = &Path> {
        self.comments.iter().filter_map(|comment| match comment {
            Comment::Latin(_) => None,
            Comment::File(path) => Some(path.as_path()),
        })
    }

    /// Read every comment's file in its place.
    pub(super) fn read_files(&self) -> Result<Vec<Vec<u8>>, String> {
        self.files().map(read_input).collect()
    }

    /// `options` with those of the command line.
    pub(super) fn apply(&self, mut options: GeneralEncodeOptions) -> GeneralEncodeOptions {
        if let Some((width, height)) = self.tile_size {
            options = options.with_tile_size(width, height);
        }
        if let Some((x, y)) = self.tile_origin {
            options = options.with_tile_origin(x, y);
        }
        if let Some(tile_parts) = self.tile_parts {
            options = options.with_tile_parts(tile_parts);
        }
        if let Some(progression) = self.progression {
            options = options.with_progression(progression);
        }
        if let (Some(cinema), Some((frames, seconds))) = (self.cinema, self.frame_rate) {
            let rate = GeneralEncodeFrameRate::new(frames, seconds);
            options = options.with_profile(match cinema {
                Cinema::TwoK => GeneralEncodeProfile::Cinema2k(rate),
                Cinema::FourK => GeneralEncodeProfile::Cinema4k(rate),
            });
        }
        options
    }

    /// The comments, with what [`Self::read_files`] gave, and the volumes of
    /// tiles.
    pub(super) fn borrowed<'a>(&'a self, files: &'a [Vec<u8>]) -> Borrowed<'a> {
        let mut files = files.iter();
        let comments = self.comments.iter().filter_map(|comment| match comment {
            Comment::Latin(text) => Some(GeneralEncodeComment::Latin(text)),
            Comment::File(_) => files.next().map(|data| GeneralEncodeComment::Binary(data)),
        });
        let tiles = self.tile_volumes.iter();
        Borrowed {
            comments: comments.collect(),
            tile_progressions: tiles
                .map(|(tile, volumes)| GeneralEncodeTileProgression::new(*tile, volumes))
                .collect(),
        }
    }

    pub(super) fn markers<'a>(&'a self, borrowed: &'a Borrowed<'a>) -> GeneralEncodeMarkers<'a> {
        let mut markers = GeneralEncodeMarkers::default()
            .with_progression_volumes(&self.volumes)
            .with_tile_progressions(&borrowed.tile_progressions)
            .with_start_of_packet(self.start_of_packet.is_some())
            .with_end_of_packet_header(self.end_of_packet_header.is_some())
            .with_tile_part_lengths(self.tile_part_lengths.is_some())
            .with_packet_lengths(self.packet_lengths.is_some())
            .with_comments(&borrowed.comments);
        if let Some(packet_headers) = self.packet_headers {
            markers = markers.with_packet_headers(packet_headers);
        }
        markers.with_quality_layers(match &self.layers {
            None => GeneralEncodeLayers::One,
            Some(Layers::Passes(passes)) => GeneralEncodeLayers::Passes(passes),
            Some(Layers::Bytes(bytes)) => GeneralEncodeLayers::Bytes(bytes),
            Some(Layers::MillibitsPerSample(rates)) => {
                GeneralEncodeLayers::MillibitsPerSample(rates)
            }
            Some(Layers::PsnrMillidecibels(ratios)) => {
                GeneralEncodeLayers::PsnrMillidecibels(ratios)
            }
        })
    }
}

/// `every` for `all`, which asks a layer for all there is, or else a number.
fn all<T>(
    value: &str,
    every: T,
    number: impl FnOnce(&str) -> Result<T, String>,
) -> Result<T, String> {
    if value == "all" {
        Ok(every)
    } else {
        number(value)
    }
}

fn progression(value: &str, name: &str) -> Result<ProgressionOrder, String> {
    choice(&value.to_ascii_lowercase(), name, &PROGRESSIONS)
}

/// `PROGRESSION[,resolutions=A-B][,components=A-B][,layers=N]`.
fn volume(value: &str, name: &str) -> Result<GeneralEncodeVolume, String> {
    let mut parts = value.split(',');
    let order = progression(parts.next().unwrap_or_default(), name)?;
    let mut volume = GeneralEncodeVolume::new(order);
    let (mut resolutions, mut components, mut layers) = (None, None, None);
    for part in parts {
        let (kind, value) = part.split_once('=').unwrap_or((part, ""));
        let within = format!("{name}: {kind}");
        match kind {
            "resolutions" => {
                let (first, last) = range::<u8>(value, &within)?;
                set(&mut resolutions, &within, ())?;
                volume = volume.with_resolutions(first, last.saturating_add(1));
            }
            "components" => {
                let (first, last) = range::<u16>(value, &within)?;
                set(&mut components, &within, ())?;
                volume = volume.with_components(first, last.saturating_add(1));
            }
            "layers" => {
                let count = number(value, &within)?;
                set(&mut layers, &within, ())?;
                volume = volume.with_end_layer(count);
            }
            _ => {
                return Err(format!(
                    "{name}: {part:?} is not resolutions=A-B, components=A-B or layers=N"
                ));
            }
        }
    }
    Ok(volume)
}

/// Text in ISO/IEC 8859-15, which has eight characters that Unicode puts
/// elsewhere in place of eight of its first 256.
fn latin(text: &str) -> Option<Vec<u8>> {
    const MOVED: [(char, u8); 8] = [
        ('\u{20ac}', 0xa4),
        ('\u{160}', 0xa6),
        ('\u{161}', 0xa8),
        ('\u{17d}', 0xb4),
        ('\u{17e}', 0xb8),
        ('\u{152}', 0xbc),
        ('\u{153}', 0xbd),
        ('\u{178}', 0xbe),
    ];
    text.chars()
        .map(|character| {
            let moved = MOVED.iter().find(|(each, _)| *each == character);
            moved.map(|(_, byte)| *byte).or_else(|| {
                u8::try_from(character)
                    .ok()
                    .filter(|byte| MOVED.iter().all(|(_, moved)| moved != byte))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arguments::Argument;

    fn options(line: &[&str]) -> Result<StreamOptions, String> {
        let mut arguments = Arguments::new(line.iter().map(Into::into).collect());
        let mut options = StreamOptions::default();
        while let Some(argument) = arguments.next()? {
            let Argument::Option(name) = argument else {
                panic!("{argument:?}");
            };
            assert!(options.take(&name, &mut arguments)?, "{name}");
        }
        options.check()?;
        Ok(options)
    }

    #[test]
    fn the_options_of_the_codestream_are_taken() {
        let base = GeneralEncodeOptions::default();
        assert_eq!(options(&[]).unwrap().apply(base), base);
        let line = [
            "--tile-size=128x64",
            "--tile-origin",
            "3,4",
            "--tile-parts=resolution",
            "--progression",
            "RPCL",
        ];
        assert_eq!(
            options(&line).unwrap().apply(base),
            base.with_tile_size(128, 64)
                .with_tile_origin(3, 4)
                .with_tile_parts(GeneralEncodeTileParts::ByResolution)
                .with_progression(ProgressionOrder::Rpcl)
        );
        for (line, profile) in [
            (
                ["--profile=cinema2k", "--frame-rate=24"],
                GeneralEncodeProfile::Cinema2k(GeneralEncodeFrameRate::new(24, 1)),
            ),
            (
                ["--profile=cinema4k", "--frame-rate=24000/1001"],
                GeneralEncodeProfile::Cinema4k(GeneralEncodeFrameRate::new(24000, 1001)),
            ),
        ] {
            let options = options(&line).unwrap().apply(base);
            assert_eq!(options, base.with_profile(profile));
        }
    }

    #[test]
    fn every_marker_is_asked_for() {
        let none = options(&[]).unwrap();
        assert_eq!(
            none.markers(&none.borrowed(&[])),
            GeneralEncodeMarkers::default()
        );
        let options = options(&[
            "--sop",
            "--eph",
            "--tlm",
            "--plt",
            "--packet-headers=main",
            "--comment=na\u{ef}ve \u{20ac}",
            "--comment-file=c",
            "--volume=lrcp,layers=2",
            "--volume=cprl,resolutions=1-2,components=0",
            "--tile-volume=3:rlcp",
            "--tile-volume=1:pcrl,resolutions=0",
            "--tile-volume=3:lrcp,components=1-65535",
        ])
        .unwrap();
        assert_eq!(options.files().collect::<Vec<_>>(), [Path::new("c")]);
        let first = [
            GeneralEncodeVolume::new(ProgressionOrder::Lrcp).with_end_layer(2),
            GeneralEncodeVolume::new(ProgressionOrder::Cprl)
                .with_resolutions(1, 3)
                .with_components(0, 1),
        ];
        let one = [GeneralEncodeVolume::new(ProgressionOrder::Pcrl).with_resolutions(0, 1)];
        let three = [
            GeneralEncodeVolume::new(ProgressionOrder::Rlcp),
            GeneralEncodeVolume::new(ProgressionOrder::Lrcp).with_components(1, 65535),
        ];
        let files = [vec![1, 2]];
        assert_eq!(
            options.markers(&options.borrowed(&files)),
            GeneralEncodeMarkers::default()
                .with_start_of_packet(true)
                .with_end_of_packet_header(true)
                .with_tile_part_lengths(true)
                .with_packet_lengths(true)
                .with_packet_headers(GeneralEncodePacketHeaders::MainHeader)
                .with_comments(&[
                    GeneralEncodeComment::Latin(b"na\xefve \xa4"),
                    GeneralEncodeComment::Binary(&[1, 2]),
                ])
                .with_progression_volumes(&first)
                .with_tile_progressions(&[
                    GeneralEncodeTileProgression::new(1, &one),
                    GeneralEncodeTileProgression::new(3, &three),
                ])
        );
    }

    #[test]
    fn layers_are_given_one_way() {
        for (line, layers) in [
            (
                "--passes=1,10,all",
                GeneralEncodeLayers::Passes(&[1, 10, 255]),
            ),
            (
                "--bytes=5000000000,all",
                GeneralEncodeLayers::Bytes(&[5_000_000_000, u64::MAX]),
            ),
            (
                "--rate=0.125,2",
                GeneralEncodeLayers::MillibitsPerSample(&[125, 2000]),
            ),
            (
                "--psnr=30,42.5,all",
                GeneralEncodeLayers::PsnrMillidecibels(&[30_000, 42_500, u32::MAX]),
            ),
        ] {
            let options = options(&[line]).unwrap();
            let borrowed = options.borrowed(&[]);
            assert_eq!(options.markers(&borrowed).quality_layers, layers);
        }
    }

    #[test]
    fn text_has_the_characters_of_its_encoding() {
        assert_eq!(latin("\u{0}~\u{ff}"), Some(vec![0, 0x7e, 0xff]));
        assert_eq!(latin("\u{160}\u{178}"), Some(vec![0xa6, 0xbe]));
        // The currency sign, which the euro sign displaced, and a letter that
        // has no place.
        assert_eq!(latin("\u{a4}"), None);
        assert_eq!(latin("\u{101}"), None);
    }

    #[test]
    fn values_out_of_place_are_refused() {
        for (line, message) in [
            (&["--tile-size=1"][..], "with an x"),
            (&["--tile-origin=1"], "2 numbers"),
            (&["--tile-parts=layer"], "is not one of"),
            (&["--progression=lcrp"], "is not one of lrcp"),
            (&["--volume="], "is not one of lrcp"),
            (&["--volume=lrcp,"], "is not resolutions=A-B"),
            (&["--volume=lrcp,layers"], "not a whole number"),
            (&["--volume=lrcp,layers=1,layers=2"], "given twice"),
            (&["--volume=lrcp,resolutions=2-1"], "ends before"),
            (&["--volume=lrcp,resolutions=256"], "not a whole number"),
            (&["--tile-volume=lrcp"], "a colon"),
            (&["--tile-volume=65536:lrcp"], "not a whole number"),
            (&["--profile=imf"], "is not one of"),
            (&["--profile=cinema2k"], "--frame-rate"),
            (&["--frame-rate=24"], "--profile"),
            (&["--profile=cinema2k", "--frame-rate=24/"], "whole number"),
            (&["--passes=256"], "not a whole number"),
            (&["--rate=all"], "three decimals"),
            (&["--psnr=40.1234"], "three decimals"),
            (&["--bytes=1", "--rate=1"], "only one of"),
            (&["--sop", "--sop"], "given twice"),
            (&["--packet-headers=packet"], "is not one of"),
            (&["--comment=\u{3b1}"], "8859-15"),
        ] {
            let error = options(line).unwrap_err();
            assert!(error.contains(message), "{line:?}: {error}");
        }
    }
}
