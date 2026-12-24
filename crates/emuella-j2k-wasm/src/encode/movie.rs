//! Writing Motion JPEG 2000 files from JavaScript, a frame or a run of audio at
//! a time. The caller keeps the file: each call gives its next bytes.

use std::cell::RefCell;
use std::mem;

use emuella_j2k::{
    J2kError, Mj2AudioEncoding, Mj2AudioOptions, Mj2CleanAperture, Mj2Edit, Mj2EditContent,
    Mj2FieldCoding, Mj2FieldOrder, Mj2GraphicsMode, Mj2Matrix, Mj2OriginalFieldOrder,
    Mj2OriginalFormat, Mj2PixelAspectRatio, Mj2TrackOptions, Mj2VideoOptions, Mj2WriteOptions,
    Mj2Writer as Writer,
};
use js_sys::JsString;
use wasm_bindgen::prelude::*;

use super::file::{Color, Palette, channels, resolutions};
use super::parameters::{Encoding, WIDTH_HEIGHT};
use super::samples::Picture;
use super::{coded, guard, input, output};
use crate::errors::{codec, invalid};
use crate::fields::{Fields, list, narrow, narrow_signed};

/// The most edits, and the most codestreams of a frame. The facade takes two of
/// those at most.
const MAX_EDITS: u32 = 1 << 20;
const MAX_CODESTREAMS: u32 = 16;

const TRACK_NAMES: [&str; 4] = ["enabled", "inMovie", "alternateGroup", "language"];

/// A file that is being written.
struct Open {
    writer: Writer<'static>,
    /// Its bytes that no call has given yet: the start of the file until the
    /// first one, and then none.
    start: Vec<u8>,
}

impl Open {
    /// The next bytes of the file, after `work` has added to them. A refusal
    /// adds none.
    fn append(
        &mut self,
        work: impl FnOnce(&mut Writer<'static>, &mut Vec<u8>) -> Result<(), J2kError>,
    ) -> Result<Vec<u8>, J2kError> {
        work(&mut self.writer, &mut self.start)?;
        Ok(mem::take(&mut self.start))
    }
}

/// Writes a Motion JPEG 2000 file a frame or a run of audio at a time.
///
/// `writeFrame`, `encodeFrame`, `writeAudio` and `finish` each give the next
/// bytes of the file, which is all of them one after the other, those of
/// `finish` included. The writer keeps where each sample is, and no frame. A
/// call that is refused adds nothing, and the writer can go on.
#[wasm_bindgen]
pub struct Mj2Writer {
    /// `None` once bytes of the file are lost.
    open: RefCell<Option<Open>>,
}

impl Mj2Writer {
    /// Run `work` on the file.
    fn with<T>(&self, work: impl FnOnce(&mut Open) -> Result<T, JsValue>) -> Result<T, JsValue> {
        let mut open = self
            .open
            .try_borrow_mut()
            .map_err(|_| invalid("another call is writing this movie"))?;
        work(open.as_mut().ok_or_else(|| {
            invalid("an earlier call had no memory to give bytes of this movie, which are lost")
        })?)
    }

    /// Give JavaScript the next bytes of the file, or give up the file.
    fn give(&self, bytes: &[u8]) -> Result<JsValue, JsValue> {
        output::bytes(bytes).inspect_err(|_| {
            if let Ok(mut open) = self.open.try_borrow_mut() {
                *open = None;
            }
        })
    }

    fn append(
        &self,
        work: impl FnOnce(&mut Writer<'static>, &mut Vec<u8>) -> Result<(), J2kError>,
    ) -> Result<JsValue, JsValue> {
        guard::run(|| {
            let bytes = self.with(|open| open.append(work).map_err(codec))?;
            self.give(&bytes)
        })
    }
}

// Every argument is taken by value, as `Decoder` takes its options.
#[wasm_bindgen]
impl Mj2Writer {
    /// Start a file. Its first bytes are among those that the first call gives.
    #[wasm_bindgen(constructor)]
    pub fn new(
        #[wasm_bindgen(unchecked_param_type = "Mj2WriteOptions")] options: JsValue,
    ) -> Result<Mj2Writer, JsValue> {
        guard::check()?;
        let names = ["timescale", "creationTime", "matrix", "volume"];
        let fields = Fields::read_required("options", &options, &[&names])?;
        let mut options = Mj2WriteOptions::new(fields.required("timescale")?);
        if let Some(time) = fields.integer("creationTime")? {
            options = options.with_creation_time(time);
        }
        if let Some(matrix) = matrix(&fields)? {
            options = options.with_matrix(matrix);
        }
        if let Some(volume) = fields.signed("volume")? {
            options = options.with_volume(volume);
        }
        guard::run(|| {
            let mut start = Vec::new();
            let writer = Writer::new(&mut start, &options).map_err(codec)?;
            Ok(Self {
                open: RefCell::new(Some(Open { writer, start })),
            })
        })
    }

    /// Add a track of frames, and give its number. They all have the size and
    /// the components of its first one.
    #[wasm_bindgen(js_name = addVideoTrack)]
    pub fn add_video_track(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Mj2VideoOptions")] options: JsValue,
    ) -> Result<u32, JsValue> {
        guard::check()?;
        let fields = Fields::read_required(
            "options",
            &options,
            &[
                &[
                    "timescale",
                    "color",
                    "palette",
                    "channels",
                    "captureResolution",
                    "displayResolution",
                    "fields",
                    "originalFormat",
                    "graphicsMode",
                    "opcolor",
                    "pixelAspectRatio",
                    "cleanAperture",
                    "displaySize",
                    "matrix",
                    "layer",
                ],
                &TRACK_NAMES,
            ],
        )?;
        let (color, palette) = (Color::read(&fields)?, Palette::of(&fields)?);
        let channels = channels(&fields)?;
        let mut options = Mj2VideoOptions::new(fields.required("timescale")?, color.describe())
            .with_channels(&channels)
            .with_fields(field_coding(&fields)?)
            .with_track(track(&fields)?);
        if let Some(palette) = &palette {
            options = options.with_palette(palette.describe());
        }
        if let Some(resolution) = resolutions(&fields)? {
            options = options.with_resolution(resolution);
        }
        if let Some(original) = original_format(&fields)? {
            options = options.with_original_format(original);
        }
        if let Some((mode, opcolor)) = graphics_mode(&fields)? {
            options = options.with_graphics_mode(mode, opcolor);
        }
        let spacings = ["horizontalSpacing", "verticalSpacing"];
        if let Some((horizontal, vertical)) = fields.pair("pixelAspectRatio", spacings)? {
            options =
                options.with_pixel_aspect_ratio(Mj2PixelAspectRatio::new(horizontal, vertical));
        }
        if let Some(aperture) = clean_aperture(&fields)? {
            options = options.with_clean_aperture(aperture);
        }
        if let Some((width, height)) = fields.pair("displaySize", WIDTH_HEIGHT)? {
            options = options.with_display_size(width, height);
        }
        if let Some(matrix) = matrix(&fields)? {
            options = options.with_matrix(matrix);
        }
        if let Some(layer) = fields.signed("layer")? {
            options = options.with_layer(layer);
        }
        guard::run(|| {
            self.with(|open| {
                let added = open.writer.add_video_track_owned(&options);
                added.map_err(codec)
            })
        })
    }

    /// Add a track of uncompressed audio, and give its number.
    #[wasm_bindgen(js_name = addAudioTrack)]
    pub fn add_audio_track(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Mj2AudioOptions")] options: JsValue,
    ) -> Result<u32, JsValue> {
        guard::check()?;
        let fields = Fields::read_required(
            "options",
            &options,
            &[
                &[
                    "encoding",
                    "channels",
                    "bitsPerSample",
                    "sampleRate",
                    "balance",
                    "volume",
                ],
                &TRACK_NAMES,
            ],
        )?;
        let encoding = fields.required_choice(
            "encoding",
            &[
                ("offset_binary", Mj2AudioEncoding::OffsetBinary),
                ("twos_complement", Mj2AudioEncoding::TwosComplement),
            ],
        )?;
        let mut options = Mj2AudioOptions::new(
            encoding,
            fields.required("channels")?,
            fields.required("bitsPerSample")?,
            fields.required("sampleRate")?,
        )
        .with_track(track(&fields)?);
        if let Some(balance) = fields.signed("balance")? {
            options = options.with_balance(balance);
        }
        if let Some(volume) = fields.signed("volume")? {
            options = options.with_volume(volume);
        }
        guard::run(|| self.with(|open| open.writer.add_audio_track(&options).map_err(codec)))
    }

    /// Write a frame of codestreams that are coded, their bytes unchanged: one,
    /// or one for each of two fields.
    #[wasm_bindgen(js_name = writeFrame, unchecked_return_type = "Uint8Array<ArrayBuffer>")]
    pub fn write_frame(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Bytes[]")] codestreams: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Integer")] duration: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let (track, duration) = (narrow("track", &track)?, narrow("duration", &duration)?);
        let codestreams = list(
            &"codestreams",
            &codestreams,
            MAX_CODESTREAMS,
            |path, one| input::copy(&path.to_string(), one),
        )?;
        let codestreams = codestreams.iter().map(Vec::as_slice).collect::<Vec<_>>();
        self.append(|writer, file| writer.write_frame(file, track, &codestreams, duration))
    }

    /// Encode an image as the next frame, or as its two fields.
    #[wasm_bindgen(js_name = encodeFrame, unchecked_return_type = "Uint8Array<ArrayBuffer>")]
    pub fn encode_frame(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "EncodeImage")] image: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Integer")] duration: JsValue,
        #[wasm_bindgen(unchecked_optional_param_type = "EncodeOptions | null")] options: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let (track, duration) = (narrow("track", &track)?, narrow("duration", &duration)?);
        let picture = Picture::read(&image)?;
        let encoding = Encoding::read(&options)?;
        coded(
            &picture,
            &encoding,
            |image, options, markers, control| {
                self.with(|open| {
                    open.append(|writer, file| {
                        writer.encode_frame(file, track, image, options, markers, control, duration)
                    })
                    .map_err(codec)
                })
            },
            |bytes| self.give(bytes),
        )
    }

    /// Write the next samples of audio, each a value of every channel.
    #[wasm_bindgen(js_name = writeAudio, unchecked_return_type = "Uint8Array<ArrayBuffer>")]
    pub fn write_audio(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Bytes")] samples: JsValue,
    ) -> Result<JsValue, JsValue> {
        guard::check()?;
        let track = narrow("track", &track)?;
        let samples = input::copy("samples", &samples)?;
        self.append(|writer, file| writer.write_audio(file, track, &samples))
    }

    /// Say when the media of a track is shown. Without edits it is shown from
    /// the start of the movie to its own end.
    #[wasm_bindgen(js_name = setEdits)]
    pub fn set_edits(
        &self,
        #[wasm_bindgen(unchecked_param_type = "Integer")] track: JsValue,
        #[wasm_bindgen(unchecked_param_type = "Mj2EditSource[]")] edits: JsValue,
    ) -> Result<(), JsValue> {
        guard::check()?;
        let track = narrow("track", &track)?;
        let edits = list(&"edits", &edits, MAX_EDITS, |path, one| {
            edit(&path.to_string(), one)
        })?;
        guard::run(|| self.with(|open| open.writer.set_edits(track, &edits).map_err(codec)))
    }

    /// End the file with the tables that find every sample. Nothing can follow.
    #[wasm_bindgen(unchecked_return_type = "Uint8Array<ArrayBuffer>")]
    pub fn finish(&self) -> Result<JsValue, JsValue> {
        self.append(|writer, file| writer.finish(file))
    }
}

fn edit(path: &str, value: &JsValue) -> Result<Mj2Edit, JsValue> {
    let fields = Fields::read_required(path, value, &[&["duration", "content", "time"]])?;
    let contents = [
        ("empty", Mj2EditContent::Empty),
        ("media", Mj2EditContent::Media(0)),
        ("dwell", Mj2EditContent::Dwell(0)),
    ];
    let content = fields.required_choice("content", &contents)?;
    let content = match content {
        Mj2EditContent::Media(_) => Mj2EditContent::Media(fields.required("time")?),
        Mj2EditContent::Dwell(_) => Mj2EditContent::Dwell(fields.required("time")?),
        content if fields.get("time")?.is_none() => content,
        _ => return Err(invalid(&format!("{path}: an empty edit has no time"))),
    };
    Ok(Mj2Edit::new(fields.required("duration")?, content))
}

/// The six numbers of a matrix, as reading gives them.
fn matrix(fields: &Fields) -> Result<Option<Mj2Matrix>, JsValue> {
    let Some(numbers) = fields.list("matrix", 6, |path, one| narrow_signed(path, one))? else {
        return Ok(None);
    };
    let [a, b, c, d, tx, ty] = numbers[..] else {
        return Err(invalid("matrix must have 6 numbers"));
    };
    let mut matrix = Mj2Matrix::IDENTITY;
    (matrix.a, matrix.b, matrix.c) = (a, b, c);
    (matrix.d, matrix.tx, matrix.ty) = (d, tx, ty);
    Ok(Some(matrix))
}

fn track(fields: &Fields) -> Result<Mj2TrackOptions, JsValue> {
    let mut track = Mj2TrackOptions::new()
        .with_enabled(fields.flag_or("enabled", true)?)
        .with_in_movie(fields.flag_or("inMovie", true)?);
    if let Some(group) = fields.signed("alternateGroup")? {
        track = track.with_alternate_group(group);
    }
    if let Some(language) = fields.get("language")? {
        let letters = language.dyn_ref::<JsString>();
        let letters = letters.filter(|letters| letters.length() == 3);
        let letters =
            letters.ok_or_else(|| invalid("language must be a string of three letters"))?;
        // The facade refuses all but small letters, and 0 is none.
        let letter = |index| u8::try_from(letters.char_code_at(index) as u32).unwrap_or(0);
        track = track.with_language([letter(0), letter(1), letter(2)]);
    }
    Ok(track)
}

fn field_coding(fields: &Fields) -> Result<Mj2FieldCoding, JsValue> {
    let two = Mj2FieldCoding::TwoFields;
    fields.choice(
        "fields",
        &[
            ("whole", Mj2FieldCoding::Whole),
            ("unknown_order", two(Mj2FieldOrder::Unknown)),
            ("top_first", two(Mj2FieldOrder::TopFirst)),
            ("bottom_first", two(Mj2FieldOrder::BottomFirst)),
        ],
        Mj2FieldCoding::Whole,
    )
}

fn original_format(fields: &Fields) -> Result<Option<Mj2OriginalFormat>, JsValue> {
    let two = |order| Some(Mj2OriginalFormat::TwoFields(order));
    fields.choice(
        "originalFormat",
        &[
            ("whole", Some(Mj2OriginalFormat::Whole)),
            ("unknown_order", two(Mj2OriginalFieldOrder::Unknown)),
            ("top_earlier", two(Mj2OriginalFieldOrder::TopEarlier)),
            ("top_later", two(Mj2OriginalFieldOrder::TopLater)),
        ],
        None,
    )
}

fn graphics_mode(fields: &Fields) -> Result<Option<(Mj2GraphicsMode, [u16; 3])>, JsValue> {
    let mode = fields.choice(
        "graphicsMode",
        &[
            ("copy", Some(Mj2GraphicsMode::Copy)),
            ("transparent", Some(Mj2GraphicsMode::Transparent)),
            ("alpha", Some(Mj2GraphicsMode::Alpha)),
            (
                "premultiplied_black_alpha",
                Some(Mj2GraphicsMode::PremultipliedBlackAlpha),
            ),
            ("component_alpha", Some(Mj2GraphicsMode::ComponentAlpha)),
        ],
        None,
    )?;
    let opcolor = fields.list("opcolor", 3, |path, one| narrow(path, one))?;
    let opcolor = opcolor
        .map(|one| <[u16; 3]>::try_from(one).map_err(|_| invalid("opcolor must have 3 numbers")))
        .transpose()?;
    match (mode, opcolor) {
        (None, Some(_)) => Err(invalid("opcolor is given together with graphicsMode")),
        (mode, opcolor) => Ok(mode.map(|mode| (mode, opcolor.unwrap_or_default()))),
    }
}

fn clean_aperture(fields: &Fields) -> Result<Option<Mj2CleanAperture>, JsValue> {
    let names = ["width", "height", "horizontalOffset", "verticalOffset"];
    let Some(fields) = fields.object("cleanAperture", &names)? else {
        return Ok(None);
    };
    // A numerator and a denominator, of which one can be below zero.
    let fraction = |name: &str| {
        let parts = list(
            &fields.path(name),
            &fields.get_required(name)?,
            2,
            |path, one| Ok((path.to_string(), one.clone())),
        )?;
        <[_; 2]>::try_from(parts)
            .map_err(|_| invalid(&format!("{} must have 2 numbers", fields.path(name))))
    };
    let size = |name| {
        let [(path, numerator), (below, denominator)] = fraction(name)?;
        Ok::<[u32; 2], JsValue>([narrow(path, &numerator)?, narrow(below, &denominator)?])
    };
    let offset = |name| {
        let [(path, numerator), (below, denominator)] = fraction(name)?;
        let numerator = narrow_signed(path, &numerator)?;
        Ok::<(i32, u32), JsValue>((numerator, narrow(below, &denominator)?))
    };
    Ok(Some(Mj2CleanAperture::new(
        [size(names[0])?, size(names[1])?],
        [offset(names[2])?, offset(names[3])?],
    )))
}
