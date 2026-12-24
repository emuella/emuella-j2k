//! PNG pictures, through the `png` crate.
//!
//! The picture is the still image: the frames of an animation are left. Its
//! transparency, an opacity channel or a colour that `tRNS` calls transparent,
//! becomes an opacity channel. The crate passes over an ancillary chunk that it
//! cannot read, which would leave a picture with other colours than its file
//! says, so the chunks that say what the samples mean are looked for here too.

use super::{Kind, Palette, Plane, ReadOptions, Source, Space, sample_count, storage};
use emuella_j2k_core::SampleFormat;
use png::{ColorType, DecodeOptions, Info, Limits, Transformations};
use std::io::Cursor;

pub(super) const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The most storage that the `png` crate may take for a compressed ICC
/// profile and the like.
const MAX_CHUNK_BYTES: usize = 256 << 20;
/// The most bytes that one byte of deflated data can stand for: a match of
/// 258 bytes takes at least two bits.
const MAX_INFLATION: u64 = 1032;

/// What the lengths and types of a file's chunks tell.
struct Chunks {
    /// Each chunk that says what the samples mean, once for each time that it
    /// is there.
    meanings: Vec<[u8; 4]>,
    /// Bytes of compressed samples.
    compressed: u64,
}

impl Chunks {
    fn read(bytes: &[u8]) -> Result<Self, String> {
        let mut chunks = Self {
            meanings: Vec::new(),
            compressed: 0,
        };
        let mut rest = &bytes[SIGNATURE.len()..];
        loop {
            let Some((&[a, b, c, d, kind @ ..], after)) = rest.split_first_chunk::<8>() else {
                return Err("the PNG file is cut short".to_owned());
            };
            let length = u32::from_be_bytes([a, b, c, d]);
            // Four bytes of CRC follow the data.
            let end = u64::from(length) + 4;
            if end > after.len() as u64 {
                return Err("the PNG file is cut short".to_owned());
            }
            rest = &after[end as usize..];
            match &kind {
                b"IEND" => return Ok(chunks),
                b"IDAT" => chunks.compressed += u64::from(length),
                b"cICP" | b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM" | b"sBIT" | b"tRNS" => {
                    chunks.meanings.push(kind);
                }
                _ => {}
            }
        }
    }

    /// Refuse a file of which `info` lacks what one of these chunks says.
    fn check(&self, info: &Info<'_>) -> Result<(), String> {
        for (kind, read) in [
            (b"cICP", info.coding_independent_code_points.is_some()),
            (b"iCCP", info.icc_profile.is_some()),
            (b"sRGB", info.srgb.is_some()),
            (b"gAMA", info.gama_chunk.is_some()),
            (b"cHRM", info.chrm_chunk.is_some()),
            (b"sBIT", info.sbit.is_some()),
            (b"tRNS", info.trns.is_some()),
        ] {
            let count = self.meanings.iter().filter(|each| *each == kind).count();
            if count != usize::from(read) {
                return Err(format!(
                    "the {} chunk of the PNG file is damaged, repeated or out of place",
                    String::from_utf8_lossy(kind)
                ));
            }
        }
        Ok(())
    }
}

pub(super) fn read(bytes: &[u8], options: &ReadOptions) -> Result<Source, String> {
    let error = |error: png::DecodingError| format!("the PNG file is damaged: {error}");
    let chunks = Chunks::read(bytes)?;
    let mut decode = DecodeOptions::default();
    decode.set_skip_ancillary_crc_failures(false);
    decode.set_ignore_text_chunk(true);
    let mut decoder = png::Decoder::new_with_options(Cursor::new(bytes), decode);
    decoder.set_limits(Limits {
        bytes: MAX_CHUNK_BYTES,
    });
    decoder.set_transformations(Transformations::IDENTITY);

    // Nothing is allocated for the samples until their number is known to be
    // allowed, and possible for the data that there is.
    let header = decoder.read_header_info().map_err(error)?;
    let (width, height) = header.size();
    let stored = header.color_type.samples();
    let count = sample_count(width, height, stored, options.max_samples)?;
    let depth = header.bit_depth as u8;
    let packed = (u128::from(count) * u128::from(depth)).div_ceil(8);
    if packed > u128::from(chunks.compressed) * u128::from(MAX_INFLATION) {
        return Err("the PNG file is too short for a picture of its size".to_owned());
    }
    let mut reader = decoder.read_info().map_err(error)?;
    let length = reader
        .output_buffer_size()
        .ok_or("the PNG file is too large for this machine")?;
    let mut data = storage(length as u64)?;
    data.resize(length, 0);
    reader.next_frame(&mut data).map_err(error)?;
    reader.finish().map_err(error)?;
    let info = reader.info();
    chunks.check(info)?;

    if options.keep_palette && info.color_type != ColorType::Indexed {
        return Err("--palette keep is for PNG files with a palette".to_owned());
    }
    if options.significant_bits && info.sbit.is_none() {
        return Err("--significant-bits needs a PNG file with an sBIT chunk".to_owned());
    }
    let columns = width as usize;
    if depth < 8 {
        data = unpacked(&data, columns, depth, count)?;
    }
    let significant = info
        .sbit
        .as_deref()
        .filter(|_| options.significant_bits)
        .map(<[u8]>::to_vec);
    let mut picture = match info.color_type {
        ColorType::Indexed => {
            let palette = palette(info, significant)?;
            let entries = palette.values.len() / palette.columns.len();
            if data.iter().any(|index| usize::from(*index) >= entries) {
                return Err("a sample of the PNG file is not in its palette".to_owned());
            }
            if options.keep_palette {
                Source {
                    opacity: palette.columns.len() == 4,
                    palette: Some(palette),
                    ..source((width, height), Kind::Rgb, vec![depth], 1, data)
                }
            } else {
                expanded((width, height), &palette, &data, options.max_samples)?
            }
        }
        color => {
            let kind = match color {
                ColorType::Grayscale | ColorType::GrayscaleAlpha => Kind::Grey,
                _ => Kind::Rgb,
            };
            let bytes = usize::from(depth.div_ceil(8));
            let mut bits = significant.unwrap_or_else(|| vec![depth; stored]);
            if let Some(transparent) = &info.trns {
                data = with_opacity(&data, stored * bytes, transparent, depth, options)?;
                bits.push(bits.iter().copied().max().unwrap_or(depth));
            }
            shift(&mut data, bytes, depth, &bits);
            source((width, height), kind, bits, bytes, data)
        }
    };
    picture.space = space(info);
    Ok(picture)
}

/// A picture of channels of these numbers of bits, laid out pixel by pixel in
/// samples of `bytes`.
fn source(
    (width, height): (u32, u32),
    kind: Kind,
    bits: Vec<u8>,
    bytes: usize,
    data: Vec<u8>,
) -> Source {
    let step = bits.len() * bytes;
    let colors = if kind == Kind::Rgb { 3 } else { 1 };
    Source {
        width,
        height,
        kind,
        opacity: bits.len() > colors,
        space: Space::Srgb,
        palette: None,
        planes: bits
            .iter()
            .enumerate()
            .map(|(channel, bits)| Plane {
                bits: *bits,
                signed: false,
                big_endian: true,
                // The codec reads as few bytes as hold the precision, and the
                // last bytes of a sample are its least significant.
                offset: channel * bytes + bytes - usize::from(bits.div_ceil(8)),
                step,
                stride: step * width as usize,
            })
            .collect(),
        data,
    }
}

/// One byte for each of the samples of `depth` bits, the first of which are the
/// most significant of a byte. A row ends on a whole byte.
fn unpacked(data: &[u8], columns: usize, depth: u8, count: u64) -> Result<Vec<u8>, String> {
    let each = usize::from(8 / depth);
    let mask = (1 << depth) - 1;
    let mut samples = storage(count)?;
    for row in data.chunks_exact(columns.div_ceil(each)) {
        samples.extend((0..columns).map(|x| {
            let below = each - 1 - x % each;
            (row[x / each] >> (below * usize::from(depth))) & mask
        }));
    }
    Ok(samples)
}

/// Keep the most significant bits of each sample of `depth` bits, as many as
/// its channel has in `bits`.
fn shift(data: &mut [u8], bytes: usize, depth: u8, bits: &[u8]) {
    if bits.iter().all(|bits| *bits == depth) {
        return;
    }
    for pixel in data.chunks_exact_mut(bits.len() * bytes) {
        for (sample, bits) in pixel.chunks_exact_mut(bytes).zip(bits) {
            let shift = depth - bits;
            match sample {
                [high, low] => {
                    let value = u16::from_be_bytes([*high, *low]) >> shift;
                    [*high, *low] = value.to_be_bytes();
                }
                [value] => *value >>= shift,
                _ => {}
            }
        }
    }
}

/// The pixels with an opacity after them: none where a pixel is the
/// `transparent` one, and all elsewhere.
fn with_opacity(
    data: &[u8],
    pixel: usize,
    transparent: &[u8],
    depth: u8,
    options: &ReadOptions,
) -> Result<Vec<u8>, String> {
    let bytes = usize::from(depth.div_ceil(8));
    let opaque = if depth < 8 { (1 << depth) - 1 } else { 0xff };
    let pixels = data.len() / pixel;
    let length = (pixels * (pixel + bytes)) as u64;
    if length / bytes as u64 > options.max_samples {
        return Err(format!(
            "it has {} samples with its opacity, more than {}; --max-input-samples allows more",
            length / bytes as u64,
            options.max_samples
        ));
    }
    let mut samples = storage(length)?;
    for pixel in data.chunks_exact(pixel) {
        samples.extend_from_slice(pixel);
        let opacity = if pixel == transparent { 0 } else { opaque };
        samples.extend(std::iter::repeat_n(opacity, bytes));
    }
    Ok(samples)
}

/// The palette, in columns of red, green, blue and, with a `tRNS` chunk,
/// opacity, whose colours keep the bits that are `significant`.
fn palette(info: &Info<'_>, significant: Option<Vec<u8>>) -> Result<Palette, String> {
    let colors = info.palette.as_deref().unwrap_or_default();
    let (entries, rest) = colors.as_chunks::<3>();
    let opacities = info.trns.as_deref();
    if entries.is_empty()
        || !rest.is_empty()
        || entries.len() > 1 << info.bit_depth as u8
        || opacities.is_some_and(|opacities| opacities.len() > entries.len())
    {
        return Err("the PNG file's palette is damaged".to_owned());
    }
    let mut bits = significant.unwrap_or_else(|| vec![8; 3]);
    let mut values = Vec::with_capacity(entries.len() * 4);
    for (index, entry) in entries.iter().enumerate() {
        values.extend(
            entry
                .iter()
                .zip(&bits)
                .map(|(value, bits)| i64::from(value >> (8 - bits))),
        );
        if let Some(opacities) = opacities {
            // Entries past the last opacity are opaque.
            values.push(opacities.get(index).copied().unwrap_or(255).into());
        }
    }
    if opacities.is_some() {
        bits.push(8);
    }
    let columns = bits
        .into_iter()
        .map(|bits| SampleFormat::new(bits, false).map_err(|error| error.to_string()))
        .collect::<Result<_, _>>()?;
    Ok(Palette { columns, values })
}

/// The colours that `indices` name.
fn expanded(
    size: (u32, u32),
    palette: &Palette,
    indices: &[u8],
    max_samples: u64,
) -> Result<Source, String> {
    let channels = palette.columns.len();
    let mut data = storage(sample_count(size.0, size.1, channels, max_samples)?)?;
    let values = palette
        .values
        .iter()
        .map(|value| *value as u8)
        .collect::<Vec<_>>();
    for index in indices {
        data.extend_from_slice(&values[usize::from(*index) * channels..][..channels]);
    }
    let bits = palette
        .columns
        .iter()
        .map(|column| column.bits_per_sample)
        .collect();
    Ok(source(size, Kind::Rgb, bits, 1, data))
}

/// The colour space, by the order in which the PNG specification has its
/// chunks count.
fn space(info: &Info<'_>) -> Space {
    if let Some(points) = info.coding_independent_code_points {
        let srgb = points.color_primaries == 1
            && points.transfer_function == 13
            && points.is_video_full_range_image;
        return if srgb {
            Space::Srgb
        } else {
            Space::Other("its cICP chunk names another colour space than sRGB")
        };
    }
    if let Some(profile) = &info.icc_profile {
        return Space::Profile(profile.to_vec());
    }
    if info.srgb.is_some() {
        return Space::Srgb;
    }
    if info
        .gama_chunk
        .is_some_and(|gamma| gamma.into_scaled() != 45455)
    {
        return Space::Other("its gAMA chunk gives another gamma than that of sRGB");
    }
    // The chromaticities of sRGB, in units of 1/100000.
    let chromaticities = info.chrm_chunk.map(|each| {
        [each.white, each.red, each.green, each.blue]
            .map(|(x, y)| (x.into_scaled(), y.into_scaled()))
    });
    let srgb = [
        (31270, 32900),
        (64000, 33000),
        (30000, 60000),
        (15000, 6000),
    ];
    if chromaticities.is_some_and(|chromaticities| chromaticities != srgb) {
        return Space::Other("its cHRM chunk gives other primaries or white than those of sRGB");
    }
    Space::Srgb
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PLAIN, values};
    use super::super::{Kind, ReadOptions, Source, Space, read};
    use png::{BitDepth, ColorType};

    /// A chunk of an ancillary type, which no encoder here checks.
    type Chunk = ([u8; 4], Vec<u8>);

    /// A file of these samples, in rows of whole bytes, with these chunks
    /// before them.
    fn file(
        size: (u32, u32),
        color: ColorType,
        depth: BitDepth,
        palette: &[u8],
        chunks: &[Chunk],
        samples: &[u8],
    ) -> Vec<u8> {
        let row = (size.0 as usize * color.samples() * depth as usize).div_ceil(8);
        // No filter for any row.
        let rows = samples.chunks(row).flat_map(|row| [&[0], row].concat());
        // sBIT, among others, comes before the palette, and tRNS after it.
        let (after, before): (Vec<_>, Vec<_>) = chunks
            .iter()
            .cloned()
            .partition(|(kind, _)| kind == b"tRNS");
        let palette = (!palette.is_empty()).then(|| (*b"PLTE", palette.to_vec()));
        let middle = [before, palette.into_iter().collect(), after].concat();
        whole(
            size,
            [depth as u8, color as u8, 0, 0, 0],
            &middle,
            &rows.collect::<Vec<_>>(),
        )
    }

    /// A file whose header ends in `form`, with these filtered rows.
    fn whole(size: (u32, u32), form: [u8; 5], middle: &[Chunk], rows: &[u8]) -> Vec<u8> {
        let mut out = super::SIGNATURE.to_vec();
        let header = [&size.0.to_be_bytes()[..], &size.1.to_be_bytes(), &form].concat();
        chunk(&mut out, *b"IHDR", &header);
        for (kind, data) in middle {
            chunk(&mut out, *kind, data);
        }
        chunk(&mut out, *b"IDAT", &stored_zlib(rows));
        chunk(&mut out, *b"IEND", &[]);
        out
    }

    fn grey(depth: BitDepth, chunks: &[Chunk], samples: &[u8]) -> Vec<u8> {
        file((2, 1), ColorType::Grayscale, depth, &[], chunks, samples)
    }

    fn planes(source: &Source) -> Vec<(u8, Vec<i64>)> {
        source
            .planes
            .iter()
            .enumerate()
            .map(|(index, plane)| (plane.bits, values(source, index)))
            .collect()
    }

    fn refusal(file: &[u8], options: &ReadOptions) -> String {
        read(file.to_vec(), options).unwrap_err()
    }

    const SIGNIFICANT: ReadOptions = ReadOptions {
        significant_bits: true,
        ..PLAIN
    };
    const KEEP: ReadOptions = ReadOptions {
        keep_palette: true,
        ..PLAIN
    };

    #[test]
    fn every_colour_type_and_depth_is_read() {
        use BitDepth::{Eight, Four, One, Sixteen, Two};
        for (color, depth, samples, kind, opacity, expected) in [
            (
                ColorType::Grayscale,
                One,
                &[0b0100_0000, 0b1000_0000][..],
                Kind::Grey,
                false,
                vec![(1, vec![0, 1, 1, 0])],
            ),
            (
                ColorType::Grayscale,
                Two,
                &[0b0110_0000, 0b1100_0000],
                Kind::Grey,
                false,
                vec![(2, vec![1, 2, 3, 0])],
            ),
            (
                ColorType::Grayscale,
                Four,
                &[0x1f, 0x80],
                Kind::Grey,
                false,
                vec![(4, vec![1, 15, 8, 0])],
            ),
            (
                ColorType::Grayscale,
                Eight,
                &[1, 2, 3, 255],
                Kind::Grey,
                false,
                vec![(8, vec![1, 2, 3, 255])],
            ),
            (
                ColorType::GrayscaleAlpha,
                Eight,
                &[1, 2, 3, 4, 5, 6, 7, 8],
                Kind::Grey,
                true,
                vec![(8, vec![1, 3, 5, 7]), (8, vec![2, 4, 6, 8])],
            ),
            (
                ColorType::Rgb,
                Sixteen,
                &(1..=24).collect::<Vec<_>>(),
                Kind::Rgb,
                false,
                vec![
                    (16, vec![0x0102, 0x0708, 0x0d0e, 0x1314]),
                    (16, vec![0x0304, 0x090a, 0x0f10, 0x1516]),
                    (16, vec![0x0506, 0x0b0c, 0x1112, 0x1718]),
                ],
            ),
            (
                ColorType::Rgba,
                Eight,
                &(1..=16).collect::<Vec<_>>(),
                Kind::Rgb,
                true,
                (1..=4)
                    .map(|first| (8, vec![first, first + 4, first + 8, first + 12]))
                    .collect(),
            ),
        ] {
            let source = read(file((2, 2), color, depth, &[], &[], samples), &PLAIN).unwrap();
            assert_eq!((source.width, source.height), (2, 2));
            assert_eq!((source.kind, source.opacity), (kind, opacity), "{color:?}");
            assert_eq!(planes(&source), expected, "{color:?} {depth:?}");
        }
    }

    #[test]
    fn an_interlaced_picture_is_read_in_order() {
        // Passes 1, 2, 4 and 6 of a picture of five columns and one row have
        // a row each, after its filter.
        let rows = [0, 10, 0, 14, 0, 12, 0, 11, 13];
        let out = whole((5, 1), [8, 0, 0, 0, 1], &[], &rows);
        let source = read(out, &PLAIN).unwrap();
        assert_eq!(planes(&source), [(8, vec![10, 11, 12, 13, 14])]);
    }

    /// A zlib stream of one block that is not compressed.
    fn stored_zlib(data: &[u8]) -> Vec<u8> {
        let length = data.len() as u16;
        let mut out = vec![0x78, 0x01, 1];
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend_from_slice(data);
        let (mut a, mut b) = (1_u32, 0_u32);
        for byte in data {
            a = (a + u32::from(*byte)) % 65521;
            b = (b + a) % 65521;
        }
        out.extend(((b << 16) | a).to_be_bytes());
        out
    }

    fn chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend_from_slice(data);
        let mut crc = u32::MAX;
        for byte in &out[start..] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
            }
        }
        out.extend((!crc).to_be_bytes());
    }

    #[test]
    fn significant_bits_are_taken_when_asked_for() {
        let sbit = |bits: &[u8]| (*b"sBIT", bits.to_vec());
        // 0xabc and 0x123 of 12 bits, scaled to 16.
        let deep = grey(BitDepth::Sixteen, &[sbit(&[12])], &[0xab, 0xca, 0x12, 0x31]);
        let source = read(deep.clone(), &PLAIN).unwrap();
        assert_eq!(planes(&source), [(16, vec![0xabca, 0x1231])]);
        let source = read(deep, &SIGNIFICANT).unwrap();
        assert_eq!(planes(&source), [(12, vec![0xabc, 0x123])]);
        // Fewer bits than a byte holds, of samples of two.
        let short = grey(BitDepth::Sixteen, &[sbit(&[5])], &[0x80, 0, 0xff, 0xff]);
        let source = read(short, &SIGNIFICANT).unwrap();
        assert_eq!(planes(&source), [(5, vec![16, 31])]);
        let low = grey(BitDepth::Four, &[sbit(&[3])], &[0x2f]);
        assert_eq!(planes(&read(low, &SIGNIFICANT).unwrap()), [(3, vec![1, 7])]);
        let unlike = file(
            (1, 1),
            ColorType::Rgb,
            BitDepth::Eight,
            &[],
            &[sbit(&[5, 6, 5])],
            &[0xff, 0x82, 0x08],
        );
        assert_eq!(
            planes(&read(unlike, &SIGNIFICANT).unwrap()),
            [(5, vec![31]), (6, vec![32]), (5, vec![1])]
        );
        let error = refusal(&grey(BitDepth::Eight, &[], &[0, 0]), &SIGNIFICANT);
        assert!(error.contains("sBIT"), "{error}");
    }

    #[test]
    fn a_transparent_colour_becomes_opacity() {
        let trns = |data: &[u8]| (*b"tRNS", data.to_vec());
        let grey = grey(BitDepth::Four, &[trns(&[0, 7])], &[0x78]);
        let source = read(grey, &PLAIN).unwrap();
        assert_eq!((source.kind, source.opacity), (Kind::Grey, true));
        assert_eq!(planes(&source), [(4, vec![7, 8]), (4, vec![0, 15])]);
        let color = file(
            (2, 1),
            ColorType::Rgb,
            BitDepth::Sixteen,
            &[],
            &[trns(&[0, 1, 0, 2, 0, 3])],
            &[0, 1, 0, 2, 0, 3, 0, 1, 0, 2, 0, 4],
        );
        let source = read(color, &PLAIN).unwrap();
        assert_eq!((source.kind, source.opacity), (Kind::Rgb, true));
        assert_eq!(planes(&source)[3], (16, vec![0, 65535]));
    }

    #[test]
    fn a_palette_is_expanded_or_kept() {
        let colors = [255, 0, 0, 0, 128, 0, 0, 0, 64];
        let chunks = [(*b"tRNS", vec![0, 100]), (*b"sBIT", vec![8, 4, 3])];
        let indexed = |chunks: &[Chunk], samples: &[u8]| {
            file(
                (4, 1),
                ColorType::Indexed,
                BitDepth::Two,
                &colors,
                chunks,
                samples,
            )
        };
        let plain = indexed(&[], &[0b0001_1000]);
        let source = read(plain.clone(), &PLAIN).unwrap();
        assert_eq!((source.kind, source.opacity), (Kind::Rgb, false));
        assert_eq!(
            planes(&source),
            [
                (8, vec![255, 0, 0, 255]),
                (8, vec![0, 128, 0, 0]),
                (8, vec![0, 0, 64, 0])
            ]
        );
        let source = read(plain, &KEEP).unwrap();
        assert_eq!((source.kind, source.opacity), (Kind::Rgb, false));
        assert_eq!(planes(&source), [(2, vec![0, 1, 2, 0])]);
        let palette = source.palette.unwrap();
        assert_eq!(palette.columns.len(), 3);
        assert_eq!(palette.values, colors.map(i64::from));

        let transparent = indexed(&chunks, &[0b0001_1000]);
        let source = read(transparent.clone(), &SIGNIFICANT).unwrap();
        assert!(source.opacity);
        assert_eq!(
            planes(&source),
            [
                (8, vec![255, 0, 0, 255]),
                (4, vec![0, 8, 0, 0]),
                (3, vec![0, 0, 2, 0]),
                (8, vec![0, 100, 255, 0])
            ]
        );
        let source = read(transparent, &KEEP).unwrap();
        assert!(source.opacity);
        assert_eq!(
            source.palette.unwrap().values,
            [255, 0, 0, 0, 0, 128, 0, 100, 0, 0, 64, 255]
        );

        let error = refusal(&indexed(&[], &[0b1100_0000]), &PLAIN);
        assert!(error.contains("not in its palette"), "{error}");
        let error = refusal(&grey(BitDepth::Eight, &[], &[0, 0]), &KEEP);
        assert!(error.contains("--palette keep"), "{error}");
        let limited = ReadOptions {
            max_samples: 11,
            ..PLAIN
        };
        let error = refusal(&indexed(&[], &[0]), &limited);
        assert!(error.contains("12 samples"), "{error}");
        let error = refusal(
            &grey(BitDepth::Eight, &[(*b"tRNS", vec![0, 1])], &[0, 0]),
            &ReadOptions {
                max_samples: 3,
                ..PLAIN
            },
        );
        assert!(error.contains("4 samples"), "{error}");
    }

    #[test]
    fn the_colour_space_comes_from_the_chunk_that_counts_first() {
        let gamma = |value: u32| (*b"gAMA", value.to_be_bytes().to_vec());
        let primaries = |red: u32| {
            let values = [31270, 32900, red, 33000, 30000, 60000, 15000, 6000];
            (
                *b"cHRM",
                values.into_iter().flat_map(u32::to_be_bytes).collect(),
            )
        };
        let srgb = (*b"sRGB", vec![0]);
        let points = |primaries| (*b"cICP", vec![primaries, 13, 0, 1]);
        let profile = || {
            let mut data = b"name\0\0".to_vec();
            data.extend(stored_zlib(b"a profile"));
            (*b"iCCP", data)
        };
        let other = |chunks: &[Chunk]| match read(grey(BitDepth::Eight, chunks, &[0, 0]), &PLAIN)
            .unwrap()
            .space
        {
            Space::Other(reason) => reason,
            space => panic!("{space:?}"),
        };
        for chunks in [
            &[][..],
            std::slice::from_ref(&srgb),
            &[gamma(45455), primaries(64000)],
            &[srgb.clone(), gamma(100_000)],
            &[points(1), profile()],
        ] {
            let source = read(grey(BitDepth::Eight, chunks, &[0, 0]), &PLAIN).unwrap();
            assert_eq!(source.space, Space::Srgb, "{chunks:?}");
        }
        let source = read(grey(BitDepth::Eight, &[profile(), srgb], &[0, 0]), &PLAIN);
        assert_eq!(source.unwrap().space, Space::Profile(b"a profile".to_vec()));
        assert!(other(&[gamma(100_000)]).contains("gAMA"));
        assert!(other(&[primaries(70000)]).contains("cHRM"));
        assert!(other(&[points(9)]).contains("cICP"));
    }

    #[test]
    fn a_chunk_that_cannot_be_read_is_not_passed_over() {
        for (kind, data) in [
            (*b"iCCP", b"name\0\0not deflated".to_vec()),
            (*b"sRGB", vec![9]),
            (*b"gAMA", vec![0; 4]),
            (*b"cHRM", vec![0; 5]),
            (*b"sBIT", vec![9]),
            (*b"sBIT", vec![0]),
            (*b"tRNS", vec![1]),
            (*b"cICP", vec![1, 13, 1, 1]),
        ] {
            let error = refusal(&grey(BitDepth::Eight, &[(kind, data)], &[0, 0]), &PLAIN);
            assert!(error.contains("damaged"), "{error}");
        }
        let srgb = (*b"sRGB", vec![0]);
        let error = refusal(
            &grey(BitDepth::Eight, &[srgb.clone(), srgb], &[0, 0]),
            &PLAIN,
        );
        assert!(error.contains("repeated"), "{error}");
    }

    #[test]
    fn damaged_files_are_refused() {
        let whole = file(
            (3, 2),
            ColorType::Rgb,
            BitDepth::Eight,
            &[],
            &[(*b"sRGB", vec![0])],
            &(0..18).collect::<Vec<_>>(),
        );
        for length in 8..whole.len() {
            assert!(read(whole[..length].to_vec(), &PLAIN).is_err(), "{length}");
        }
        for at in 8..whole.len() {
            let mut damaged = whole.clone();
            damaged[at] ^= 0x10;
            assert!(read(damaged, &PLAIN).is_err(), "{at}");
        }
    }

    #[test]
    fn a_size_that_the_data_cannot_fill_takes_no_storage() {
        for (columns, rows) in [(1_000_000_u32, 1_000_000_u32), (0x7fff_ffff, 0x7fff_ffff)] {
            let out = whole((columns, rows), [16, 6, 0, 0, 0], &[], &[0; 9]);
            let error = refusal(&out, &PLAIN);
            assert!(error.contains("--max-input-samples"), "{error}");
            let unlimited = ReadOptions {
                max_samples: u64::MAX,
                ..PLAIN
            };
            let error = refusal(&out, &unlimited);
            assert!(error.contains("too short"), "{error}");
        }
    }
}
