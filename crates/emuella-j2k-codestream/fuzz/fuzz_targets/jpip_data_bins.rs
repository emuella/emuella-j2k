#![no_main]

use emuella_j2k::{DataBin, DataBinRebuild, DataBinRebuildLimits, HeldDataBin, rebuild_file};
use emuella_jpip::{
    Decoder, EndReason, Event, Next, Responder, ResponseLimits, ServerModel, Step, encode_end,
};
use libfuzzer_sys::fuzz_target;

#[path = "support/jpip.rs"]
mod jpip;
use jpip::*;

// A small image, often a damaged one, goes from its data-bins through the
// messages of several responses to a cache, and back to a file. Every bin that
// is planned can be read, and the cache ends with the bytes of the index. If
// the image itself decodes, then so does every file that is rebuilt on the way,
// and the whole of it to the same samples.
fuzz_target!(|data: &[u8]| {
    let mut input = Input(data);
    let (kind, window) = (input.kind(), input.window());
    let len = 1 + u64::from(input.byte()) * 8;
    let (align, extended, message) = (input.byte(), input.byte(), input.byte());
    let shown = input.byte() % 4;
    let image = input.image();
    let Some(served) = Served::new(&image) else {
        return;
    };
    let original = decode_a_little(&image);
    let limits = DataBinRebuildLimits::default()
        .with_codestream(codestream_limits())
        .with_max_bytes(1 << 20)
        .with_max_packets(1 << 16)
        .with_max_packet_state(1 << 26);
    let check = |picture: &[u8]| {
        let picture = decode_a_little(picture);
        if original.is_ok() {
            return Some(picture.expect("a picture of an image that decodes"));
        }
        None
    };

    // Everything at once.
    if let Some(bins) = served.bins(form(kind)) {
        let bins: std::collections::BTreeMap<_, _> = bins
            .into_iter()
            .map(|key| (key, served.whole(key)))
            .collect();
        let held = |bin: DataBin| {
            let bytes = bins.get(&bin_key(bin))?;
            Some(HeldDataBin::new(bytes, true))
        };
        match rebuild_file(&held, form(kind), &limits) {
            Ok(DataBinRebuild::Rebuilt(rebuilt)) => {
                if let Some(picture) = check(&rebuilt.bytes) {
                    assert!(rebuilt.is_complete());
                    assert_eq!(Ok(picture), original);
                }
            }
            Ok(other) => panic!("all is held, and yet {other:?}"),
            Err(error) => assert!(original.is_err(), "{error:?}"),
        }
    }

    // A window, in a few responses.
    let Some(plan) = served.plan(kind, &window) else {
        return;
    };
    let (mut model, mut cache) = (ServerModel::new(1 << 12), empty_cache(kind));
    for round in 0..4 {
        let limits_of_response = ResponseLimits {
            message_bytes: 1 + u64::from(message),
            len: (round < 3).then_some(len),
            ..ResponseLimits::default()
        };
        let steps = plan.iter().copied();
        let mut responder = Responder::new(steps, limits_of_response, EndReason::WindowDone)
            .aligned(align % 2 == 1)
            .extended(extended % 2 == 1);
        let mut decoder = Decoder::for_stream(kind, 1 << 16);
        let mut take = |bytes: &[u8]| {
            decoder
                .push(bytes, |event| match event {
                    Event::Data(message) => cache.insert(message),
                    Event::End { .. } => Ok(()),
                })
                .expect("messages of our own");
        };
        let reason = loop {
            match responder.next(&served, &mut model).expect("a response") {
                Next::Message(piece) => {
                    take(&piece.header);
                    take(&served.read(piece.key, piece.start..piece.end));
                }
                Next::End(reason) => break reason,
            }
        };
        take(&encode_end(reason.code()));
        decoder.finish().expect("a stream that has ended");
        assert!(round < 3 || reason == EndReason::WindowDone, "{reason:?}");
        let held = |bin| {
            let (bytes, complete) = cache.held(bin_key(bin))?;
            Some(HeldDataBin::new(bytes, complete))
        };
        match rebuild_file(&held, form(kind), &limits) {
            Ok(DataBinRebuild::Rebuilt(rebuilt)) if round == shown => {
                check(&rebuilt.bytes);
            }
            Ok(_) => {}
            Err(error) => assert!(original.is_err(), "{error:?}"),
        }
        if reason == EndReason::WindowDone {
            for &Step { key, .. } in &plan {
                let (bytes, _) = cache.held(key).expect("a bin of the plan");
                assert_eq!(bytes, served.read(key, 0..bytes.len() as u64));
            }
            break;
        }
    }
});
