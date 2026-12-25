// Project-authored Motion JPEG 2000 files, shared through `include!` by the
// tests and fixture generators of the bindings. The facade's `Mj2Writer` writes
// the whole ones, from the calls that each film lists, so that a binding can make
// the same calls and compare the bytes. Those that are read alone are the same
// files with a box added or bytes changed by hand (ISO/IEC 15444-3 and ISO/IEC
// 14496-12).

/// A file, and its name.
pub struct Mj2Fixture {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

/// The calls that write a file.
pub struct Mj2Film {
    pub name: &'static str,
    pub timescale: u32,
    pub creation_time: u64,
    pub matrix: Option<emuella_j2k::Mj2Matrix>,
    pub volume: Option<i16>,
    pub steps: Vec<Mj2Step>,
}

/// A call. Tracks have the numbers from 1 on, in the order in which they are
/// added.
pub enum Mj2Step {
    Video(Box<Mj2VideoStep>),
    Audio(Mj2AudioStep),
    Frame {
        track: u32,
        codestreams: Vec<Vec<u8>>,
        duration: u32,
    },
    Encode {
        track: u32,
        picture: Mj2Still,
        duration: u32,
    },
    Sound {
        track: u32,
        samples: Vec<u8>,
    },
    Edits {
        track: u32,
        edits: Vec<emuella_j2k::Mj2Edit>,
    },
}

/// The options of any track.
#[derive(Clone, Copy)]
pub struct Mj2Place {
    pub enabled: bool,
    pub in_movie: bool,
    pub alternate_group: i16,
    pub language: [u8; 3],
}

const MJ2_PLACE: Mj2Place = Mj2Place {
    enabled: true,
    in_movie: true,
    alternate_group: 0,
    language: *b"und",
};

/// The options of a track of frames. Without a value, a caller says nothing.
#[derive(Clone)]
pub struct Mj2VideoStep {
    pub timescale: u32,
    /// Colour, palette, channels and resolution.
    pub file: emuella_j2k::FileWriteOptions<'static>,
    pub fields: emuella_j2k::Mj2FieldCoding,
    pub original_format: Option<emuella_j2k::Mj2OriginalFormat>,
    pub graphics_mode: Option<(emuella_j2k::Mj2GraphicsMode, [u16; 3])>,
    pub pixel_aspect_ratio: Option<(u32, u32)>,
    pub clean_aperture: Option<emuella_j2k::Mj2CleanAperture>,
    pub display_size: Option<(u32, u32)>,
    pub matrix: Option<emuella_j2k::Mj2Matrix>,
    pub layer: i16,
    pub place: Mj2Place,
}

/// The options of a track of audio.
#[derive(Clone)]
pub struct Mj2AudioStep {
    pub encoding: emuella_j2k::Mj2AudioEncoding,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub sample_rate: u32,
    pub balance: i16,
    pub volume: Option<i16>,
    pub place: Mj2Place,
}

/// A picture of 8-bit samples to encode, with one decomposition level.
#[derive(Clone)]
pub struct Mj2Still {
    pub width: u32,
    pub height: u32,
    /// The separations of each component's samples, and the samples.
    pub planes: Vec<(u8, u8, Vec<u8>)>,
}

impl Mj2Still {
    /// A picture of `sampling.len()` components that differ, of which `number`
    /// is one of many.
    pub fn new(width: u32, height: u32, sampling: &[(u8, u8)], number: u32) -> Self {
        let planes = sampling.iter().enumerate().map(|(component, &(across, down))| {
            let columns = width.div_ceil(across.into());
            let rows = height.div_ceil(down.into());
            let samples = (0..rows).flat_map(|y| (0..columns).map(move |x| (x, y)));
            let samples = samples
                .map(|(x, y)| (component as u32 * 71 + number * 37 + x * 19 + y * 43 + x * y) as u8);
            (across, down, samples.collect())
        });
        let planes = planes.collect();
        Self {
            width,
            height,
            planes,
        }
    }

    pub fn components(&self) -> Vec<emuella_j2k::GeneralEncodeComponent<'_>> {
        let planes = self.planes.iter().map(|(across, down, samples)| {
            let stride = self.width.div_ceil((*across).into()) as usize;
            emuella_j2k::GeneralEncodeComponent::new(8, false, samples, stride)
                .with_separation(*across, *down)
        });
        planes.collect()
    }

    pub fn options() -> emuella_j2k::GeneralEncodeOptions {
        emuella_j2k::GeneralEncodeOptions::default().with_decomposition_levels(1)
    }

    pub fn encode(&self) -> Vec<u8> {
        let components = self.components();
        let image = emuella_j2k::GeneralEncodeImage::new(self.width, self.height, &components);
        emuella_j2k::encode_general(&image, &Self::options()).unwrap()
    }

    /// The lines of one field: every other one from `first`.
    pub fn field(&self, first: usize) -> Self {
        let mut field = self.clone();
        field.height = (self.height - first as u32).div_ceil(2);
        for (across, _, samples) in &mut field.planes {
            let stride = self.width.div_ceil((*across).into()) as usize;
            let lines = samples.chunks(stride).skip(first).step_by(2);
            *samples = lines.collect::<Vec<_>>().concat();
        }
        field
    }
}

impl Mj2Place {
    fn options(&self) -> emuella_j2k::Mj2TrackOptions {
        emuella_j2k::Mj2TrackOptions::new()
            .with_enabled(self.enabled)
            .with_in_movie(self.in_movie)
            .with_alternate_group(self.alternate_group)
            .with_language(self.language)
    }
}

impl Mj2VideoStep {
    fn new(color: emuella_j2k::FileColor<'static>) -> Self {
        Self {
            timescale: 25_000,
            file: emuella_j2k::FileWriteOptions::new(emuella_j2k::FileFormat::Jp2, color),
            fields: emuella_j2k::Mj2FieldCoding::Whole,
            original_format: None,
            graphics_mode: None,
            pixel_aspect_ratio: None,
            clean_aperture: None,
            display_size: None,
            matrix: None,
            layer: 0,
            place: MJ2_PLACE,
        }
    }

    fn options(&self) -> emuella_j2k::Mj2VideoOptions<'static> {
        let mut options = emuella_j2k::Mj2VideoOptions::new(self.timescale, self.file.color)
            .with_channels(self.file.channels)
            .with_fields(self.fields)
            .with_layer(self.layer)
            .with_track(self.place.options());
        if let Some(palette) = self.file.palette {
            options = options.with_palette(palette);
        }
        if let Some(resolution) = self.file.resolution {
            options = options.with_resolution(resolution);
        }
        if let Some(format) = self.original_format {
            options = options.with_original_format(format);
        }
        if let Some((mode, opcolor)) = self.graphics_mode {
            options = options.with_graphics_mode(mode, opcolor);
        }
        if let Some((horizontal, vertical)) = self.pixel_aspect_ratio {
            let ratio = emuella_j2k::Mj2PixelAspectRatio::new(horizontal, vertical);
            options = options.with_pixel_aspect_ratio(ratio);
        }
        if let Some(aperture) = self.clean_aperture {
            options = options.with_clean_aperture(aperture);
        }
        if let Some((width, height)) = self.display_size {
            options = options.with_display_size(width, height);
        }
        if let Some(matrix) = self.matrix {
            options = options.with_matrix(matrix);
        }
        options
    }
}

impl Mj2AudioStep {
    fn new(encoding: emuella_j2k::Mj2AudioEncoding, channels: u16, bits: u16, rate: u32) -> Self {
        Self {
            encoding,
            channels,
            bits_per_sample: bits,
            sample_rate: rate,
            balance: 0,
            volume: None,
            place: MJ2_PLACE,
        }
    }

    fn options(&self) -> emuella_j2k::Mj2AudioOptions {
        let options = emuella_j2k::Mj2AudioOptions::new(
            self.encoding,
            self.channels,
            self.bits_per_sample,
            self.sample_rate,
        )
        .with_balance(self.balance)
        .with_track(self.place.options());
        match self.volume {
            Some(volume) => options.with_volume(volume),
            None => options,
        }
    }
}

impl Mj2Film {
    fn new(name: &'static str, steps: Vec<Mj2Step>) -> Self {
        Self {
            name,
            timescale: 1000,
            creation_time: 0,
            matrix: None,
            volume: None,
            steps,
        }
    }

    /// What the facade writes with these calls, or the first refusal.
    pub fn write(&self) -> Result<Vec<u8>, emuella_j2k::J2kError> {
        let mut options =
            emuella_j2k::Mj2WriteOptions::new(self.timescale).with_creation_time(self.creation_time);
        if let Some(matrix) = self.matrix {
            options = options.with_matrix(matrix);
        }
        if let Some(volume) = self.volume {
            options = options.with_volume(volume);
        }
        let mut file = Vec::new();
        let mut writer = emuella_j2k::Mj2Writer::new(&mut file, &options)?;
        for step in &self.steps {
            match step {
                Mj2Step::Video(video) => {
                    writer.add_video_track(&video.options())?;
                }
                Mj2Step::Audio(audio) => {
                    writer.add_audio_track(&audio.options())?;
                }
                Mj2Step::Frame {
                    track,
                    codestreams,
                    duration,
                } => {
                    let codestreams: Vec<_> = codestreams.iter().map(Vec::as_slice).collect();
                    writer.write_frame(&mut file, *track, &codestreams, *duration)?;
                }
                Mj2Step::Encode {
                    track,
                    picture,
                    duration,
                } => {
                    let components = picture.components();
                    writer.encode_frame(
                        &mut file,
                        *track,
                        &emuella_j2k::GeneralEncodeImage::new(
                            picture.width,
                            picture.height,
                            &components,
                        ),
                        &Mj2Still::options(),
                        &emuella_j2k::GeneralEncodeMarkers::default(),
                        &emuella_j2k::GeneralEncodeControl::default(),
                        *duration,
                    )?;
                }
                Mj2Step::Sound { track, samples } => {
                    writer.write_audio(&mut file, *track, samples)?;
                }
                Mj2Step::Edits { track, edits } => writer.set_edits(*track, edits)?,
            }
        }
        writer.finish(&mut file)?;
        Ok(file)
    }
}

const MJ2_ONE_GRID: [(u8, u8); 4] = [(1, 1); 4];

fn mj2_frame(track: u32, codestreams: Vec<Vec<u8>>, duration: u32) -> Mj2Step {
    Mj2Step::Frame {
        track,
        codestreams,
        duration,
    }
}

/// Two grey pictures, and nothing that has to be said.
fn mj2_plain() -> Mj2Film {
    let still = |number| Mj2Still::new(7, 5, &MJ2_ONE_GRID[..1], number).encode();
    Mj2Film::new(
        "plain",
        vec![
            Mj2Step::Video(Mj2VideoStep::new(emuella_j2k::FileColor::Grayscale).into()),
            mj2_frame(1, vec![still(1)], 1000),
            mj2_frame(1, vec![still(2)], 1000),
            mj2_frame(1, vec![still(1)], 500),
        ],
    )
}

/// Every option of a film, colour with opacity, two tracks of audio, and edits.
fn mj2_described() -> Mj2Film {
    use emuella_j2k::{
        FileChannelDefinition, FileColor, GridResolution, Mj2AudioEncoding, Mj2CleanAperture,
        Mj2Edit, Mj2EditContent, Mj2GraphicsMode, Mj2Matrix, Mj2OriginalFieldOrder,
        Mj2OriginalFormat, ResolutionInfo,
    };
    const BLUE_FIRST: &[FileChannelDefinition] = &[
        FileChannelDefinition::color(0, 3),
        FileChannelDefinition::color(1, 2),
        FileChannelDefinition::color(2, 1),
        FileChannelDefinition::opacity(3),
    ];
    let still = |number| Mj2Still::new(9, 6, &MJ2_ONE_GRID, number);
    let mut video = Mj2VideoStep::new(FileColor::Srgb);
    video.timescale = 24_000;
    video.file = video
        .file
        .with_channels(BLUE_FIRST)
        .with_resolution(ResolutionInfo::new(
            Some(GridResolution::new((4000, 1, 0), (2000, 1, 0))),
            Some(GridResolution::new((50, 1, 2), (1, 2, 4))),
        ));
    video.original_format = Some(Mj2OriginalFormat::TwoFields(Mj2OriginalFieldOrder::TopLater));
    video.graphics_mode = Some((Mj2GraphicsMode::Copy, [0; 3]));
    video.pixel_aspect_ratio = Some((8, 9));
    video.clean_aperture = Some(Mj2CleanAperture::new([[15, 2], [5, 1]], [(-1, 4), (1, 2)]));
    video.display_size = Some((640 << 16, 360 << 16 | 0x8000));
    video.matrix = Some(Mj2Matrix::new([0, 0x1_0000, -0x1_0000, 0], [0x24_0000, -5]));
    video.layer = -3;
    video.place = Mj2Place {
        language: *b"mri",
        ..MJ2_PLACE
    };
    let mut voice = Mj2AudioStep::new(Mj2AudioEncoding::OffsetBinary, 1, 8, 8000);
    voice.place = Mj2Place {
        in_movie: false,
        alternate_group: 4,
        language: *b"eng",
        ..MJ2_PLACE
    };
    let mut music = Mj2AudioStep::new(Mj2AudioEncoding::TwosComplement, 2, 16, 44_100);
    music.balance = 0x30;
    music.volume = Some(0x60);
    music.place = Mj2Place {
        enabled: false,
        alternate_group: 4,
        ..MJ2_PLACE
    };
    let sound = |track, count: u8| Mj2Step::Sound {
        track,
        samples: (0..count).map(|one| one.wrapping_mul(53)).collect(),
    };
    let mut film = Mj2Film::new(
        "described",
        vec![
            Mj2Step::Video(video.into()),
            Mj2Step::Audio(voice),
            mj2_frame(1, vec![still(1).encode()], 1001),
            sound(2, 11),
            Mj2Step::Audio(music),
            sound(3, 12),
            Mj2Step::Encode {
                track: 1,
                picture: still(2),
                duration: 1001,
            },
            sound(2, 6),
            sound(3, 24),
            mj2_frame(1, vec![still(3).encode()], 2002),
            Mj2Step::Edits {
                track: 1,
                edits: vec![
                    Mj2Edit::new(20, Mj2EditContent::Empty),
                    Mj2Edit::new(70, Mj2EditContent::Media(700)),
                    Mj2Edit::new(45, Mj2EditContent::Dwell(2500)),
                ],
            },
        ],
    );
    // A time that needs more than 32 bits.
    film.creation_time = 0x1_2345_6789;
    film.timescale = 600;
    film.matrix = Some(Mj2Matrix::new([0x1_8000, 0, 0, 0x8000], [7, 0]));
    film.volume = Some(0x90);
    film
}

/// Frames of two fields, given and encoded, with chroma of half the columns and
/// lines.
fn mj2_fields() -> Mj2Film {
    use emuella_j2k::{FileColor, Mj2FieldCoding, Mj2FieldOrder};
    let sampling = [(1, 1), (2, 2), (2, 2)];
    let still = |number| Mj2Still::new(8, 8, &sampling, number);
    let mut video = Mj2VideoStep::new(FileColor::Sycc);
    video.fields = Mj2FieldCoding::TwoFields(Mj2FieldOrder::BottomFirst);
    let fields = [1, 0].map(|first| still(1).field(first).encode());
    Mj2Film::new(
        "fields",
        vec![
            Mj2Step::Video(video.into()),
            mj2_frame(1, fields.into(), 1000),
            Mj2Step::Encode {
                track: 1,
                picture: still(2),
                duration: 1000,
            },
        ],
    )
}

/// A palette, fields whose order is not known, and a second track without them.
fn mj2_palette() -> Mj2Film {
    use emuella_j2k::{
        FileChannelSource, FileColor, FilePalette, Mj2FieldCoding, Mj2FieldOrder,
        Mj2GraphicsMode, SampleFormat,
    };
    let columns = [SampleFormat::U8; 3];
    let values: Vec<_> = (0..256).flat_map(|n| [n, 255 - n, n / 2 + 100]).collect();
    let channels = [0, 1, 2].map(|column| FileChannelSource::Palette {
        component: 0,
        column,
    });
    let mut video = Mj2VideoStep::new(FileColor::Srgb);
    // The tests that write this run once or a few times in a process.
    video.file.palette = Some(FilePalette::new(
        Box::leak(Box::new(columns)),
        values.leak(),
        Box::leak(Box::new(channels)),
    ));
    video.fields = Mj2FieldCoding::TwoFields(Mj2FieldOrder::Unknown);
    let mut whole = video.clone();
    whole.fields = Mj2FieldCoding::Whole;
    whole.graphics_mode = Some((Mj2GraphicsMode::Transparent, [0, 0x8000, 0xffff]));
    whole.place.in_movie = false;
    let still = |number| Mj2Still::new(5, 7, &MJ2_ONE_GRID[..1], number);
    Mj2Film::new(
        "palette",
        vec![
            Mj2Step::Video(video.into()),
            Mj2Step::Video(whole.into()),
            mj2_frame(1, [0, 1].map(|first| still(4).field(first).encode()).into(), 700),
            Mj2Step::Encode {
                track: 2,
                picture: still(5),
                duration: 900,
            },
        ],
    )
}

/// The colours of an ICC profile.
fn mj2_profile(profile: &[u8]) -> Mj2Film {
    let color = emuella_j2k::FileColor::RestrictedIccProfile(profile.to_vec().leak());
    let mut video = Mj2VideoStep::new(color);
    video.original_format = Some(emuella_j2k::Mj2OriginalFormat::Whole);
    let still = Mj2Still::new(4, 3, &MJ2_ONE_GRID[..1], 6);
    Mj2Film::new(
        "profile",
        vec![Mj2Step::Video(video.into()), mj2_frame(1, vec![still.encode()], 1)],
    )
}

/// Every film that a binding writes. `profile` is an ICC profile of one grey
/// channel that a JP2 file may have.
pub fn mj2_films(profile: &[u8]) -> Vec<Mj2Film> {
    vec![
        mj2_plain(),
        mj2_described(),
        mj2_fields(),
        mj2_palette(),
        mj2_profile(profile),
    ]
}

fn mj2_word(file: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(*file[at..].first_chunk().unwrap())
}

/// Where each box of a path begins, from the movie box, which is the last of a
/// file, inwards. Each is the one of its kind after `skipped` others.
fn mj2_find(file: &[u8], path: &[(&[u8; 4], usize)]) -> Vec<usize> {
    let mut from = 0;
    let mut found = Vec::new();
    for &(kind, mut skipped) in path {
        let mut at = from;
        while &file[at + 4..at + 8] != kind || skipped != 0 {
            skipped -= usize::from(&file[at + 4..at + 8] == kind);
            at += mj2_word(file, at) as usize;
        }
        found.push(at);
        // The fields before the boxes that a box holds.
        from = at
            + match kind {
                b"stsd" => 16,
                b"mjp2" => 86,
                _ => 8,
            };
    }
    found
}

/// The file with `added` at the end of the last box of a path.
fn mj2_add(mut file: Vec<u8>, path: &[(&[u8; 4], usize)], added: &[u8]) -> Vec<u8> {
    let found = mj2_find(&file, path);
    let end = found[found.len() - 1] + mj2_word(&file, found[found.len() - 1]) as usize;
    for at in found {
        let length = mj2_word(&file, at) + added.len() as u32;
        file[at..at + 4].copy_from_slice(&length.to_be_bytes());
    }
    file.splice(end..end, added.iter().copied());
    file
}

fn mj2_box(kind: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let length = (contents.len() as u32 + 8).to_be_bytes();
    [&length[..], kind, contents].concat()
}

const MJ2_TABLES: [(&[u8; 4], usize); 5] =
    [(b"moov", 0), (b"trak", 0), (b"mdia", 0), (b"minf", 0), (b"stbl", 0)];

/// The plain film, with each frame shown later than it is decoded.
fn mj2_reordered(plain: &[u8]) -> Vec<u8> {
    let entries = [0, 3, 1, 2000, 1, 3000, 1, 500].map(u32::to_be_bytes);
    mj2_add(plain.to_vec(), &MJ2_TABLES, &mj2_box(b"ctts", &entries.concat()))
}

/// Three frames at 30 000 units a second. The last has a start but no end.
fn mj2_no_end(plain: &[u8]) -> Vec<u8> {
    let mut file = plain.to_vec();
    let media = mj2_find(plain, &[&MJ2_TABLES[..3], &[(b"mdhd", 0)]].concat())[3];
    let times = mj2_find(plain, &[&MJ2_TABLES[..], &[(b"stts", 0)]].concat())[5];
    file[media + 20..media + 24].copy_from_slice(&30_000_u32.to_be_bytes());
    file[times + 20..times + 24].copy_from_slice(&1001_u32.to_be_bytes());
    file[times + 28..times + 32].copy_from_slice(&0_u32.to_be_bytes());
    file
}

/// One frame whose sample leaves out the start of its codestream, which the
/// sample entry has instead, with profiles and the place of chroma.
fn mj2_prefixed() -> Vec<u8> {
    const LEFT_OUT: usize = 11;
    let codestream = Mj2Still::new(7, 5, &MJ2_ONE_GRID[..1], 9).encode();
    let video = Mj2VideoStep::new(emuella_j2k::FileColor::Grayscale);
    let steps = vec![
        Mj2Step::Video(video.into()),
        mj2_frame(1, vec![codestream.clone()], 40),
    ];
    let mut file = Mj2Film::new("prefixed", steps).write().unwrap();
    let mut tables = MJ2_TABLES.to_vec();
    // The sample is all but its first bytes, with a new header over those.
    let mut change = |kind, skipped, by: i64| {
        tables.push((kind, 0));
        let at = mj2_find(&file, &tables)[5] + skipped;
        tables.pop();
        let value = i64::from(mj2_word(&file, at)) + by;
        file[at..at + 4].copy_from_slice(&(value as u32).to_be_bytes());
        value as usize
    };
    change(b"stsz", 12, -(LEFT_OUT as i64));
    let sample = change(b"stco", 16, LEFT_OUT as i64);
    let rest = mj2_box(b"jp2c", &codestream[LEFT_OUT..]);
    file[sample..sample + rest.len()].copy_from_slice(&rest);
    let entry = [&MJ2_TABLES[..], &[(b"stsd", 0), (b"mjp2", 0)]].concat();
    for (kind, contents) in [
        (b"jp2x", &codestream[..LEFT_OUT]),
        (b"jp2p", b"\0\0\0\0mjp2none"),
        (b"jsub", &[2, 1, 0, 3]),
    ] {
        file = mj2_add(file, &entry, &mj2_box(kind, contents));
    }
    file
}

/// The described film with a track of an encoding that is not read, one of a
/// kind that is not read, and a frame that is damaged.
fn mj2_other(described: &[u8]) -> Vec<u8> {
    let mut file = described.to_vec();
    let track = |index, more: &[(&'static [u8; 4], usize)]| {
        let track: [(&[u8; 4], usize); 3] = [(b"moov", 0), (b"trak", index), (b"mdia", 0)];
        [&track[..], more].concat()
    };
    let entry = track(1, &[(b"minf", 0), (b"stbl", 0), (b"stsd", 0), (b"raw ", 0)]);
    let entry = mj2_find(&file, &entry)[6];
    file[entry + 4..entry + 8].copy_from_slice(b"ulaw");
    let handler = mj2_find(&file, &track(2, &[(b"hdlr", 0)]))[3];
    file[handler + 16..handler + 20].copy_from_slice(b"hint");
    let offsets = track(0, &[(b"minf", 0), (b"stbl", 0), (b"stco", 0)]);
    let second = mj2_word(&file, mj2_find(&file, &offsets)[5] + 20) as usize;
    // Beyond the box header and the first two markers.
    file[second + 14] ^= 0xff;
    file
}

/// Files that are not read, and one that has a still image too.
fn mj2_refused(plain: &[u8]) -> Vec<Mj2Fixture> {
    let changed = |at: usize, bytes: &[u8]| {
        let mut file = plain.to_vec();
        file[at..at + bytes.len()].copy_from_slice(bytes);
        file
    };
    let movie = mj2_find(plain, &[(b"moov", 0)])[0];
    let sizes = mj2_find(plain, &[&MJ2_TABLES[..], &[(b"stsz", 0)]].concat())[5];
    let entry = mj2_find(plain, &[&MJ2_TABLES[..], &[(b"stsd", 0), (b"mjp2", 0)]].concat())[6];
    let fragments = mj2_add(plain.to_vec(), &[(b"moov", 0)], &mj2_box(b"mvex", &[]));
    [
        ("cut", plain[..plain.len() - 9].to_vec()),
        ("empty", Vec::new()),
        ("encrypted", changed(entry + 4, b"encv")),
        ("fragments", fragments),
        ("many_samples", changed(sizes + 16, &[0xff; 4])),
        ("no_movie", plain[..movie].to_vec()),
        ("still_image", Mj2Still::new(3, 3, &MJ2_ONE_GRID[..1], 0).encode()),
    ]
    .map(|(name, bytes)| Mj2Fixture { name, bytes })
    .into()
}

/// Every file that a binding reads, those of `mj2_films` first and under their
/// names.
pub fn mj2_fixtures(profile: &[u8]) -> Vec<Mj2Fixture> {
    let films = mj2_films(profile).into_iter().map(|film| Mj2Fixture {
        name: film.name,
        bytes: film.write().unwrap(),
    });
    let mut files: Vec<_> = films.collect();
    let changed = [
        ("no_end", mj2_no_end(&files[0].bytes)),
        ("other", mj2_other(&files[1].bytes)),
        ("prefixed", mj2_prefixed()),
        ("reordered", mj2_reordered(&files[0].bytes)),
    ];
    let refused = mj2_refused(&files[0].bytes);
    files.extend(changed.map(|(name, bytes)| Mj2Fixture { name, bytes }));
    files.extend(refused);
    files
}
