//! Allocation-only diagnostic: the bytes that a general encode holds beside
//! those that its `max_working_bytes` counts.
//!
//! ```sh
//! cargo run --release -p emuella-j2k-test-support --example general_encode_allocations
//! ```
//!
//! For each square image it finds the least `max_working_bytes` with which a
//! serial encode succeeds, and the most bytes that such an encode holds, into
//! output storage reserved beforehand. The first must not be less than the
//! second. Nor may an encode on four threads hold more than any of several
//! larger limits, which let it have two, three and then all of them. The
//! workspace tests share the images and do the same. Two tall tiles test the
//! production transform grain at fixed limits, including failed attempts.
#![allow(unsafe_code)]
#[path = "support/allocation_meter.rs"]
mod allocation_meter;

use emuella_j2k::{
    GeneralEncodeArray, GeneralEncodeBlockCoder as Coder, GeneralEncodeBypassStart,
    GeneralEncodeCodeBlockStyle as Style, GeneralEncodeComponent, GeneralEncodeComponentCollection,
    GeneralEncodeComponentStage, GeneralEncodeControl, GeneralEncodeDecomposition,
    GeneralEncodeHtPasses as Passes, GeneralEncodeImage, GeneralEncodeIrreversibleKernel,
    GeneralEncodeKernel, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePacketHeaders, GeneralEncodePart2, GeneralEncodePart2Component,
    GeneralEncodePointTable, GeneralEncodePointTransform, GeneralEncodeQuantization,
    GeneralEncodeRegion, GeneralEncodeSplit as Split, GeneralEncodeStep, GeneralEncodeTileParts,
    J2kError, encode_general_into, encode_general_with, general_encode_requirements,
};
use sha2::{Digest, Sha256};

/// Words of an xorshift generator, cut to samples of `bits` in `bytes` each.
fn noise(samples: usize, bits: u8, bytes: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_u32;
    (0..samples)
        .flat_map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> (32 - bits)).to_le_bytes().into_iter().take(bytes)
        })
        .collect()
}

struct Measured {
    /// The encoder's own count of what an image needs before its coded data.
    required: u64,
    /// The least `max_working_bytes` that encodes the image on one thread.
    counted: u64,
    /// The most bytes held under that limit.
    held: u64,
}

/// Find the least limit to within 256 bytes.
fn measure(
    image: &GeneralEncodeImage<'_>,
    options: &GeneralEncodeOptions,
    markers: &GeneralEncodeMarkers<'_>,
) -> Result<Measured, J2kError> {
    let codestream = encode_general_with(image, options, markers, &Default::default())?;
    // Pointers and packet headers move the rest of the codestream up.
    let mut output = Vec::with_capacity(2 * codestream.len());
    let mut encode = |threads, max_working_bytes| {
        output.clear();
        let control = GeneralEncodeControl::default()
            .with_max_threads(threads)
            .with_max_working_bytes(max_working_bytes);
        let baseline = allocation_meter::reset();
        let result = encode_general_into(image, &mut output, options, markers, &control);
        let held = allocation_meter::peak_since(baseline) as u64;
        match result {
            Ok(()) => {
                assert_eq!(output, codestream, "a limit changed the codestream");
                assert!(
                    held <= max_working_bytes,
                    "{threads} threads held {held} bytes of {max_working_bytes}"
                );
                Ok(Some(held))
            }
            Err(J2kError::LimitExceeded { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    };
    let required = general_encode_requirements(image, options, markers)?.working_bytes;
    let (mut refused, mut counted) = (required - 1, 2 * required);
    let mut held = loop {
        match encode(1, counted)? {
            Some(held) => break held,
            None => (refused, counted) = (counted, 2 * counted),
        }
    };
    while counted - refused > 256 {
        let middle = refused.midpoint(counted);
        match encode(1, middle)? {
            Some(less) => (counted, held) = (middle, less),
            None => refused = middle,
        }
    }
    // By quarters of the least, and by halves from twice that on.
    for quarters in (4..8).chain((8..=16).step_by(2)) {
        encode(4, counted * quarters / 4)?.expect("threads leave the image its limit");
    }
    Ok(Measured {
        required,
        counted,
        held,
    })
}

/// Measure one in `parts` of the cases, from number `part` on, print each, and
/// return the fewest bytes to spare.
fn run(part: usize, parts: usize) -> Result<u64, J2kError> {
    let every = Style::BYPASS
        .with(Style::RESET_CONTEXTS)
        .with(Style::TERMINATE_EACH_PASS)
        .with(Style::VERTICALLY_CAUSAL)
        .with(Style::PREDICTABLE_TERMINATION)
        .with(Style::SEGMENTATION_SYMBOLS);
    let base = GeneralEncodeOptions::default().with_decomposition_levels(2);
    let colour = base.with_component_transform(true);
    let refinement = base.with_block_coder(Coder::HighThroughput(Passes::Refinement));
    let mixed = base.with_block_coder(Coder::Mixed(Passes::Refinement));
    let step = GeneralEncodeStep::new(14, 0).expect("the step is in range");
    let reversible = GeneralEncodeQuantization::Reversible;
    let derived = GeneralEncodeQuantization::ScalarDerived(step);
    let none = GeneralEncodeMarkers::default();
    let pointers = none
        .with_tile_part_lengths(true)
        .with_packet_lengths(true)
        .with_packet_headers(GeneralEncodePacketHeaders::MainHeader);
    let every_pass: Vec<u8> = (1..=60).collect();
    let layers = none.with_quality_layers(GeneralEncodeLayers::Passes(&every_pass));
    let pointers_to_layers = pointers.with_quality_layers(layers.quality_layers);
    // Half of what noise of 16 bits takes, in many small layers.
    let sizes: Vec<u64> = (1..=60).map(|layer| 1500 * layer).collect();
    let sized = none.with_quality_layers(GeneralEncodeLayers::Bytes(&sizes));
    let most: Vec<u32> = vec![1000, 4000, u32::MAX];
    let rated = pointers.with_quality_layers(GeneralEncodeLayers::MillibitsPerSample(&most));
    let qualities: Vec<u32> = (1..=60).map(|layer| 800 * layer).collect();
    let good = none.with_quality_layers(GeneralEncodeLayers::PsnrMillidecibels(&qualities));
    // A table of 2^16 samples, which only the larger image has, takes as much
    // as a plane of those.
    let point = GeneralEncodePointTable::new(16, &[0, 1000, 65535], 12);
    let point = [GeneralEncodePart2Component::default()
        .with_point_transform(GeneralEncodePointTransform::Table(point)); 3];
    let transformed =
        |count| none.with_part2(GeneralEncodePart2::default().with_components(&point[..count]));
    let trellis = [GeneralEncodePart2Component::default().with_trellis(true); 3];
    let trellis = |count| GeneralEncodePart2::default().with_components(&trellis[..count]);
    // As many sub-bands as a level can have, and a kernel that takes lines of
    // floating point.
    let deep = GeneralEncodeDecomposition::new(&[Split::Both; 3])
        .with_sub_levels(&[3], &[Split::Both; 15]);
    let across = GeneralEncodeDecomposition::new(&[Split::Horizontal; 4]);
    let kernel = GeneralEncodeKernel::Irreversible(GeneralEncodeIrreversibleKernel::new(
        false,
        1.12,
        &[&[-0.4], &[0.25, 0.05]],
    ));
    let of = GeneralEncodePart2Component::default();
    let deep_alone = [of.with_decomposition(deep); 3];
    let shaped = [of.with_decomposition(deep).with_kernel(kernel); 3];
    let across = [of.with_decomposition(across); 3];
    let every_own = [of
        .with_decomposition(deep)
        .with_kernel(kernel)
        .with_trellis(true); 3];
    let own = |own| GeneralEncodePart2::default().with_components(own);
    // Three planes are held at once here, and there the arrays of 120 small
    // ones take more than all else.
    let array = [1, 1, 0, 1, 0, 1, 1, -1, -1];
    let indices = [0, 1, 2];
    let mixed_three = [GeneralEncodeComponentCollection::new(&indices, &indices)
        .with_array(GeneralEncodeArray::Signed16(&array))];
    let mixed_three = [GeneralEncodeComponentStage::new(&mixed_three)];
    let staged = GeneralEncodePart2::default().with_component_stages(&mixed_three);
    let many: Vec<u16> = (0..120).collect();
    let large: Vec<f32> = (0..120 * 120)
        .map(|place| if place % 121 == 0 { 900.0 } else { 1.0 })
        .collect();
    let mixed_many = [GeneralEncodeComponentCollection::new(&many, &many)
        .with_array(GeneralEncodeArray::Float32(&large))];
    let mixed_many = [GeneralEncodeComponentStage::new(&mixed_many)];
    let widely_staged = GeneralEncodePart2::default().with_component_stages(&mixed_many);
    // Two segments for each bit-plane but the first.
    let start = GeneralEncodeBypassStart::SecondBitplane;
    let raw = GeneralEncodePart2::default().with_bypass_start(start);
    let bypass = base.with_code_block_style(Style::BYPASS);
    let mut spare = u64::MAX;
    println!("case,side,components,bits,required,counted,held,spare");
    let cases = [
        (
            "one block",
            64,
            1,
            27,
            reversible,
            base.with_decomposition_levels(0),
            none,
        ),
        (
            "one block of both kinds",
            64,
            1,
            27,
            reversible,
            mixed.with_decomposition_levels(0),
            none,
        ),
        ("classic", 256, 1, 16, reversible, base, none),
        (
            "every style",
            256,
            1,
            16,
            reversible,
            base.with_code_block_style(every),
            none,
        ),
        (
            "least blocks",
            128,
            1,
            16,
            reversible,
            base.with_code_block_exponents(2, 2),
            pointers,
        ),
        (
            "wide blocks",
            256,
            1,
            16,
            reversible,
            base.with_code_block_exponents(10, 2),
            none,
        ),
        ("layers", 256, 1, 16, reversible, base, layers),
        (
            "layers of least blocks",
            128,
            1,
            16,
            reversible,
            base.with_code_block_exponents(2, 2)
                .with_code_block_style(every),
            pointers_to_layers,
        ),
        (
            "layers of target sizes",
            256,
            1,
            16,
            reversible,
            base,
            sized,
        ),
        (
            "target sizes and least blocks",
            128,
            1,
            16,
            reversible,
            base.with_code_block_exponents(2, 2)
                .with_code_block_style(every)
                .with_precinct_exponents([(3, 3); 33]),
            none.with_quality_layers(rated.quality_layers),
        ),
        (
            "target sizes and tiles",
            256,
            3,
            16,
            derived,
            colour.with_tile_size(48, 80),
            rated,
        ),
        (
            "layers of target qualities",
            256,
            1,
            16,
            reversible,
            base,
            good,
        ),
        (
            "target qualities and tiles",
            256,
            3,
            16,
            derived,
            colour.with_tile_size(48, 80),
            good,
        ),
        (
            "layers of one block of both kinds",
            64,
            1,
            27,
            reversible,
            mixed.with_decomposition_levels(0),
            none.with_quality_layers(rated.quality_layers),
        ),
        (
            "high-throughput layers",
            128,
            1,
            16,
            reversible,
            refinement.with_code_block_exponents(2, 2),
            pointers_to_layers,
        ),
        (
            "high-throughput target sizes",
            256,
            1,
            16,
            reversible,
            refinement,
            sized,
        ),
        (
            "target sizes of least blocks of both kinds",
            128,
            1,
            16,
            reversible,
            mixed.with_code_block_exponents(2, 2),
            sized,
        ),
        (
            "high-throughput target qualities and tiles",
            256,
            3,
            16,
            derived,
            refinement
                .with_component_transform(true)
                .with_tile_size(48, 80),
            good,
        ),
        ("high-throughput", 384, 1, 16, reversible, refinement, none),
        ("both kinds", 384, 1, 16, reversible, mixed, none),
        ("quantised colour", 256, 3, 16, derived, colour, none),
        (
            "point transform",
            384,
            1,
            16,
            reversible,
            base,
            transformed(1),
        ),
        (
            "point transforms and tiles",
            384,
            3,
            16,
            derived,
            colour.with_tile_size(256, 256),
            transformed(3),
        ),
        (
            "trellis",
            384,
            1,
            16,
            derived,
            base,
            none.with_part2(trellis(1)),
        ),
        (
            "trellis of one block of both kinds",
            64,
            1,
            16,
            derived,
            mixed.with_decomposition_levels(0),
            sized.with_part2(trellis(1)),
        ),
        (
            "trellis and target qualities",
            256,
            3,
            16,
            derived,
            colour,
            good.with_part2(trellis(3)),
        ),
        (
            "decomposition",
            192,
            3,
            16,
            reversible,
            base.with_decomposition_levels(3),
            none.with_part2(own(&deep_alone)),
        ),
        (
            "decomposition across alone",
            384,
            1,
            8,
            reversible,
            base.with_decomposition_levels(4),
            none.with_part2(own(&across[..1])),
        ),
        (
            "decomposition, kernel and target qualities",
            256,
            1,
            16,
            derived,
            base.with_decomposition_levels(3),
            good.with_part2(own(&shaped[..1])),
        ),
        (
            "decomposition, kernel and tiles",
            192,
            3,
            16,
            derived,
            base.with_decomposition_levels(3).with_tile_size(96, 80),
            pointers.with_part2(own(&shaped)),
        ),
        (
            "bypass start",
            384,
            1,
            16,
            reversible,
            bypass,
            none.with_part2(raw),
        ),
        (
            "bypass start of one block",
            64,
            1,
            27,
            reversible,
            bypass.with_decomposition_levels(0),
            none.with_part2(raw),
        ),
        (
            "bypass start, layers and least blocks",
            128,
            1,
            16,
            reversible,
            bypass.with_code_block_exponents(2, 2),
            pointers_to_layers.with_part2(raw),
        ),
        (
            "bypass start, target sizes and least blocks",
            128,
            1,
            16,
            reversible,
            bypass.with_code_block_exponents(2, 2),
            sized.with_part2(raw),
        ),
        (
            "every extension and target sizes",
            192,
            3,
            16,
            derived,
            bypass.with_decomposition_levels(3).with_tile_size(96, 80),
            sized.with_part2(
                raw.with_components(&every_own)
                    .with_component_stages(&mixed_three),
            ),
        ),
        (
            "component stages",
            192,
            3,
            16,
            derived,
            base,
            none.with_part2(staged),
        ),
        (
            "component stages, target qualities and tiles",
            128,
            3,
            16,
            derived,
            mixed.with_tile_size(48, 80),
            good.with_part2(staged),
        ),
        (
            "component stages after point transforms",
            192,
            3,
            16,
            derived,
            base,
            none.with_part2(staged.with_components(&point)),
        ),
        (
            "component stages of many components",
            4,
            120,
            16,
            derived,
            base,
            none.with_part2(widely_staged),
        ),
        (
            "tiles",
            256,
            3,
            16,
            reversible,
            colour
                .with_tile_size(48, 80)
                .with_tile_parts(GeneralEncodeTileParts::ByResolution),
            pointers,
        ),
    ];
    let of_region = [
        ("region", 384, 1, 8, reversible, base, none),
        (
            "regions of colour and target sizes",
            256,
            3,
            8,
            derived,
            colour,
            sized,
        ),
        (
            "trellis of regions and target sizes",
            256,
            3,
            8,
            derived,
            refinement.with_component_transform(true),
            sized.with_part2(trellis(3)),
        ),
        (
            "regions of least blocks of both kinds",
            128,
            1,
            8,
            reversible,
            mixed.with_code_block_exponents(2, 2),
            sized,
        ),
        (
            "regions and tiles",
            256,
            3,
            8,
            reversible,
            colour.with_tile_size(48, 80),
            pointers,
        ),
    ];
    let cases = cases.map(|case| (case, false)).into_iter();
    let cases = cases.chain(of_region.map(|case| (case, true)));
    for (case, has_region) in cases.skip(part).step_by(parts) {
        let (name, side, count, bits, quantization, options, markers) = case;
        let bytes = usize::from(bits).div_ceil(8);
        let samples = noise(side * side, bits, bytes);
        let mut component = GeneralEncodeComponent::new(bits, false, &samples, bytes * side)
            .with_quantization(quantization);
        let mask: Vec<u8> = (0..side * side).map(|at| u8::from(at % 7 == 0)).collect();
        if has_region {
            component = component.with_region(GeneralEncodeRegion::Mask {
                samples: &mask,
                stride_bytes: side,
            });
        }
        let components = vec![component; count];
        let image = GeneralEncodeImage::new(side as u32, side as u32, &components);
        let Measured {
            required,
            counted,
            held,
        } = measure(&image, &options, &markers)?;
        println!(
            "{name},{side},{count},{bits},{required},{counted},{held},{}",
            counted - held
        );
        spare = spare.min(counted - held);
    }
    Ok(spare)
}

/// Eight and four grains of 65536 samples in a single plane. Tall columns make
/// even two 16-column panels larger than the block coder's 128 KiB allowance.
/// Sparse impulses keep the coded data small enough to test a tight limit
/// without searching for it over repeated large encodes.
fn transform_limits() -> Result<(), J2kError> {
    let options = GeneralEncodeOptions::default().with_decomposition_levels(2);
    let plain = GeneralEncodeMarkers::default();
    let rated = plain.with_quality_layers(GeneralEncodeLayers::Bytes(&[192, 512]));
    let reversible = GeneralEncodeQuantization::Reversible;
    let step = GeneralEncodeStep::new(8, 0).expect("the step is in range");
    let derived = GeneralEncodeQuantization::ScalarDerived(step);
    let height = 4097;
    // Full serial codestreams from a1d6ca6993b8c81100dee5b0d72356776cbc7802.
    for (width, quantization, markers, plane, lines, reference) in [
        (
            129,
            reversible,
            plain,
            4,
            12,
            "e9401cea5a0345dfa4a24d0a59db1c23c2e1e9f04234988185a50af8b24f7cfd",
        ),
        (
            65,
            derived,
            rated,
            12,
            16,
            "a71dd38b42adb5a90792843f02985e4fbee781892eee57d7411e0eb392a378cf",
        ),
    ] {
        let stride = width + 3;
        let mut components =
            [GeneralEncodeComponent::new(8, false, &[], stride).with_quantization(quantization)];
        let image =
            GeneralEncodeImage::new(width as u32, height as u32, &components).with_origin(1, 3);
        // Before samples exist, count the serial planes, lines and block coder
        // alone. The retained tile search has its own additional requirements.
        assert_eq!(
            general_encode_requirements(&image, &options, &plain)?.working_bytes,
            (width * height * plane + height * lines + (128 << 10)) as u64
        );
        let required = general_encode_requirements(&image, &options, &markers)?.working_bytes;
        let mut samples = vec![128; (height - 1) * stride + width];
        for (x, y) in [(0, 0), (15, 1), (16, 2048), (width - 1, height - 1)] {
            samples[y * stride + x] = 255;
        }
        components[0].samples = &samples;
        let image =
            GeneralEncodeImage::new(width as u32, height as u32, &components).with_origin(1, 3);
        let tight = required + (64 << 10);
        let roomy = required + (4 << 20);
        let serial = GeneralEncodeControl::default()
            .with_max_threads(1)
            .with_max_working_bytes(tight);
        let expected = encode_general_with(&image, &options, &markers, &serial)?;
        let digest: String = Sha256::digest(&expected)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(digest, reference);
        let length = expected.len() as u64;
        let prefix = b"kept";
        let mut output = Vec::with_capacity(prefix.len() + expected.len());
        output.extend_from_slice(prefix);
        let capacity = output.capacity();
        let mut encode = |working, limit| {
            output.truncate(prefix.len());
            let control = GeneralEncodeControl::default()
                .with_max_threads(8)
                .with_max_working_bytes(working)
                .with_max_output_bytes(limit);
            let baseline = allocation_meter::reset();
            let result = encode_general_into(&image, &mut output, &options, &markers, &control);
            let held = allocation_meter::peak_since(baseline) as u64;
            eprintln!(
                "{width}x{height} required={required} limit={working} held={held} \
                 output_limit={limit} output_capacity={capacity}"
            );
            assert!(held <= working, "held {held} bytes of {working}");
            assert_eq!(output.capacity(), capacity);
            if result.is_ok() {
                assert_eq!(output.split_at(prefix.len()), (&prefix[..], &expected[..]));
            } else {
                assert_eq!(output, prefix);
            }
            result
        };
        assert_eq!(
            encode(required - 1, length),
            Err(J2kError::LimitExceeded {
                limit: "max_working_bytes",
                requested: required,
                maximum: required - 1,
            })
        );
        let short = encode(roomy, length - 1);
        assert!(
            matches!(short, Err(J2kError::LimitExceeded { limit: "max_output_bytes", requested, maximum })
                if requested > maximum && maximum == length - 1),
            "{short:?}"
        );
        // Recover in the same output storage with room for no extra panels,
        // then some, then all. The meter includes any serial retry.
        for working in [tight, required + (2 << 20), roomy] {
            encode(working, length)?;
        }
    }
    Ok(())
}

fn main() -> Result<(), J2kError> {
    println!("least spare: {}", run(0, 1)?);
    transform_limits()
}

/// The meter is one for the process. Split the square images across tests
/// and take turns where tests share a process.
#[cfg(test)]
mod an_encode_holds_no_more_than_it_counts {
    static METER: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn transform_limits() {
        let _turn = METER.lock().unwrap();
        super::transform_limits().expect("the serial budget must suffice");
    }

    macro_rules! shares {
        ($($name:ident: $share:literal,)*) => {
            const SHARES: usize = [$($share),*].len();

            $(
                #[test]
                fn $name() {
                    let _turn = METER.lock().unwrap();
                    super::run($share, SHARES).expect("every case encodes");
                }
            )*
        };
    }

    shares! {
        share_1: 0,
        share_2: 1,
        share_3: 2,
        share_4: 3,
        share_5: 4,
        share_6: 5,
        share_7: 6,
        share_8: 7,
        share_9: 8,
        share_10: 9,
        share_11: 10,
        share_12: 11,
    }
}
