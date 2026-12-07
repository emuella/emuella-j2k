//! Materialise the project-authored RGB oracle and codestream for native tests,
//! and the general-path codestreams with the Rust facade's decoded planes.
use std::path::PathBuf;

include!("../tests/native/general_fixtures.rs");

fn main() {
    let destination = PathBuf::from(std::env::args_os().nth(1).expect("fixture directory"));
    std::fs::create_dir_all(&destination).unwrap();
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
        for (index, case) in GENERAL_CASES.iter().enumerate() {
            let image = emuella_j2k::decode_partial(&general.bytes, &case.options())
                .unwrap_or_else(|error| panic!("{} case {index}: {error}", general.name));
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
}
