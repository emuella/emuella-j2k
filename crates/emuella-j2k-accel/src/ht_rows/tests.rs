use super::*;

#[test]
fn dispatch_respects_the_process_override_and_cpu() {
    let backend = std::env::var("EMUELLA_J2K_HT_BACKEND").ok();
    let cpu = std::is_x86_feature_detected!("avx512f")
        && std::is_x86_feature_detected!("avx512bw")
        && std::is_x86_feature_detected!("avx512cd")
        && std::is_x86_feature_detected!("avx512vpopcntdq")
        && std::is_x86_feature_detected!("avx512vbmi2");
    let selected = Kernel::automatic().is_some();
    assert_eq!(
        selected,
        cpu && matches!(backend.as_deref(), None | Some("" | "auto"))
    );
    std::eprintln!("HT row kernel CPU {cpu}, backend {backend:?}, selected {selected}");
}

#[test]
fn reject_inconsistent_geometry_flags_and_bounds() {
    let Some(kernel) = Kernel::automatic() else {
        return;
    };
    for (bytes, limit, skipped, planes) in [
        (0, 0, 0, 1),
        (0, 1, 0, 1),
        (1, 9, 0, 1),
        (2, 8, 0, 1),
        (1, usize::MAX, 0, 1),
        (1, 8, 0, 0),
        (1, 8, 1, 1),
        (1, 8, 29, 31),
    ] {
        assert!(
            kernel
                .start(&[0; 2][..bytes], limit, skipped, planes, false)
                .is_none()
        );
    }
    for position in [0, 7, 8, 15, 16, 23, 24, 31] {
        for invalid in [
            0,
            0xffff_0010,
            0x0003_0010,
            0x0001_1010,
            0x0002_1000,
            0x0002_0110,
        ] {
            let mut rows = kernel.start(&[0], 8, 0, 1, false).unwrap();
            let mut descriptors = [1 << 16; 32];
            descriptors[position] = invalid;
            assert_eq!(rows.reconstruct(&descriptors, &mut [0; 128]), None);
        }
    }
    // Two explicit ones imply mu = 2 at S_blk = 0. A check of
    // the scaled magnitude after halving would miss the overflow.
    for halve in [false, true] {
        let mut rows = kernel.start(&[3], 8, 0, 30, halve).unwrap();
        let mut descriptors = [1 << 16; 32];
        descriptors[31] = 0x0002_0080;
        rows.reconstruct(&descriptors, &mut [0; 128]).unwrap();
        assert_eq!(rows.finish(), None);
    }
}

#[test]
fn exact_windows_match_individual_bit_reads_and_predictors() {
    let Some(kernel) = Kernel::automatic() else {
        return;
    };
    let source: [u8; 500] = core::array::from_fn(|i| (i * 83 + i * i * 7 + 53) as u8);
    let packed = &source[1..];
    for u in 1..=31_u8 {
        for start in 0..8 {
            for layout in 0..4 {
                let mut descriptors = [0; 32];
                let mut cursor = start;
                let mut expected = [0; 128];
                let mut south = [0_u32; 66];
                let mut peak = 0;
                let halve = start % 2 != 0;
                for (q, code) in descriptors.iter_mut().enumerate() {
                    let n = q as u32;
                    let significant = match layout {
                        0 => 15,
                        1 => n % 16,
                        2 if (8..24).contains(&q) => 0,
                        3 if q < 16 => 0,
                        _ => 1 << (n % 4),
                    };
                    let reduced = if u == 1 || layout == 0 {
                        0
                    } else {
                        significant & (n * 13 + 3)
                    };
                    let embedded = reduced & (n * 7 + 5);
                    *code = if significant == 0 {
                        1 << 16
                    } else {
                        (u32::from(u) << 16)
                            | (reduced << 12)
                            | (embedded << 8)
                            | (significant << 4)
                    };
                    for slot in 0..4 {
                        if significant & (1 << slot) == 0 {
                            continue;
                        }
                        let width = u - u8::from(reduced & (1 << slot) != 0);
                        let mut value = (embedded >> slot & 1) << width;
                        for bit in 0..width {
                            let next = (packed[cursor / 8] >> (cursor % 8)) & 1;
                            value |= u32::from(next) << bit;
                            cursor += 1;
                        }
                        let mu = (value >> 1) + 1;
                        let centred = 2 * mu + 1;
                        peak = peak.max(centred);
                        let x = q * 2 + slot / 2;
                        if slot % 2 != 0 {
                            south[x + 1] = 2 * mu - 1;
                        }
                        let magnitude = (centred >> u32::from(halve)) as i32;
                        expected[x + 64 * (slot % 2)] = if value & 1 != 0 {
                            magnitude.wrapping_neg()
                        } else {
                            magnitude
                        };
                    }
                }
                // Leave exactly one fill bit in a physically exact window.
                let limit: usize = cursor + 1;
                let mut rows = kernel
                    .start(&packed[..limit.div_ceil(8)], limit, 29, 30, halve)
                    .unwrap();
                rows.offset = start;
                let mut output = [i32::MIN; 130];
                rows.reconstruct(&descriptors, (&mut output[1..129]).try_into().unwrap())
                    .unwrap();
                assert_eq!(rows.offset, cursor);
                assert_eq!([output[0], output[129]], [i32::MIN; 2]);
                assert_eq!(output[1..129], expected);
                for q in 0..32 {
                    let neighbours = &south[2 * q..2 * q + 4];
                    let west = neighbours[0].max(neighbours[1]);
                    let east = neighbours[2].max(neighbours[3]);
                    let context = u8::from(west != 0) | (u8::from(east != 0) << 2);
                    assert_eq!(rows.contexts()[q], context);
                    let adjustment = west.max(east).max(2).ilog2() - 1;
                    assert_eq!(rows.kappa[q / 16][q % 16], adjustment);
                }
                assert_eq!(
                    rows.finish(),
                    (peak < 1 << 31).then_some(peak >> u32::from(halve))
                );
                // Removing that bit must cause a decline even if all
                // required values still happen to fit in the last byte.
                let mut short = kernel
                    .start(&packed[..cursor.div_ceil(8)], cursor, 29, 30, halve)
                    .unwrap();
                short.offset = start;
                assert_eq!(short.reconstruct(&descriptors, &mut [0; 128]), None);
            }
        }
    }
    std::eprintln!("AVX-512 HT rows executed at all 31 field widths and eight starting alignments");
}
