mod support;
use emuella_jpip::*;
use support::query;

/// 100 by 50 samples, away from the origin. Halved once 50 by 25, twice 25 by
/// 13, then 12 by 6, 6 by 3 and 3 by 1, after which no row is left.
const AREA: ImageArea = ImageArea {
    start: [10, 4],
    end: [110, 54],
};
fn choose(text: &str) -> Window {
    Window::for_query(AREA, &query(text)).unwrap()
}

#[test]
fn the_rounding_picks_the_resolution() {
    for (frame, reduce, size) in [
        ("100,50", 0, [100, 50]),
        ("99,50", 1, [50, 25]),
        ("60,30", 1, [50, 25]),
        ("50,24,round-down", 2, [25, 13]),
        ("2,9", 5, [3, 1]),
        ("1000,1000", 0, [100, 50]),
        ("60,30,round-up", 0, [100, 50]),
        ("40,20,round-up", 1, [50, 25]),
        ("1,1,round-up", 5, [3, 1]),
        ("101,1,round-up", 0, [100, 50]),
        // 800 is 450 from 1250 and 475 from 325. 600 is nearer to 325.
        ("40,20,closest", 1, [50, 25]),
        ("30,20,closest", 2, [25, 13]),
        // 3125 is as far from 5000 as from 1250.
        ("125,25,closest", 0, [100, 50]),
        ("1,1,closest", 5, [3, 1]),
    ] {
        let window = choose(&format!("fsiz={frame}"));
        assert_eq!((window.reduce, window.frame), (reduce, size), "{frame}");
        // Without a region, all of the image at that size.
        assert_eq!((window.offset, window.size), ([0; 2], size), "{frame}");
    }
}

#[test]
fn a_region_is_scaled_outwards_and_cut_to_the_image() {
    // The frame is 50 by 25. Across, 6 of 60 is 5 of 50, and 36 is 30. Down, 3
    // of 30 is 2.5 of 25, and 18 is 15.
    let window = choose("fsiz=60,30&roff=6,3&rsiz=30,15");
    assert_eq!((window.offset, window.size), ([5, 2], [25, 13]));
    // The corner of the image is at 5, 2 when halved.
    assert_eq!(window.on_grid(), ([10, 4], [35, 17]));
    let window = choose("fsiz=100,50&roff=90,45&rsiz=30,30");
    assert_eq!((window.offset, window.size), ([90, 45], [10, 5]));
    let window = choose("fsiz=100,50&roff=90,45");
    assert_eq!((window.offset, window.size), ([90, 45], [10, 5]));
    for text in [
        "fsiz=100,50&roff=100,0&rsiz=1,1",
        "fsiz=100,50&rsiz=0,9",
        "fsiz=0,0",
        "fsiz=0,40",
        "fsiz=0,0&rsiz=0,0",
    ] {
        assert!(choose(text).is_empty(), "{text}");
    }
}

#[test]
fn a_request_without_a_frame_has_no_window() {
    assert_eq!(Window::for_query(AREA, &query("layers=2")), None);
    let metadata = query("fsiz=9,9&metareq=[*]!!");
    assert_eq!(Window::for_query(AREA, &metadata), None);
    let nothing = ImageArea {
        start: [5, 5],
        end: [5, 9],
    };
    assert_eq!(Window::for_query(nothing, &query("fsiz=9,9")), None);
}

#[test]
fn the_largest_numbers_do_not_overflow() {
    let area = ImageArea {
        start: [0, 0],
        end: [u32::MAX; 2],
    };
    let most = u64::MAX;
    for round in ["round-up", "round-down", "closest"] {
        for frame in [0, 1, most] {
            let text = format!("fsiz={frame},{frame},{round}&roff={most},1&rsiz={most},{most}");
            let window = Window::for_query(area, &query(&text)).unwrap();
            let (start, end) = window.on_grid();
            for axis in 0..2 {
                assert!(end[axis] <= u64::from(u32::MAX) && start[axis] <= end[axis]);
            }
        }
    }
    let window = Window::for_query(area, &query("fsiz=1,1")).unwrap();
    assert_eq!((window.reduce, window.frame), (32, [1, 1]));
}

/// The rule for a region, once more, for every small case.
#[test]
fn regions_match_the_rule_worked_one_sample_at_a_time() {
    for asked in 1..14u64 {
        for start in 0..15 {
            for length in 0..15 {
                let text = format!("fsiz={asked},999&roff={start},0&rsiz={length},999");
                let window = choose(&text);
                let there = window.frame[0];
                // A sample is in when the part of the frame that it covers
                // meets the region asked for.
                let wanted: Vec<u64> = (0..there)
                    .filter(|at| {
                        length > 0
                            && (at + 1) * asked > start * there
                            && at * asked < (start + length) * there
                    })
                    .collect();
                let got: Vec<u64> = (window.offset[0]..window.offset[0] + window.size[0]).collect();
                assert_eq!(got, wanted, "{text}");
            }
        }
    }
}
