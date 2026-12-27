use alloc::vec;
use alloc::vec::Vec;
use core::cell::Cell;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use core::time::Duration;
use std::sync::{Condvar, Mutex};

use super::*;
use crate::general_encode::{
    MAXIMUM_PRECINCTS, Rect, TileComponent, forward_irreversible_wavelet, forward_wavelet,
};
use crate::transform::{forward_irreversible_9_7_f64_line, forward_reversible_5_3_line};

std::thread_local! {
    static STARTS: Cell<usize> = const { Cell::new(usize::MAX) };
}

pub(super) fn refuse_spawn() -> bool {
    STARTS.with(|starts| {
        let allowed = starts.get();
        starts.set(allowed.saturating_sub(1));
        allowed == 0
    })
}

#[test]
fn both_wavelets_match_the_scalar_levels_including_padding() {
    let execution = Execution::unlimited();
    for (x0, y0, width, height, threads) in [
        (0, 0, 64, 63, 2),
        (1, 0, 107, 78, 3),
        (0, 3, 113, 133, 5),
        (7, 5, 129, 135, 8),
        (1, 1, 1, 257, 2),
        (3, 1, 257, 1, 3),
        // The first level has enough work for eight production grains.
        (5, 7, 1025, 513, 8),
    ] {
        let geometry = TileComponent {
            rect: Rect {
                x0,
                y0,
                x1: x0 + width as u64,
                y1: y0 + height as u64,
            },
            levels: 8,
            shape: None,
            code_block: (6, 6),
            precincts: MAXIMUM_PRECINCTS,
        };
        let stride = width + 9;
        let length = (height - 1) * stride + width;
        let mut integer: Vec<i32> = (0..length)
            .map(|i| (i * 7127 % 131071) as i32 - 65535)
            .collect();
        let mut real: Vec<f64> = integer.iter().map(|&v| f64::from(v) / 19.0).collect();
        let mut scalar = integer.clone();
        let mut scalar_real = real.clone();
        forward_wavelet(
            &geometry,
            &mut scalar,
            stride,
            &mut Vec::new(),
            &execution,
            1,
        )
        .unwrap();
        forward_irreversible_wavelet(
            &geometry,
            &mut scalar_real,
            stride,
            &mut Vec::new(),
            &execution,
            1,
        )
        .unwrap();
        forward_wavelet(
            &geometry,
            &mut integer,
            stride,
            &mut Vec::new(),
            &execution,
            threads,
        )
        .unwrap();
        forward_irreversible_wavelet(
            &geometry,
            &mut real,
            stride,
            &mut Vec::new(),
            &execution,
            threads,
        )
        .unwrap();
        assert!(scalar == integer);
        assert!(
            scalar_real
                .iter()
                .zip(real)
                .all(|(a, b)| a.to_bits() == b.to_bits())
        );
        assert_eq!(execution.held(), 0);
    }
}

#[test]
fn descriptors_and_scratch_are_held_only_for_their_passes() {
    let (width, height) = (129, 131);
    let rows = height * size_of::<&mut [i32]>();
    let scratch = (PANEL + 3) * height * size_of::<i32>();
    let cost = rows + scratch;
    for (limit, expected) in [
        (2 * cost - 1, 0),
        (2 * cost, 2),
        (5 * cost, 5),
        (9 * cost, 8),
    ] {
        let control = GeneralEncodeControl::default().with_max_working_bytes(limit as u64);
        let execution = Execution::new(&control).unwrap();
        let mut plane = vec![1; width * height];
        let columns = AtomicUsize::new(0);
        let result = split(
            [0, 0, width, height],
            &mut plane,
            width,
            &execution,
            8,
            2,
            |line, first, work| {
                if line.len() == height {
                    assert_eq!(execution.held(), expected * cost);
                    columns.fetch_add(1, Ordering::Relaxed);
                } else {
                    assert_eq!(execution.held(), expected * scratch);
                    assert_eq!(columns.load(Ordering::Relaxed), width);
                }
                forward_reversible_5_3_line(line, first, work)
            },
        );
        assert_eq!(result, (expected > 0).then_some(Ok(())));
        if expected == 0 {
            assert!(plane.iter().all(|&v| v == 1));
        } else {
            assert_eq!(columns.into_inner(), width);
        }
        assert_eq!(execution.held(), 0);
    }
    let execution = Execution::unlimited();
    assert_eq!(
        layout::<i32>(2048, 2048, 8, 2, &execution),
        Some((8, 19 * 2048))
    );
    assert_eq!(
        layout::<f64>(2048, 2048, 8, 1, &execution),
        Some((8, 18 * 2048))
    );
    for (width, height, threads) in [
        (1, 4096, 8),
        (4096, 1, 8),
        (32, 2, 2),
        (4096, 4096, 1),
        (usize::MAX, 16, 2),
        (64, usize::MAX / 64, 2),
        (64, 1 << 22, 2),
    ] {
        assert_eq!(layout::<i32>(width, height, threads, 2, &execution), None);
    }
}

#[test]
fn an_unavailable_second_buffer_releases_the_first() {
    let control = GeneralEncodeControl::default().with_max_working_bytes(4096);
    let execution = Execution::new(&control).unwrap();
    assert!(Buffers::<i32>::reserve(&execution, 1024, 1).is_none());
    assert_eq!(execution.held(), 0);
    assert!(Buffers::<i32>::reserve(&execution, 1000, 1).is_some());
    assert_eq!(execution.held(), 0);
}

#[test]
fn overflow_non_finite_values_and_cancellation_leave_no_charge() {
    let execution = Execution::unlimited();
    let area = [0, 0, 64, 64];
    let mut plane = vec![i32::MAX; 64 * 64];
    plane[64] = i32::MIN;
    let refused = Some(Err(GeneralEncodeError::from(
        TransformError::ArithmeticOverflow,
    )));
    assert_eq!(
        split(
            area,
            &mut plane,
            64,
            &execution,
            4,
            2,
            forward_reversible_5_3_line
        ),
        refused
    );
    let mut real = vec![0.0; 64 * 64];
    real[63] = f64::INFINITY;
    assert_eq!(
        split(
            area,
            &mut real,
            64,
            &execution,
            4,
            1,
            forward_irreversible_9_7_f64_line
        ),
        refused
    );
    plane.fill(1);
    execution.checks.store(2, Ordering::Relaxed);
    assert_eq!(
        split(
            area,
            &mut plane,
            64,
            &execution,
            4,
            2,
            forward_reversible_5_3_line
        ),
        Some(Err(GeneralEncodeError::Cancelled))
    );
    assert_eq!(execution.held(), 0);
}

#[test]
fn both_passes_overlap_and_a_worker_can_stop_either_one() {
    let (width, height) = (521, 277);
    let caller = thread::current().id();
    for cancel in [None, Some(0), Some(1)] {
        let stop = AtomicBool::new(false);
        let control = GeneralEncodeControl::default()
            .with_max_threads(2)
            .with_stop(&stop);
        let execution = Execution::new(&control).unwrap();
        let mut plane = vec![7; width * height];
        let gates = [(); 2].map(|_| (Mutex::new([false; 2]), Condvar::new()));
        let counts = [(); 2].map(|_| [AtomicUsize::new(0), AtomicUsize::new(0)]);
        let result = split(
            [1, 3, width, height],
            &mut plane,
            width,
            &execution,
            execution.threads,
            2,
            |line, first, work| {
                let axis = usize::from(line.len() == width);
                let worker = usize::from(thread::current().id() != caller);
                if counts[axis][worker].fetch_add(1, Ordering::Relaxed) == 0 {
                    // Hold the first line in each group until the other
                    // thread is also inside the kernel. A timeout fails
                    // the test if execution becomes serial.
                    let (gate, ready) = &gates[axis];
                    let mut seen = gate.lock().unwrap();
                    seen[worker] = true;
                    ready.notify_all();
                    let (seen, _) = ready
                        .wait_timeout_while(seen, Duration::from_secs(10), |seen| !seen[1 - worker])
                        .unwrap();
                    assert!(seen[1 - worker], "no overlap on axis {axis}");
                    if worker == 1 && cancel == Some(axis) {
                        stop.store(true, Ordering::Relaxed);
                    }
                }
                forward_reversible_5_3_line(line, first, work)
            },
        );
        let [columns, rows] =
            counts.map(|pair| pair.map(AtomicUsize::into_inner).into_iter().sum::<usize>());
        match cancel {
            None => {
                assert_eq!(result, Some(Ok(())));
                assert_eq!((columns, rows), (width, height));
            }
            Some(axis) => {
                assert_eq!(result, Some(Err(GeneralEncodeError::Cancelled)));
                if axis == 0 {
                    assert!(columns < width);
                    assert_eq!(rows, 0);
                } else {
                    assert_eq!(columns, width);
                    assert!(rows < height);
                }
            }
        }
        assert_eq!(execution.held(), 0);
    }
}

#[test]
fn pass_joins_all_groups_and_selects_errors_in_order_unless_cancelled() {
    for cancelled in [false, true] {
        let mut groups = [0, 1, 2, 3];
        let first = GeneralEncodeError::MagnitudeOverflow { component: 1 };
        let result = pass(&mut groups, 1, &mut [0; 4], 1, |slot, _| {
            let component = slot[0];
            slot[0] = 9;
            match component {
                0 => Ok(()),
                3 if cancelled => Err(GeneralEncodeError::Cancelled),
                _ => Err(GeneralEncodeError::MagnitudeOverflow { component }),
            }
        });
        assert_eq!(
            result,
            Err(if cancelled {
                GeneralEncodeError::Cancelled
            } else {
                first
            })
        );
        assert_eq!(groups, [9; 4]);
    }
}

#[test]
fn refused_starts_leave_only_the_unstarted_groups_to_the_caller() {
    let caller = thread::current().id();
    for allowed in [0, 1, 3] {
        let mut groups = [0; 5];
        STARTS.set(allowed);
        pass(&mut groups, 1, &mut [0; 5], 1, |group, _| {
            group[0] += if thread::current().id() == caller {
                1
            } else {
                2
            };
            Ok(())
        })
        .unwrap();
        assert_eq!(groups[0], 1);
        assert!(groups[1..=allowed].iter().all(|&n| n == 2));
        assert!(groups[allowed + 1..].iter().all(|&n| n == 1));
    }
    STARTS.set(usize::MAX);
}
