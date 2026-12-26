//! Materialise the project-authored RGB oracle and codestream for native tests,
//! the general-path codestreams with the Rust facade's decoded planes, the JP2
//! and JPH files with the facade's rendered and component results, the bytes that
//! the facade encodes the images of the native encoding tests to, and the JPX and
//! Motion JPEG 2000 files with what the facade says of each.
use std::path::PathBuf;

include!("../tests/native/general_fixtures.rs");
include!("../tests/native/container_fixtures.rs");
include!("../tests/native/encode_fixtures.rs");
include!("../tests/native/part2_fixtures.rs");
include!("../tests/native/file_fixtures.rs");
include!("../tests/native/jpx_fixtures.rs");
include!("../tests/native/jpx_answers.rs");
include!("../tests/native/mj2_fixtures.rs");
include!("../tests/native/mj2_answers.rs");

fn main() {
    let destination = PathBuf::from(std::env::args_os().nth(1).expect("fixture directory"));
    std::fs::create_dir_all(&destination).unwrap();
    write_missing_packets(&destination);
    let fixture = emuella_j2k_test_support::native_planes::reversible_mct_region_fixture();
    std::fs::write(destination.join("rgb-mct-256x192.j2k"), fixture.tnsot_one).unwrap();
    let mut rgb = Vec::with_capacity((fixture.width * fixture.height * 3) as usize);
    for index in 0..fixture.planes[0].len() {
        for plane in &fixture.planes {
            rgb.push(plane[index]);
        }
    }
    std::fs::write(destination.join("rgb-mct-256x192.rgb"), rgb).unwrap();

    // Each expected file concatenates the in-memory facade's packed planes in
    // output order, for the native consumers to compare with C ABI copies.
    for general in general_fixtures() {
        std::fs::write(
            destination.join(format!("{}.j2k", general.name)),
            &general.bytes,
        )
        .unwrap();
        let source = emuella_j2k::SliceSource::new(&general.bytes);
        let decoder = emuella_j2k::SourceDecoder::open(source).unwrap();
        for (index, case) in GENERAL_CASES.iter().enumerate() {
            let options = case.options();
            let image = emuella_j2k::decode_partial(&general.bytes, &options)
                .unwrap_or_else(|error| panic!("{} case {index}: {error}", general.name));
            let (positioned, work) = decoder.decode_with_work(&options, None).unwrap();
            assert_eq!(image, positioned);
            // Native-endian u64 fields for the consumers built on this host.
            // Each descriptor and the work report have ten values, in the
            // order compared in general.h, independent of the C conversion.
            let mut fields = vec![
                work.code_blocks_decoded,
                work.tier1_coefficients,
                work.dwt_samples,
                work.synthesis_coefficients_loaded,
                work.synthesis_horizontal_values,
                work.synthesis_vertical_values,
                work.synthesis_lifting_updates,
                work.synthesis_output_samples,
                work.windowed_synthesis_component_tiles,
                work.full_synthesis_component_tiles,
            ];
            for component in &image.component_info {
                let format = component.sample_format;
                fields.extend([
                    u64::from(component.source_component.unwrap()),
                    u64::from(format.bits_per_sample),
                    u64::from(format.signed),
                    match format.byte_order {
                        None => 0,
                        Some(emuella_j2k::SampleEndian::Little) => 1,
                        Some(emuella_j2k::SampleEndian::Big) => 2,
                    },
                    u64::from(component.horizontal_separation),
                    u64::from(component.vertical_separation),
                    u64::from(component.width),
                    u64::from(component.height),
                    u64::from(component.x_origin),
                    u64::from(component.y_origin),
                ]);
            }
            std::fs::write(
                destination.join(format!("{}-{index}.observations", general.name)),
                fields
                    .into_iter()
                    .flat_map(u64::to_ne_bytes)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
            let emuella_j2k::ImageData::Planes(planes) = image.data else {
                panic!("{} case {index}: facade output is not planar", general.name);
            };
            std::fs::write(
                destination.join(format!("{}-{index}.planes", general.name)),
                planes.concat(),
            )
            .unwrap();
        }
    }

    // Each expectation holds the status and feature numbers, the colour model
    // number and the output component count; a successful case also has the
    // facade's packed planes in output order.
    for container in container_fixtures() {
        std::fs::write(
            destination.join(format!("{}.{}", container.name, container.extension)),
            &container.bytes,
        )
        .unwrap();
        for (index, case) in CONTAINER_CASES.iter().enumerate() {
            let expectation = match case.facade(&container.bytes) {
                Ok(image) => {
                    let emuella_j2k::ImageData::Planes(planes) = image.data else {
                        panic!(
                            "{} case {index}: facade output is not planar",
                            container.name
                        );
                    };
                    std::fs::write(
                        destination.join(format!("{}-{index}.planes", container.name)),
                        planes.concat(),
                    )
                    .unwrap();
                    [
                        0,
                        0,
                        expected_color_model(image.info.color_model),
                        u8::try_from(planes.len()).unwrap(),
                    ]
                }
                Err(error) => {
                    let [status, feature] = expected_refusal(&error);
                    [status, feature, 0, 0]
                }
            };
            std::fs::write(
                destination.join(format!("{}-{index}.expect", container.name)),
                expectation,
            )
            .unwrap();
        }
    }

    let staged = part2_together().swap_remove(1);
    std::fs::write(
        destination.join("encode-part2.bin"),
        staged.encode().unwrap(),
    )
    .unwrap();
    for encoded in encode_fixtures() {
        std::fs::write(
            destination.join(format!("{}.bin", encoded.name)),
            encoded.bytes,
        )
        .unwrap();
    }

    let described = described_file();
    let rendered = emuella_j2k::decode(&described, &described_options()).unwrap();
    let emuella_j2k::ImageData::Planes(planes) = rendered.data else {
        panic!("described: facade output is not planar");
    };
    std::fs::write(destination.join("described.jph"), &described).unwrap();
    std::fs::write(destination.join("described.planes"), planes.concat()).unwrap();
    std::fs::write(destination.join("described.icc"), described_icc_profile()).unwrap();

    // A JPX file that also lists JP2. Two distinct constant grey planes make
    // the ordinary reader's first image and explicit layer selection observable.
    let streams = [11, 82].map(|value| {
        emuella_j2k::JpxCodestreamSource::new(jpx_codestream((3, 2), &[8], |_, _, _| value))
    });
    let layers = emuella_j2k::JpxContents::new(streams.into(), jpx_color(17));
    let jpx = emuella_j2k::write_jpx(&layers).unwrap();
    let dual = jpx_add(&jpx, b"ftyp", 8, b"jp2 ");
    std::fs::write(destination.join("jpx-two-images.jpx"), dual).unwrap();

    let shared = jpx_fixtures(&grey_icc_profile());
    for fixture in shared
        .iter()
        .chain(&jpx_color_fixtures(&described_icc_profile()))
    {
        let file = |kind| destination.join(format!("jpx-{}.{kind}", fixture.name));
        std::fs::write(file("jpx"), &fixture.bytes).unwrap();
        std::fs::write(file("answers"), jpx_answers(&fixture.bytes)).unwrap();
    }
    for fixture in mj2_fixtures(&grey_icc_profile()) {
        let file = |kind| destination.join(format!("mj2-{}.{kind}", fixture.name));
        std::fs::write(file("mj2"), &fixture.bytes).unwrap();
        std::fs::write(file("answers"), mj2_answers(&fixture.bytes)).unwrap();
    }
    let many = jpx_many_layers(&grey_icc_profile());
    std::fs::write(destination.join("jpx-many_layers.jpx"), &many).unwrap();
    let last = jpx_last_layer_answer(&many);
    std::fs::write(destination.join("jpx-many_layers.answers"), last).unwrap();
}
