//! Frames under the digital cinema profiles, most of which keep every
//! constraint and some of which break one.

use emuella_j2k_codestream::ProgressionOrder;
use emuella_j2k_codestream::general_encode::{
    GeneralEncodeBlockCoder, GeneralEncodeCodeBlockStyle, GeneralEncodeComment,
    GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeError, GeneralEncodeFrameRate,
    GeneralEncodeHtPasses, GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers,
    GeneralEncodeOptions, GeneralEncodePacketHeaders, GeneralEncodeProfile,
    GeneralEncodeQuantization, GeneralEncodeStep, GeneralEncodeTileParts, GeneralEncodeVolume,
    encode_with_control, requirements,
};

use super::{Choices, decode};

/// The most bytes of a comment. A few of them fill a frame.
static COMMENT: [u8; 65_531] = [b' '; 65_531];

/// Encode one frame, on one thread and on several. If the input breaks a
/// constraint, the encoder must name it. Otherwise the codestream must keep the
/// size limits of its profile and decode, and may be refused only for a size
/// that the same frame without a profile really has.
pub fn frame(choices: &mut Choices<'_>) {
    let is_4k = choices.flag();
    let most_frames = if is_4k { 30 } else { 60 };
    let mut rate = match choices.below(3) {
        0 => GeneralEncodeFrameRate::new(most_frames, 1),
        1 => GeneralEncodeFrameRate::new(24_000, 1_001),
        _ => GeneralEncodeFrameRate::new(1 + u32::from(choices.below(24)), 1),
    };
    // The first component alone can be too large, or the frame.
    let alone = choices.flag();
    let widest = if is_4k { (4096, 2160) } else { (2048, 1080) };
    let small = [(); 2].map(|()| 1 + u32::from(choices.below(48)));
    let (mut width, height) = match choices.byte() {
        0 => (widest.0, 1 + small[1] % 4),
        1 => (1 + small[0] % 4, widest.1),
        // Just more noise than the limits at the highest rate.
        2 if alone => (640, 460),
        2 => (352, 460),
        3..16 => (small[0] * 8, small[1] * 8),
        _ => (small[0], small[1]),
    };
    let levels = choices.below(6) + u8::from(is_4k);
    let mut quantization = match choices.below(3) {
        0 => GeneralEncodeQuantization::Reversible,
        exponent => {
            let mantissa = u16::from(choices.byte()) << 3;
            let step = GeneralEncodeStep::new(10 + exponent, mantissa).expect("a step in range");
            GeneralEncodeQuantization::ScalarDerived(step)
        }
    };
    let mut precincts = [(8, 8); 33];
    precincts[0] = (7, 7);
    let mut options = GeneralEncodeOptions::default()
        .with_decomposition_levels(levels)
        .with_code_block_exponents(5, 5)
        .with_precinct_exponents(precincts)
        .with_progression(ProgressionOrder::Cprl)
        .with_tile_parts(GeneralEncodeTileParts::ByComponent)
        .with_component_transform(choices.flag());

    let target = [1_u64 << (8 + choices.below(12))];
    let target = if choices.flag() { [u64::MAX] } else { target };
    let quality = [u32::from(choices.byte()) << 9];
    let passes = [choices.byte()];
    let layers = match choices.below(4) {
        0 => GeneralEncodeLayers::Bytes(&target),
        1 => GeneralEncodeLayers::PsnrMillidecibels(&quality),
        2 => GeneralEncodeLayers::Passes(&passes),
        _ => GeneralEncodeLayers::One,
    };
    let volume = GeneralEncodeVolume::new(ProgressionOrder::Cprl);
    let volumes = [
        volume.with_resolutions(0, levels),
        volume.with_resolutions(levels, levels + 1),
    ];
    let comments = [GeneralEncodeComment::Latin(&COMMENT); 9];
    let comments = match choices.below(8) {
        0 => &comments[..usize::from(choices.below(10))],
        _ => &[],
    };
    let mut markers = GeneralEncodeMarkers::default()
        .with_quality_layers(layers)
        .with_start_of_packet(choices.flag())
        .with_end_of_packet_header(choices.flag())
        .with_tile_part_lengths(true)
        .with_packet_lengths(choices.flag())
        .with_comments(comments)
        .with_progression_volumes(if is_4k { &volumes } else { &[] });

    // At most one constraint is broken, so that the refusal has one reason.
    let (mut bits, mut signed, mut count, mut origin) = (12, false, 3, (0, 0));
    let mut separation = (1, 1);
    let fault = match choices.below(64) {
        0 => {
            rate = GeneralEncodeFrameRate::new(most_frames * 1_001 + 1, 1_001);
            "frame_rate"
        }
        1 => {
            rate.seconds = 0;
            "frame_rate"
        }
        2 => {
            width = widest.0 + 1;
            "image size"
        }
        3 => {
            origin = (1, 0);
            "image origin"
        }
        4 if width > 1 => {
            options = options.with_tile_size(width - 1, u32::MAX);
            "tile_size"
        }
        5 => {
            count = 1 + choices.below(2);
            options = options.with_component_transform(false);
            "component count"
        }
        6 => {
            separation = (1, 2);
            "separation"
        }
        7 => {
            bits = 9 + choices.below(3);
            "bits_per_sample"
        }
        8 => {
            signed = true;
            "signed"
        }
        9 => {
            options.decomposition_levels = if is_4k { 0 } else { 6 };
            "decomposition_levels"
        }
        10 => {
            let passes = GeneralEncodeHtPasses::Cleanup;
            options = options.with_block_coder(GeneralEncodeBlockCoder::HighThroughput(passes));
            "block_coder"
        }
        11 => {
            options =
                options.with_code_block_style(GeneralEncodeCodeBlockStyle::TERMINATE_EACH_PASS);
            "code_block_style"
        }
        12 => {
            options = options.with_code_block_exponents(5, 6);
            "code_block_exponents"
        }
        13 => {
            options = options.with_precinct_exponents([(8, 8); 33]);
            "precinct_exponents"
        }
        14 => {
            options = options.with_progression(ProgressionOrder::Rpcl);
            "progression"
        }
        15 => {
            options = options.with_tile_parts(GeneralEncodeTileParts::Single);
            "tile_parts"
        }
        16 => {
            markers = markers.with_progression_volumes(if is_4k { &[] } else { &volumes[1..] });
            "progression_volumes"
        }
        17 => {
            markers = markers.with_packet_headers(GeneralEncodePacketHeaders::MainHeader);
            "packet_headers"
        }
        18 => {
            markers = markers.with_tile_part_lengths(false);
            "tile_part_lengths"
        }
        19 => {
            markers = markers.with_quality_layers(GeneralEncodeLayers::Passes(&[1, 2]));
            "quality_layers"
        }
        _ => "",
    };
    if separation != (1, 1) || signed && choices.flag() {
        options = options.with_component_transform(false);
    }
    if fault == "separation" {
        quantization = GeneralEncodeQuantization::Reversible;
    }
    let profile = if is_4k {
        GeneralEncodeProfile::Cinema4k(rate)
    } else {
        GeneralEncodeProfile::Cinema2k(rate)
    };

    let mut noise = choices.0.iter().copied().cycle();
    let mut state = 0x9e37_79b9_u32;
    let mut planes: [Vec<u8>; 3] = Default::default();
    let height_of = height.div_ceil(u32::from(separation.1));
    for (index, plane) in planes.iter_mut().enumerate() {
        for _ in 0..width * height_of {
            state = state.rotate_left(5) ^ u32::from(noise.next().unwrap_or(0x5a));
            state = state.wrapping_mul(0x9e37_79b1);
            let sample = (state >> (32 - u32::from(bits))) as u16;
            let sample = match (signed, alone && index > 0) {
                (_, true) => 0,
                (true, _) => sample >> 1,
                (false, _) => sample,
            };
            plane.extend_from_slice(&sample.to_le_bytes());
        }
    }
    let components: Vec<_> = planes[..usize::from(count)]
        .iter()
        .map(|plane| {
            GeneralEncodeComponent::new(bits, signed, plane, width as usize * 2)
                .with_quantization(quantization)
                .with_separation(separation.0, separation.1)
        })
        .collect();
    let image = GeneralEncodeImage::new(width, height, &components).with_origin(origin.0, origin.1);
    let encode = |profile, threads| {
        encode_with_control(
            &image,
            &options.with_profile(profile),
            &markers,
            &GeneralEncodeControl::default().with_max_threads(threads),
        )
    };

    let encoded = encode(profile, 1);
    assert_eq!(encode(profile, 3), encoded, "threads changed the result");
    if !fault.is_empty() {
        let refused = |result| match result {
            Err(GeneralEncodeError::InvalidParameter { parameter, .. }) => parameter == fault,
            _ => false,
        };
        let required = requirements(&image, &options.with_profile(profile), &markers);
        assert!(refused(encoded.clone().map(drop)), "{fault}: {encoded:?}");
        assert!(refused(required.map(drop)), "{fault}");
        return;
    }
    let (Some(frame), Some(component)) = (profile.max_frame_bytes(), profile.max_component_bytes())
    else {
        unreachable!("a profile with a rate has limits");
    };
    let sized = matches!(layers, GeneralEncodeLayers::Bytes(_));
    let codestream = match encoded {
        Ok(codestream) => codestream,
        // Without the profile the frame is written, and is as large as said.
        Err(GeneralEncodeError::LimitExceeded {
            resource,
            requested,
            limit,
        }) if !sized => {
            let whole = encode(GeneralEncodeProfile::Unrestricted, 1).expect("no limit is left");
            let found = match resource {
                "cinema frame bytes" => {
                    assert_eq!(limit, frame);
                    whole.len() as u64 == requested
                }
                "cinema component bytes" => {
                    assert_eq!(limit, component);
                    tile_parts(&whole)[..3].contains(&requested)
                }
                other => panic!("{other} limits a frame"),
            };
            assert!(found && requested > limit, "{resource}: {requested}");
            return;
        }
        Err(GeneralEncodeError::LayerTargetTooSmall { needed, target, .. }) if sized => {
            assert!(needed > target);
            return;
        }
        Err(GeneralEncodeError::LayerTargetTooHigh { .. })
            if matches!(layers, GeneralEncodeLayers::PsnrMillidecibels(_)) =>
        {
            return;
        }
        Err(error) => panic!("a frame that keeps its profile failed: {error}"),
    };
    assert_eq!(codestream[6..8], [0, 3 + u8::from(is_4k)]);
    let parts = tile_parts(&codestream);
    assert_eq!(parts.len(), if is_4k { 6 } else { 3 });
    assert!(codestream.len() as u64 <= frame.min(if sized { target[0] } else { u64::MAX }));
    assert!(parts[..3].iter().all(|bytes| *bytes <= component));
    if !sized {
        // The profile changes what the codestream declares and nothing else.
        let mut free = encode(GeneralEncodeProfile::Unrestricted, 1).expect("the same frame");
        free[7] = codestream[7];
        assert!(free == codestream);
    }
    let decoded = decode(&codestream, None).expect("the frame decodes");
    let whole = matches!(layers, GeneralEncodeLayers::One);
    if whole && quantization == GeneralEncodeQuantization::Reversible {
        for (component, plane) in decoded.components.iter().zip(&planes) {
            assert!(component.samples == *plane);
        }
    }
}

/// The length of each tile-part, whose headers count them.
fn tile_parts(codestream: &[u8]) -> Vec<u64> {
    let number = |at: usize, bytes: usize| {
        codestream[at..at + bytes]
            .iter()
            .fold(0, |sum, byte| sum << 8 | usize::from(*byte))
    };
    let mut at = 2;
    while number(at, 2) != 0xff90 {
        at += 2 + number(at + 2, 2);
    }
    let mut parts = Vec::new();
    let mut counts = Vec::new();
    while number(at, 2) == 0xff90 {
        let length = number(at + 6, 4);
        assert_eq!(number(at + 10, 1), parts.len());
        counts.push(number(at + 11, 1));
        parts.push(length as u64);
        at += length;
    }
    assert_eq!(codestream[at..], [0xff, 0xd9]);
    assert!(counts.iter().all(|count| *count == parts.len()));
    parts
}
