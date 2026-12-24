#![no_main]

use emuella_jpip::{
    BinKey, Cache, CacheLimits, DataMessage, Decoder, Error, Event, Known, encode_message,
};
use libfuzzer_sys::fuzz_target;
use std::collections::BTreeMap;

#[path = "support/jpip.rs"]
mod jpip;
use jpip::*;

/// Data as it came, a byte at a time.
#[derive(Debug, PartialEq)]
enum Piece {
    Byte(BinKey, u64, u8),
    Final(BinKey, u64),
    Auxiliary(BinKey, u64),
    End(u8),
}

/// What a cache does, done simply.
#[derive(Default)]
struct Bin {
    bytes: BTreeMap<u64, u8>,
    end: Option<u64>,
}

const LONGEST: u64 = 1 << 12;

// Messages are read the same however the network cuts them up, and the cache
// keeps the bytes that a simple one keeps.
fuzz_target!(|data: &[u8]| {
    let mut input = Input(data);
    let kind = input.kind();
    let step = 1 + usize::from(input.byte() % 7);
    let mut stream = Vec::new();
    for _ in 0..input.byte() % 16 {
        let (what, class) = (input.byte(), input.byte());
        let (offset, length) = (input.byte(), input.byte());
        let key = BinKey {
            class: u64::from(class % 5) * 2,
            id: (class / 64).into(),
        };
        // Mostly bytes that agree with those of other messages.
        let bytes: Vec<u8> = (offset..=u8::MAX).take((length % 64).into()).collect();
        let message = DataMessage {
            key,
            offset: offset.into(),
            final_bin: what % 4 == 1,
            auxiliary: (what > 127).then_some(what.into()),
            bytes: &bytes,
        };
        if let Ok(bytes) = encode_message(message) {
            stream.extend(bytes);
        }
    }
    input.spoil(&mut stream);
    stream.extend(input.0);

    let read = |step: usize| {
        let (mut pieces, mut decoder) = (Vec::new(), Decoder::for_stream(kind, LONGEST));
        let mut result = Ok(());
        for bytes in stream.chunks(step) {
            result = decoder.push(bytes, |event| {
                match event {
                    Event::Data(data) => {
                        let bytes = (data.offset..).zip(data.bytes);
                        pieces.extend(bytes.map(|(at, byte)| Piece::Byte(data.key, at, *byte)));
                        let end = data.offset + data.bytes.len() as u64;
                        if data.final_bin {
                            pieces.push(Piece::Final(data.key, end));
                        }
                        if let Some(value) = data.auxiliary {
                            pieces.push(Piece::Auxiliary(data.key, value));
                        }
                    }
                    Event::End { reason } => pieces.push(Piece::End(reason)),
                }
                Ok(())
            });
            if result.is_err() {
                break;
            }
        }
        (pieces, result, decoder.finish())
    };
    let whole = read(stream.len().max(1));
    assert_eq!(read(step), whole);

    let limits = CacheLimits {
        bytes: 1 << 20,
        bins: 1 << 12,
        ranges_per_bin: 8,
        max_bin_length: LONGEST,
    };
    let mut cache = Cache::for_stream(kind, limits);
    let small = CacheLimits {
        bytes: 100,
        bins: 3,
        ..limits
    };
    let mut evicting = Cache::for_stream(kind, small);
    cache.bind_identity(ID).expect("an identity");
    evicting.bind_identity(ID).expect("an identity");
    let mut simple: BTreeMap<BinKey, Bin> = BTreeMap::new();
    let _ = Decoder::for_stream(kind, LONGEST).push(&stream, |event| {
        let Event::Data(data) = event else {
            return Ok(());
        };
        let _ = evicting.insert(data);
        assert!(evicting.bytes() <= small.bytes && evicting.bin_count() <= small.bins);
        let end = data.offset + data.bytes.len() as u64;
        let mut conflict = false;
        if let Some(bin) = simple.get(&data.key) {
            let last = bin.bytes.last_key_value().map_or(0, |(&at, _)| at + 1);
            conflict = bin
                .end
                .is_some_and(|known| end > known || (data.final_bin && end != known))
                || (data.final_bin && last > end)
                || (data.offset..)
                    .zip(data.bytes)
                    .any(|(at, byte)| bin.bytes.get(&at).is_some_and(|held| held != byte));
        }
        match cache.insert(data) {
            Ok(()) => {
                assert!(!conflict);
                let bin = simple.entry(data.key).or_default();
                bin.bytes
                    .extend((data.offset..).zip(data.bytes.iter().copied()));
                if data.final_bin {
                    bin.end = Some(end);
                }
            }
            Err(Error::Conflict) => assert!(conflict),
            // A cache may be too small, and then stays as it was.
            Err(error) => assert_eq!(error, Error::Limit),
        }
        Ok(())
    });
    let model = cache.model();
    let mut bytes = 0;
    for (key, bin) in &simple {
        bytes += bin.bytes.len();
        let prefix: Vec<u8> = (0..).map_while(|at| bin.bytes.get(&at).copied()).collect();
        let complete = bin.end == Some(prefix.len() as u64);
        let (held, is_complete) = cache.held(*key).expect("a bin that came");
        assert_eq!((held, is_complete), (&prefix[..], complete));
        assert_eq!(cache.is_complete(*key), complete);
        let known = match prefix.len() as u64 {
            _ if complete => Some(Known::Complete),
            0 => None,
            length => Some(Known::Prefix(length)),
        };
        assert_eq!(model.get(key).copied(), known);
    }
    assert_eq!((cache.bytes(), cache.bin_count()), (bytes, simple.len()));
});
