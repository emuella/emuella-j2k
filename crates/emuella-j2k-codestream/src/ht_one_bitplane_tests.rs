//! Zero bit-plane signalling of cleanup-only HT code-blocks, down to
//! sub-bands with a single magnitude bit-plane.
use super::*;

/// The cleanup pass codes the least significant bit-plane, so the bit-planes
/// skipped before it are all but one of the sub-band's, for every number of
/// bit-planes that holds the coefficients.
#[test]
fn zero_bitplanes_are_all_but_the_last_magnitude_plane() {
    let mut plane = alloc::vec![0_i32; 130 * 70];
    plane[0] = 1;
    plane[129] = -1;
    let spec = DecompSubbandSpec {
        index: 0,
        resolution: 0,
        kind: PacketSubbandKind::LowLow,
        x: 0,
        y: 0,
        grid_x0: 0,
        grid_y0: 0,
        width: 130,
        height: 70,
    };
    let mut first = None;
    for planes in 1..=30 {
        let mut segments = Vec::new();
        let band = encode_ht_decomp_subband(130, &plane, spec, planes, &mut segments).unwrap();
        assert_eq!(band.available_bitplanes, planes);
        let included = band
            .code_blocks
            .iter()
            .filter(|block| block.included)
            .map(|block| (block.x, block.y, block.missing_bitplanes))
            .collect::<Vec<_>>();
        assert_eq!(included, [(0, 0, planes - 1), (2, 0, planes - 1)]);
        assert_eq!(first.get_or_insert_with(|| segments.clone()), &segments);
    }
}

/// A 2 × 2 image one above mid-grey has the coefficient 1 in LL and no other.
/// With one guard bit and an exponent of 1, LL has one magnitude bit-plane and
/// its only code-block no zero bit-planes. The first packet header is then, by
/// hand: a packet with data (1), a code-block included in the first layer (1),
/// a zero bit-plane count of 0 (1), one coding pass (0), an unchanged Lblock
/// (0), and the segment's length in three bits. The second packet is empty.
#[test]
fn packet_header_of_a_single_magnitude_plane_signals_no_zero_bitplanes() {
    let encoded = encode_htj2k_grayscale_u8_one_decomp(GrayscaleU8Encode {
        width: 2,
        height: 2,
        samples: &[129; 4],
        stride_bytes: 2,
    })
    .unwrap();
    let qcd = find_marker(&encoded, 0, Marker::Qcd).unwrap();
    assert_eq!(encoded[qcd + 2..qcd + 9], [0, 7, 0x20, 8, 8, 8, 8]);
    let sod = find_marker(&encoded, 0, Marker::Sod).unwrap();
    let packets = &encoded[sod + 2..encoded.len() - 2];
    let length = packets.len() - 2;
    assert!((2..8).contains(&length));
    assert_eq!(packets[0], 0b1110_0000 | length as u8);
    assert_eq!(packets.last(), Some(&0));
}

/// The fixture encoders that share the sub-band coder: several levels, and
/// the reversible component transform.
#[test]
fn fixture_routes_round_trip_a_largest_magnitude_of_one() {
    let (width, height) = (70_u32, 66_u32);
    let at = |x: u32, y: u32| (y * width + x) as usize;
    let mut images = alloc::vec![alloc::vec![129_u8; at(0, height)]];
    let mut pixel = alloc::vec![128_u8; at(0, height)];
    pixel[at(35, 21)] = 127;
    images.push(pixel);
    for samples in &images {
        for levels in 2..=3 {
            let encoded = encode_htj2k_grayscale_u8_decomp_test_fixture(
                GrayscaleU8Encode {
                    width,
                    height,
                    samples,
                    stride_bytes: width as usize,
                },
                levels,
            )
            .unwrap();
            let decoded = decode_general_part1(&encoded, None, None).unwrap();
            assert_eq!(&decoded.components[0].samples, samples);
        }
        // Grey pixels leave the difference components zero; a change of red
        // alone reaches them too.
        for red in [0_u8, 1] {
            let rgb = samples
                .iter()
                .flat_map(|&v| [v + red, v, v])
                .collect::<Vec<_>>();
            for levels in 1..=5 {
                let encoded = encode_htj2k_rgb_u8_reversible_mct_decomp_test_fixture(
                    RgbU8Encode {
                        width,
                        height,
                        samples: &rgb,
                        stride_bytes: width as usize * 3,
                    },
                    levels,
                )
                .unwrap();
                let decoded = decode_general_part1(&encoded, None, None).unwrap();
                for (c, component) in decoded.components.iter().enumerate() {
                    let expected = rgb.iter().skip(c).step_by(3).copied().collect::<Vec<_>>();
                    assert_eq!(component.samples, expected);
                }
            }
        }
    }
}
