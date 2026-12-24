#![no_main]

use emuella_j2k::{
    DataBin, DataBinForm, DataBinRebuild, DataBinRebuildLimits, HeldDataBin, rebuild_codestream,
    rebuild_file,
};
use emuella_jpip::BinKey;
use libfuzzer_sys::fuzz_target;
use std::{collections::BTreeMap, sync::LazyLock};

#[path = "support/jpip.rs"]
mod jpip;
use jpip::*;

type Held = BTreeMap<BinKey, (Vec<u8>, bool)>;

/// What a client holds that has all of a sample.
static HELD: LazyLock<Vec<(DataBinForm, Held)>> = LazyLock::new(|| {
    let mut all = Vec::new();
    for sample in SAMPLES.iter() {
        let served = Served::new(sample).expect("a sample");
        for form in [DataBinForm::Precincts, DataBinForm::Tiles] {
            let bins = served.bins(form).expect("a small sample");
            let held = bins
                .into_iter()
                .map(|key| (key, (served.whole(key), true)))
                .collect();
            all.push((form, held));
        }
    }
    all
});

const MOST_BYTES: u64 = 1 << 20;

// A server can say anything of its data-bins. What a client makes of them
// ends, within the limits, in a file or in a typed error.
fuzz_target!(|data: &[u8]| {
    let mut input = Input(data);
    let (form, sample) = input.one_of(&HELD);
    let mut held = if input.byte().is_multiple_of(8) {
        Held::new()
    } else {
        sample.clone()
    };
    for _ in 0..input.byte() % 16 {
        let what = input.byte();
        let place = input.short();
        let key = match held.keys().nth(place % (held.len() + 1)) {
            Some(&key) => key,
            None => BinKey {
                class: u64::from(input.byte() % 5) * 2,
                id: input.byte().into(),
            },
        };
        let bin = held.entry(key).or_default();
        match what % 8 {
            0 => {
                held.remove(&key);
            }
            1 => bin.1 = !bin.1,
            2 => {
                let length = usize::from(input.byte());
                *bin = (input.take(length).to_vec(), what > 127);
            }
            3 => {
                bin.0.truncate(place);
                bin.1 = false;
            }
            // What one bin has, another may have too.
            4 => {
                let bytes = bin.0.clone();
                let class = u64::from(input.byte() % 5) * 2;
                let id = input.byte().into();
                held.insert(BinKey { class, id }, (bytes, true));
            }
            _ => input.spoil(&mut bin.0),
        }
    }
    let limits = DataBinRebuildLimits::default()
        .with_codestream(codestream_limits())
        .with_max_bytes(MOST_BYTES)
        .with_max_packets(1 << 14)
        .with_max_packet_state(1 << 24)
        .with_max_boxes(1 << 10);
    let get = |bin: DataBin| {
        let (bytes, complete) = held.get(&bin_key(bin))?;
        Some(HeldDataBin::new(bytes, *complete))
    };
    for rebuilt in [
        rebuild_codestream(&get, *form, &limits),
        rebuild_file(&get, *form, &limits),
    ] {
        if let Ok(DataBinRebuild::Rebuilt(rebuilt)) = rebuilt {
            assert!(rebuilt.bytes.len() as u64 <= MOST_BYTES);
            let _ = decode_a_little(&rebuilt.bytes);
        }
    }
});
