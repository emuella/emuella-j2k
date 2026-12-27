//! Per-call evidence for scripts/check-platform.py.

use super::*;
use HtCleanupBackend::{Avx2, Avx2Bmi2, Neon, Scalar};
use std::cell::RefCell;
use std::collections::BTreeSet;

std::thread_local! {
    static HITS: RefCell<BTreeSet<&'static str>> = const { RefCell::new(BTreeSet::new()) };
}

pub(super) fn record(kernel: &'static str) {
    HITS.with_borrow_mut(|hits| {
        hits.insert(kernel);
    });
}

fn check_hits(expected: &[&str]) {
    assert_eq!(HITS.take(), expected.iter().copied().collect());
}

#[test]
#[ignore = "requires the requested instruction set"]
fn kernels() {
    for choice in [None, Some("auto")] {
        assert_eq!(
            resolve_dispatch_for_override(choice).unwrap().backend(),
            Scalar
        );
    }
    assert_eq!(
        resolve_dispatch_for_override(Some("other")).unwrap_err(),
        HtCleanupBackendError::UnknownOverride
    );
    let backend = match std::env::var("EMUELLA_J2K_HT_BACKEND").unwrap().as_str() {
        "avx2" => Avx2,
        "avx2-bmi2" => Avx2Bmi2,
        "neon" => Neon,
        other => panic!("expected a vector backend, got {other}"),
    };
    let vector = ht_cleanup_dispatch_for_backend(backend).unwrap();
    assert_eq!(vector.backend(), backend);
    assert_eq!(ht_cleanup_dispatch().unwrap().backend(), backend);
    let unavailable = if backend == Neon { Avx2 } else { Neon };
    assert_eq!(
        ht_cleanup_dispatch_for_backend(unavailable).unwrap_err(),
        HtCleanupBackendError::UnavailableOverride
    );
    let scalar = ht_cleanup_dispatch_for_backend(Scalar).unwrap();
    let neon = backend == Neon;
    assert_eq!(
        transpose_backend(),
        if neon {
            TransposeBackend::Neon
        } else {
            TransposeBackend::Avx2
        }
    );
    lines(neon);
    stripes(neon);
    reconstruction(scalar, vector);
    prepared(scalar, vector);
    refusals(scalar, vector);
    println!(
        "qualified {} inverse53 transpose reconstruct prepared dense codeword dense-codeword refusals",
        backend.name()
    );
}

// Signed wrapping is part of the line kernel contract. Offset the two
// buffers independently and check the updated scratch and guards as well.
fn lines(neon: bool) {
    let (side, low, high, interleave) = if neon {
        (4, "neon-53-low", "neon-53-high", "neon-53-interleave")
    } else {
        (8, "avx2-53-low", "avx2-53-high", "avx2-53-interleave")
    };
    let values = [i32::MIN, -1, 0, i32::MAX, 1, -65535, 65535, 2, -3];
    for n in 1..=67 {
        for start in [0, 1, 3] {
            let mut read = (0..2 * n + start + 1)
                .map(|i| values[(i + n) % values.len()])
                .collect::<Vec<_>>();
            let mut out = vec![123; 2 * n + 4];
            let mut scratch = read.clone();
            let mut expected = out.clone();
            // SAFETY: both distinct slices contain 2*n entries, and n > 0.
            unsafe {
                inverse_reversible_5_3_even_first_low_scalar(
                    scratch[start..].as_mut_ptr(),
                    expected[2..].as_mut_ptr(),
                    n,
                );
            }
            inverse_reversible_5_3_even_first_low(&mut read[start..], &mut out[2..], n).unwrap();
            assert_eq!(out, expected, "band size {n}");
            assert_eq!(read, scratch);
            if n > side {
                check_hits(&[low, high, interleave]);
            } else if n == side {
                check_hits(&[interleave]);
            } else {
                check_hits(&[]);
            }
        }
    }
    use Reversible53Error::*;
    for (n, input, output, error) in [
        (0, 0, 0, Empty),
        (usize::MAX, 0, 0, SizeOverflow),
        (9, 17, 18, InputTooSmall),
        (9, 18, 17, OutputTooSmall),
    ] {
        let mut read = vec![-2; input];
        let mut out = vec![42; output];
        assert_eq!(
            inverse_reversible_5_3_even_first_low(&mut read, &mut out, n),
            Err(error)
        );
        assert_eq!(read, vec![-2; input]);
        assert_eq!(out, vec![42; output]);
    }
    check_hits(&[]);
}

fn stripes(neon: bool) {
    let side = if neon { 4 } else { 8 };
    for height in [1, 3, 4, 5, 7, 8, 9, 15, 16, 17, 33] {
        for columns in 1..=35 {
            for x in [0, 3] {
                let width = columns + x;
                let stride = width + 2;
                let pitch = height + 3;
                let source = (0..(height - 1) * stride + width)
                    .map(|i| (i as i32).wrapping_mul(-1_000_003))
                    .collect::<Vec<_>>();
                let mut out = vec![i32::MIN; columns * pitch + 2];
                let mut expected = out.clone();
                // SAFETY: source ends at the last active sample. Each
                // disjoint destination row holds height values plus padding.
                unsafe {
                    transpose_32bit_scalar(
                        source.as_ptr().cast(),
                        stride,
                        height,
                        x,
                        columns,
                        expected[1..].as_mut_ptr().cast(),
                        pitch,
                    );
                }
                transpose_i32_stripe(
                    &source,
                    stride,
                    width,
                    height,
                    x,
                    columns,
                    &mut out[1..],
                    pitch,
                )
                .unwrap();
                assert_eq!(out, expected, "{columns}x{height} at {x}");
                let check = || {
                    if height >= side && columns >= side {
                        check_hits(&[if neon {
                            "neon-transpose"
                        } else {
                            "avx2-transpose"
                        }]);
                    } else {
                        check_hits(&[]);
                    }
                };
                check();

                // The f32 entry point must preserve the same bits, even
                // for negative zero and non-finite values.
                let floats = source
                    .iter()
                    .map(|&v| f32::from_bits(v as u32))
                    .collect::<Vec<_>>();
                let mut actual = vec![-0.0; out.len()];
                transpose_f32_stripe(
                    &floats,
                    stride,
                    width,
                    height,
                    x,
                    columns,
                    &mut actual[1..],
                    pitch,
                )
                .unwrap();
                assert!(
                    actual
                        .iter()
                        .zip(expected)
                        .all(|(v, bits)| v.to_bits() == bits as u32)
                );
                check();
            }
        }
    }
    use TransposeError::*;
    for (x, columns, input, output, pitch, error) in [
        (0, 0, 64, 64, 8, Empty),
        (0, 8, 64, 64, 7, StrideTooSmall),
        (1, 8, 64, 64, 8, SourceTooSmall),
        (0, 8, 63, 64, 8, SourceTooSmall),
        (0, 8, 64, 63, 8, DestinationTooSmall),
        (usize::MAX, 1, 64, 64, 8, SizeOverflow),
    ] {
        let mut out = vec![42; output];
        assert_eq!(
            transpose_i32_stripe(&[0; 64][..input], 8, 8, 8, x, columns, &mut out, pitch),
            Err(error)
        );
        assert_eq!(out, vec![42; output]);
    }
    check_hits(&[]);
}

fn reconstruction(scalar: HtCleanupDispatch, vector: HtCleanupDispatch) {
    let kernel = if vector.backend() == Neon {
        "neon-reconstruct"
    } else {
        "avx2-reconstruct"
    };
    for shift in [0, 1, 7, 13, 14, 15, 16, 28, 29] {
        for signs in 0..=u8::MAX {
            let codes = [0, 1, 3, 5, 0xffff, 0x1ffff, 9, 7];
            let expected = scalar.reconstruct(codes, signs, shift);
            check_hits(&[]);
            assert_eq!(vector.reconstruct(codes, signs, shift), expected);
            check_hits(&[kernel]);
        }
    }
}

struct Octet {
    lengths: [u8; 8],
    significant: u8,
    embedded: u8,
    words: [u16; 2],
    u: [u16; 2],
}

impl Octet {
    fn decode(
        &self,
        d: HtCleanupDispatch,
        bytes: &[u8],
        offset: usize,
        shift: u32,
        dense: bool,
        packed: bool,
    ) -> Result<HtCleanupOctetOutput, HtCleanupOctetError> {
        if packed {
            let decode = if dense {
                HtCleanupDispatch::decode_prepared_dense_codeword_octet
            } else {
                HtCleanupDispatch::decode_prepared_codeword_octet
            };
            decode(
                d,
                bytes,
                offset,
                self.words[0],
                self.words[1],
                self.u[0],
                self.u[1],
                shift,
            )
        } else {
            let decode = if dense {
                HtCleanupDispatch::decode_prepared_dense_octet
            } else {
                HtCleanupDispatch::decode_prepared_octet
            };
            decode(
                d,
                bytes,
                offset,
                self.lengths,
                self.significant,
                self.embedded,
                shift,
            )
        }
    }
}

// The dense packed BMI2 dispatch shares the AVX2 gather. The dense
// unpacked BMI2 dispatch uses PEXT, just like its ordinary counterpart.
fn expected_hits(
    backend: HtCleanupBackend,
    dense: bool,
    packed: bool,
    nonempty: bool,
) -> Vec<&'static str> {
    match backend {
        Neon => {
            let mut hits = vec!["neon-reconstruct", "neon-prepared"];
            if packed {
                hits.push("neon-codeword");
            }
            hits
        }
        Avx2 | Avx2Bmi2 if dense && packed => vec!["avx2-codeword-gather"],
        Avx2 if dense => vec!["avx2-gather"],
        Avx2 | Avx2Bmi2 => {
            let mut hits = vec!["avx2-reconstruct", "avx2-prepared"];
            if packed {
                hits.push(if backend == Avx2 {
                    "avx2-codeword"
                } else {
                    "bmi2-codeword"
                });
            }
            if backend == Avx2Bmi2 && nonempty {
                hits.push("bmi2-extract");
            }
            hits
        }
        _ => panic!("expected a vector backend"),
    }
}

fn prepared(scalar: HtCleanupDispatch, vector: HtCleanupDispatch) {
    for significant in [0u8, 1, 0x80, 0x48, 0x55, 0xfe, 0xff] {
        for (u, reduced) in [
            ([0, 0], 0),
            ([1, 8], 0x33),
            ([9, 15], 0x85),
            ([16, 16], 0),
            ([17, 17], 0xff),
        ] {
            let reduced = reduced & significant;
            let embedded = 0x69 & significant;
            let words = [0, 4].map(|i| {
                (u16::from((significant >> i) & 15) << 4)
                    | (u16::from((embedded >> i) & 15) << 8)
                    | (u16::from((reduced >> i) & 15) << 12)
            });
            let lengths = core::array::from_fn(|i| {
                if significant & (1 << i) == 0 {
                    0
                } else {
                    u[i / 4] as u8 - ((reduced >> i) & 1)
                }
            });
            let octet = Octet {
                lengths,
                significant,
                embedded,
                words,
                u,
            };
            let bits: usize = lengths.iter().copied().map(usize::from).sum();
            for offset in (0..=9).chain([31, 63, 65, 127]) {
                let payload = (offset + bits).div_ceil(8);
                let mut bytes = vec![0; payload + 8];
                for (i, byte) in bytes[..payload].iter_mut().enumerate() {
                    *byte = [0, 0xff, 0x51, 0x8e, 0xa5][i % 5];
                }
                for shift in [0, 13, 15, 29] {
                    let expected = octet
                        .decode(scalar, &bytes, offset, shift, false, false)
                        .unwrap();
                    assert_eq!(usize::from(expected.consumed_bits), bits);
                    for (dense, packed) in VARIANTS {
                        assert_eq!(
                            octet.decode(scalar, &bytes, offset, shift, dense, packed),
                            Ok(expected)
                        );
                        check_hits(&[]);
                        assert_eq!(
                            octet.decode(vector, &bytes, offset, shift, dense, packed),
                            Ok(expected),
                            "{:?} {significant:#x} {u:?} {offset} {shift} dense={dense} packed={packed}",
                            vector.backend()
                        );
                        check_hits(&expected_hits(vector.backend(), dense, packed, bits != 0));
                        for dispatch in [scalar, vector] {
                            assert_eq!(
                                octet.decode(
                                    dispatch,
                                    &bytes[..bytes.len() - 1],
                                    offset,
                                    shift,
                                    dense,
                                    packed
                                ),
                                Err(HtCleanupOctetError::InputTooShort)
                            );
                        }
                        check_hits(&[]);
                    }
                }
            }
        }
    }
}

const VARIANTS: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

fn refusals(scalar: HtCleanupDispatch, vector: HtCleanupDispatch) {
    use HtCleanupOctetError::*;
    let input = [0; 32];
    for d in [scalar, vector] {
        for (dense, packed) in VARIANTS {
            let mut octet = Octet {
                lengths: [1; 8],
                significant: 0xff,
                embedded: 0,
                words: [0xf0; 2],
                u: [1; 2],
            };
            assert_eq!(
                octet.decode(d, &input, usize::MAX - 3, 0, dense, packed),
                Err(InputTooShort)
            );
            octet.lengths[7] = 17;
            octet.u[1] = 17;
            assert_eq!(
                octet.decode(d, &input, 0, 0, dense, packed),
                Err(InvalidBitLength)
            );
            if packed {
                octet.words[1] = 0x1010;
                octet.u[1] = 0;
                assert_eq!(
                    octet.decode(d, &input, 0, 0, dense, packed),
                    Err(InvalidBitLength)
                );
                octet.words[1] = 0x0100;
                assert_eq!(
                    octet.decode(d, &input, 0, 0, dense, packed),
                    Err(InvalidCodewordFlags)
                );
            }
        }
    }
    check_hits(&[]);
}
