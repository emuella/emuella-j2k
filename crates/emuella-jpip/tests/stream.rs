mod support;
use emuella_jpip::*;
use support::{Numbers, TILES, Toy, key, query};

fn step(class: u64, id: u64, amount: Amount) -> Step {
    Step {
        key: key(class, id),
        amount,
    }
}
const CACHE: CacheLimits = CacheLimits {
    bytes: 1 << 16,
    bins: 200,
    ranges_per_bin: 64,
    max_bin_length: 1 << 16,
};
fn cache(kind: StreamKind) -> Cache {
    let mut cache = Cache::for_stream(kind, CACHE);
    cache.bind_identity("map-1").unwrap();
    cache
}
/// An empty bin has no bytes to read.
fn read_all(cache: &mut Cache, key: BinKey, out: &mut [u8]) {
    if !out.is_empty() {
        cache.read(key, 0, out).unwrap();
    }
}
const WHOLE: Amount = Amount::Whole;
/// The response, with the bodies, and why it ended.
fn respond<I: Iterator<Item = Step>>(
    responder: &mut Responder<I>,
    model: &mut ServerModel,
) -> (Vec<u8>, EndReason) {
    let mut out = vec![];
    loop {
        match responder.next(&Toy, model).unwrap() {
            Next::Message(piece) => {
                out.extend(piece.header);
                let bytes = Toy::bytes(piece.key);
                out.extend(&bytes[piece.start as usize..piece.end as usize]);
            }
            Next::End(reason) => {
                assert_eq!(out.len() as u64, responder.bytes());
                return (out, reason);
            }
        }
    }
}
type Message = (BinKey, u64, bool, Option<u64>, Vec<u8>);
/// The messages of a whole response, read in pieces of the size given.
fn read(kind: StreamKind, bytes: &[u8], size: usize) -> Result<(Vec<Message>, EndReason), Error> {
    let mut decoder = Decoder::for_stream(kind, 1 << 20);
    let mut messages: Vec<Message> = vec![];
    let mut end = None;
    for piece in bytes.chunks(size) {
        decoder.push(piece, |event| {
            match event {
                Event::Data(data) => match messages.last_mut() {
                    Some(last)
                        if last.0 == data.key && last.1 + last.4.len() as u64 == data.offset =>
                    {
                        last.2 = data.final_bin;
                        last.3 = data.auxiliary;
                        last.4.extend(data.bytes);
                    }
                    _ => messages.push((
                        data.key,
                        data.offset,
                        data.final_bin,
                        data.auxiliary,
                        data.bytes.to_vec(),
                    )),
                },
                Event::End { reason, .. } => end = Some(EndReason::from_code(reason)),
            }
            Ok(())
        })?;
    }
    decoder.finish()?;
    Ok((messages, end.unwrap()))
}

#[test]
fn a_response_by_precinct_has_the_bytes_worked_by_hand() {
    let plan = [
        step(6, 0, WHOLE),
        step(8, 0, WHOLE),
        step(2, 5, WHOLE),
        step(0, 1, Amount::Layers(1)),
        step(0, 20, Amount::Bytes(14)),
        step(0, 1, WHOLE),
    ];
    let mut responder = Responder::new(
        plan.into_iter(),
        ResponseLimits::default(),
        EndReason::WindowDone,
    )
    .extended(true);
    let mut model = ServerModel::new(99);
    let (bytes, reason) = respond(&mut responder, &mut model);
    assert_eq!(reason, EndReason::WindowDone);
    let mut expected = vec![0x50, 6, 0, 40];
    expected.extend(Toy::bytes(key(6, 0)));
    expected.extend([0x50, 8, 0, 12]);
    expected.extend(Toy::bytes(key(8, 0)));
    // A tile header without marker segments is sent all the same.
    expected.extend([0x55, 2, 0, 0]);
    expected.extend([0x41, 1, 0, 7, 1]);
    expected.extend(&Toy::bytes(key(0, 1))[..7]);
    // The class is that of the message before, and 20 needs a second byte.
    expected.extend([0xa0, 20, 0, 14, 2]);
    expected.extend(&Toy::bytes(key(0, 20))[..14]);
    expected.extend([0x31, 7, 15, 3]);
    expected.extend(&Toy::bytes(key(0, 1))[7..]);
    assert_eq!(bytes, expected);
    // All of it is held now, but for the end of precinct 20.
    let mut again = Responder::new(
        plan.into_iter(),
        ResponseLimits::default(),
        EndReason::WindowDone,
    );
    assert_eq!(respond(&mut again, &mut model).0, []);
}

#[test]
fn a_response_by_tile_has_the_bytes_worked_by_hand() {
    let plan = [step(4, 2, Amount::Bytes(10)), step(4, 2, WHOLE)];
    let bins = Toy::bytes(key(4, 2));
    for extended in [true, false] {
        let mut responder = Responder::new(
            plan.into_iter(),
            ResponseLimits::default(),
            EndReason::ImageDone,
        )
        .extended(extended);
        let (mut bytes, reason) = respond(&mut responder, &mut ServerModel::new(9));
        assert_eq!(reason, EndReason::ImageDone);
        let mut expected = vec![];
        if extended {
            expected.extend([0x42, 5, 0, 10, 2]);
            expected.extend(&bins[..10]);
            expected.extend([0x32, 10, 20, 0]);
        } else {
            expected.extend([0x42, 4, 0, 10]);
            expected.extend(&bins[..10]);
            expected.extend([0x32, 10, 20]);
        }
        expected.extend(&bins[10..]);
        assert_eq!(bytes, expected);
        bytes.extend(encode_end(reason.code()));
        for size in 1..bytes.len() {
            let (messages, end) = read(StreamKind::Jpt, &bytes, size).unwrap();
            assert_eq!(end, EndReason::ImageDone);
            let [(tile, 0, true, auxiliary, body)] = messages.as_slice() else {
                panic!("{messages:?}")
            };
            assert_eq!((*tile, body), (BinKey::tile(2), &bins));
            assert_eq!(*auxiliary, extended.then_some(0));
        }
        // The old reader passes over tiles, and the other form refuses them.
        let mut old = Decoder::new(1 << 20);
        old.push(&bytes, |event| match event {
            Event::Data(_) => Err(Error::Unsupported),
            _ => Ok(()),
        })
        .unwrap();
        assert_eq!(
            read(StreamKind::Jpp, &bytes, 9).unwrap_err(),
            Error::Malformed
        );
        for end in 0..bytes.len() {
            assert_eq!(
                read(StreamKind::Jpt, &bytes[..end], 3).unwrap_err(),
                Error::Truncated
            );
        }
    }
}

#[test]
fn a_reader_of_one_form_refuses_what_belongs_to_the_other() {
    let read = |kind, header: &[u8]| {
        let bytes = [header, &[0xee], &[0, 2, 0]].concat();
        read(kind, &bytes, 2).map(|(messages, _)| messages.len())
    };
    for (kind, class, expected) in [
        (StreamKind::Jpp, 0, Ok(1)),
        (StreamKind::Jpp, 2, Ok(1)),
        (StreamKind::Jpp, 4, Err(Error::Malformed)),
        (StreamKind::Jpp, 6, Err(Error::Malformed)),
        (StreamKind::Jpp, 8, Ok(1)),
        (StreamKind::Jpp, 10, Ok(0)),
        (StreamKind::Jpt, 0, Err(Error::Malformed)),
        (StreamKind::Jpt, 2, Err(Error::Malformed)),
        (StreamKind::Jpt, 4, Ok(1)),
        (StreamKind::Jpt, 6, Err(Error::Malformed)),
        (StreamKind::Jpt, 8, Ok(1)),
        (StreamKind::Jpt, 12, Ok(0)),
    ] {
        // Bin 3, which no main header can be.
        assert_eq!(
            read(kind, &[0x43, class, 0, 1]),
            expected,
            "{kind:?} {class}"
        );
    }
    // Class 13 is unknown and odd, so it has one more number to pass over.
    assert_eq!(read(StreamKind::Jpt, &[0x43, 13, 0, 1, 9]), Ok(0));
    // Codestream 1 is passed over, but not for metadata.
    assert_eq!(read(StreamKind::Jpt, &[0x63, 4, 1, 0, 1]), Ok(0));
    assert_eq!(read(StreamKind::Jpt, &[0x63, 8, 1, 0, 1]), Ok(1));
    // A body over the limit, and an end past the largest number.
    let mut decoder = Decoder::for_stream(StreamKind::Jpt, 1 << 20);
    let long = [0x43, 4, 0, 0x81, 0x80, 0x80, 0x80, 0];
    assert_eq!(decoder.push(&long, |_| Ok(())), Err(Error::Limit));
    let mut decoder = Decoder::for_stream(StreamKind::Jpt, 1 << 20);
    let far = [
        0x43, 4, 0x81, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f, 2,
    ];
    assert!(decoder.push(&far, |_| Ok(())).is_err());
}

#[test]
fn a_cache_takes_the_bins_of_its_form() {
    let message = |class, id| DataMessage {
        key: key(class, id),
        offset: 0,
        final_bin: true,
        auxiliary: None,
        bytes: &[1, 2],
    };
    let takes = |cache: &mut Cache, class| cache.insert(message(class, 0)).is_ok();
    let classes = [0, 2, 4, 6, 8];
    let mut plain = Cache::new(CACHE);
    plain.bind_identity("map-1").unwrap();
    assert_eq!(
        classes.map(|class| takes(&mut plain, class)),
        [true, true, false, true, true]
    );
    let mut jpp = cache(StreamKind::Jpp);
    assert_eq!(
        classes.map(|class| takes(&mut jpp, class)),
        [true, true, false, true, true]
    );
    let mut jpt = cache(StreamKind::Jpt);
    assert_eq!(
        classes.map(|class| takes(&mut jpt, class)),
        [false, false, true, true, true]
    );
    assert_eq!(jpt.model().get(&BinKey::tile(0)), Some(&Known::Complete));
}

/// A client may lend what it holds, up to the first byte that it lacks.
#[test]
fn a_cache_lends_the_start_of_a_bin() {
    let mut cache = cache(StreamKind::Jpp);
    let put = |cache: &mut Cache, id, offset, bytes: &[u8], final_bin| {
        cache
            .insert(DataMessage {
                key: key(0, id),
                offset,
                final_bin,
                auxiliary: None,
                bytes,
            })
            .unwrap();
    };
    assert_eq!(cache.held(key(0, 5)), None);
    put(&mut cache, 5, 6, &[16, 17], true);
    assert_eq!(cache.held(key(0, 5)), Some((&[][..], false)));
    put(&mut cache, 5, 0, &[10, 11, 12], false);
    assert_eq!(cache.held(key(0, 5)), Some((&[10, 11, 12][..], false)));
    put(&mut cache, 5, 3, &[13, 14, 15], false);
    let whole = [10, 11, 12, 13, 14, 15, 16, 17];
    assert_eq!(cache.held(key(0, 5)), Some((&whole[..], true)));
    // A bin may be empty, which is not the same as unknown.
    put(&mut cache, 9, 0, &[], true);
    assert_eq!(cache.held(key(0, 9)), Some((&[][..], true)));
}

#[test]
fn reasons_have_the_codes_of_the_text() {
    for code in 0..=255 {
        let reason = EndReason::from_code(code);
        assert_eq!(reason.code(), code);
        let named = !matches!(reason, EndReason::Reserved(_));
        assert_eq!(named, matches!(code, 1..=7 | 255));
    }
    assert_eq!(EndReason::QualityLimit.code(), 5);
}

fn plan(kind: StreamKind) -> Vec<Step> {
    let mut plan = vec![step(6, 0, WHOLE), step(8, 0, WHOLE)];
    match kind {
        StreamKind::Jpp => {
            plan.extend((0..TILES).map(|id| step(2, id, WHOLE)));
            for layer in 1..=3 {
                plan.extend(Toy::precinct_ids().map(|id| step(0, id, Amount::Layers(layer))));
            }
        }
        StreamKind::Jpt => plan.extend((0..TILES).map(|id| step(4, id, WHOLE))),
    }
    plan
}

/// Every length limit, for both forms: it is kept, the reason says so, and a
/// client that asks again until it is done has every byte once.
#[test]
fn a_byte_limit_is_kept_and_the_rest_can_be_asked_for() {
    for kind in [StreamKind::Jpp, StreamKind::Jpt] {
        for (align, extended) in [(false, false), (true, false), (false, true), (true, true)] {
            for len in (0..80).chain([200, 5000]) {
                let limits = ResponseLimits {
                    len: Some(len),
                    message_bytes: 17,
                    ..ResponseLimits::default()
                };
                let make = |limits| {
                    Responder::new(plan(kind).into_iter(), limits, EndReason::WindowDone)
                        .aligned(align)
                        .extended(extended)
                };
                let mut model = ServerModel::new(999);
                let mut cache = cache(kind);
                loop {
                    let mut responder = make(limits);
                    let (mut bytes, reason) = respond(&mut responder, &mut model);
                    assert!(bytes.len() as u64 <= len);
                    if bytes.is_empty() && reason == EndReason::ByteLimit {
                        let suggested = responder.suggested_len();
                        if len == 0 {
                            assert_eq!(suggested, None);
                            break;
                        }
                        let suggested = suggested.unwrap();
                        assert!(suggested > len);
                        let mut longer = make(ResponseLimits {
                            len: Some(suggested),
                            ..limits
                        });
                        let (bytes, _) = respond(&mut longer, &mut model.clone());
                        assert!(!bytes.is_empty());
                        break;
                    }
                    bytes.extend(encode_end(reason.code()));
                    let mut decoder = Decoder::for_stream(kind, 17);
                    decoder
                        .push(&bytes, |event| match event {
                            Event::Data(data) => {
                                assert!(
                                    data.bytes.is_empty()
                                        || !cache.model().get(&data.key).is_some_and(|known| {
                                            match known {
                                                Known::Complete => true,
                                                Known::Prefix(bytes) => *bytes > data.offset,
                                            }
                                        })
                                );
                                cache.insert(data)
                            }
                            _ => Ok(()),
                        })
                        .unwrap();
                    decoder.finish().unwrap();
                    if reason == EndReason::WindowDone {
                        for step in plan(kind) {
                            let expected = Toy::bytes(step.key);
                            assert!(cache.is_complete(step.key));
                            let mut held = vec![0; expected.len()];
                            read_all(&mut cache, step.key, &mut held);
                            assert_eq!(held, expected);
                        }
                        break;
                    }
                    assert_eq!(reason, EndReason::ByteLimit);
                }
                assert!(len < 30 || cache.is_complete(key(6, 0)));
            }
        }
    }
}

#[test]
fn an_aligned_message_that_crosses_a_boundary_ends_at_one() {
    for kind in [StreamKind::Jpp, StreamKind::Jpt] {
        for message_bytes in 1..40 {
            let limits = ResponseLimits {
                message_bytes,
                ..ResponseLimits::default()
            };
            let whole = plan(kind).into_iter().map(|step| Step {
                amount: WHOLE,
                ..step
            });
            let mut responder = Responder::new(whole, limits, EndReason::WindowDone).aligned(true);
            let mut model = ServerModel::new(999);
            while let Next::Message(piece) = responder.next(&Toy, &mut model).unwrap() {
                let ends = Toy.boundary(piece.key, piece.end) == piece.end;
                let crosses = Toy.boundary(piece.key, piece.end) > piece.start;
                assert!(ends || !crosses, "{piece:?}");
                assert!(piece.end - piece.start <= message_bytes);
            }
        }
    }
}

#[test]
fn a_response_stops_for_the_reason_that_stops_it() {
    let run = |limits: ResponseLimits| {
        let steps = plan(StreamKind::Jpp).into_iter();
        let mut responder = Responder::new(steps, limits, EndReason::QualityLimit);
        respond(&mut responder, &mut ServerModel::new(999))
    };
    let all = ResponseLimits::default();
    let (whole, reason) = run(all);
    assert_eq!(reason, EndReason::QualityLimit);
    let size = whole.len() as u64;
    let own = EndReason::ResponseLimit;
    for (limits, expected) in [
        (
            ResponseLimits {
                len: Some(size),
                ..all
            },
            EndReason::QualityLimit,
        ),
        (
            ResponseLimits {
                len: Some(size - 1),
                ..all
            },
            EndReason::ByteLimit,
        ),
        (
            ResponseLimits {
                bytes: size - 1,
                ..all
            },
            own,
        ),
        (
            ResponseLimits {
                bytes: 50,
                len: Some(60),
                ..all
            },
            own,
        ),
        (
            ResponseLimits {
                bytes: 60,
                len: Some(50),
                ..all
            },
            EndReason::ByteLimit,
        ),
        (ResponseLimits { messages: 3, ..all }, own),
        (ResponseLimits { steps: 3, ..all }, own),
    ] {
        let (bytes, reason) = run(limits);
        assert_eq!(reason, expected, "{limits:?}");
        assert!(bytes.len() as u64 <= limits.bytes.min(limits.len.unwrap_or(size)));
        assert!(!bytes.is_empty());
        if limits.messages == 3 || limits.steps == 3 {
            assert!(whole.starts_with(&bytes));
        }
    }
    let steps = plan(StreamKind::Jpp).into_iter();
    let mut responder = Responder::new(steps, all, EndReason::WindowDone);
    let mut model = ServerModel::new(99);
    assert!(matches!(
        responder.next(&Toy, &mut model),
        Ok(Next::Message(_))
    ));
    responder.stop(EndReason::WindowChange);
    responder.stop(EndReason::SessionLimit);
    let end = Next::End(EndReason::WindowChange);
    assert_eq!(responder.next(&Toy, &mut model), Ok(end.clone()));
    assert_eq!(responder.next(&Toy, &mut model), Ok(end));
    // A plan with a bin that does not exist.
    let steps = [step(2, 99, WHOLE)].into_iter();
    let mut responder = Responder::new(steps, all, EndReason::WindowDone);
    assert_eq!(responder.next(&Toy, &mut model), Err(Error::Source));
    assert_eq!(
        responder.next(&Toy, &mut model),
        Ok(Next::End(EndReason::Unspecified))
    );
}

#[test]
fn claims_of_a_hostile_client_cost_it_nothing_but_data() {
    // More bytes than there are, of a bin whose end it does not know.
    let request = query("model=Hm:1000,M0:12,P0:5,-P0:2");
    let mut model = ServerModel::for_request(&request, &Toy, true, 99).unwrap();
    let steps = [
        step(6, 0, WHOLE),
        step(8, 0, WHOLE),
        step(0, 0, Amount::Layers(1)),
    ];
    let limits = ResponseLimits::default();
    let mut responder = Responder::new(steps.into_iter(), limits, EndReason::WindowDone);
    let (bytes, _) = respond(&mut responder, &mut model);
    let mut expected = vec![0x50, 6, 40, 0, 0x50, 8, 12, 0, 0x40, 0, 2, 5];
    expected.extend(&Toy::bytes(key(0, 0))[2..7]);
    assert_eq!(bytes, expected);
    // Without any room in the model a response still comes to its end.
    let steps = plan(StreamKind::Jpp);
    let mut responder = Responder::new(steps.into_iter(), limits, EndReason::WindowDone);
    let (_, reason) = respond(&mut responder, &mut ServerModel::new(0));
    assert_eq!(reason, EndReason::WindowDone);
}

/// A client with little room, a server that cuts responses short and a link
/// that loses their ends: with statements of what has gone, the client gets
/// all of each window, and never a byte that differs.
#[test]
fn a_session_with_losses_still_delivers() {
    let mut numbers = Numbers(3);
    for kind in [StreamKind::Jpp, StreamKind::Jpt] {
        for _ in 0..60 {
            let mut model = ServerModel::new(1 + numbers.below(80) as usize);
            let mut cache = cache(kind);
            let mut believed = CacheModel::new();
            let all = plan(kind);
            for _ in 0..12 {
                for _ in 0..numbers.below(6) {
                    cache.evict(all[numbers.below(all.len() as u64) as usize].key);
                }
                let held = cache.model();
                let mut request = Query::default();
                request.cid = Some("a".into());
                let statements = Statement::correct(&believed, &held);
                request.model = (!statements.is_empty()).then_some(statements);
                model.update(&query(&request.encode().unwrap()), &Toy);
                believed = held;
                let steps: Vec<Step> = (0..8)
                    .map(|_| all[numbers.below(all.len() as u64) as usize])
                    .collect();
                let limits = ResponseLimits {
                    message_bytes: 1 + numbers.below(30),
                    len: (numbers.below(2) == 0).then(|| numbers.below(120)),
                    ..ResponseLimits::default()
                };
                let mut responder =
                    Responder::new(steps.clone().into_iter(), limits, EndReason::WindowDone);
                let (mut bytes, reason) = respond(&mut responder, &mut model);
                bytes.extend(encode_end(reason.code()));
                let whole = numbers.below(3) > 0;
                let arrived = if whole {
                    bytes.len()
                } else {
                    numbers.below(bytes.len() as u64) as usize
                };
                // A client cannot tell what was sent and lost, so it starts
                // a new session and says what it holds.
                let mut decoder = Decoder::for_stream(kind, 1 << 10);
                decoder
                    .push(&bytes[..arrived], |event| match event {
                        Event::Data(data) => cache.insert(data),
                        _ => Ok(()),
                    })
                    .unwrap();
                if whole {
                    believed = cache.model();
                } else {
                    model = ServerModel::new(80);
                    believed.clear();
                }
                if whole && reason == EndReason::WindowDone {
                    for step in steps {
                        let expected = Toy::bytes(step.key);
                        let reach = match step.amount {
                            Amount::Layers(layers) => Toy.layer_end(step.key.id, layers).unwrap(),
                            _ => expected.len() as u64,
                        };
                        let mut held = vec![0; reach as usize];
                        read_all(&mut cache, step.key, &mut held);
                        assert_eq!(held, expected[..reach as usize]);
                    }
                }
            }
        }
    }
}

/// A plan handed over in parts gives the response of the whole one.
#[test]
fn a_plan_can_come_in_parts() {
    let steps: Vec<_> = (0..4).map(|id| step(0, id, WHOLE)).collect();
    let limits = ResponseLimits {
        message_bytes: 5,
        messages: 1000,
        bytes: 1 << 20,
        steps: 1000,
        len: None,
    };
    let whole = |limits| {
        let mut responder = Responder::new(steps.iter().copied(), limits, EndReason::WindowDone);
        respond(&mut responder, &mut ServerModel::new(10))
    };
    let parts = |limits, size| {
        let mut model = ServerModel::new(10);
        let mut out = vec![];
        let none = steps[..0].iter().copied();
        let mut responder = Responder::new(none, limits, EndReason::WindowDone);
        let mut reasons = vec![];
        for part in steps.chunks(size) {
            *responder.resume() = part.iter().copied();
            loop {
                match responder.next(&Toy, &mut model).unwrap() {
                    Next::Message(piece) => {
                        out.extend(piece.header);
                        let bytes = Toy::bytes(piece.key);
                        out.extend(&bytes[piece.start as usize..piece.end as usize]);
                    }
                    Next::End(reason) => break reasons.push(reason),
                }
            }
        }
        (out, *reasons.last().unwrap())
    };
    for size in 1..5 {
        assert_eq!(parts(limits, size), whole(limits));
        for bytes in 0..60 {
            let limits = ResponseLimits { bytes, ..limits };
            assert_eq!(parts(limits, size), whole(limits), "{size} {bytes}");
        }
        let limits = ResponseLimits { steps: 3, ..limits };
        assert_eq!(parts(limits, size).1, EndReason::ResponseLimit);
    }
    // One that the caller stopped stays so.
    let mut responder = Responder::new(steps.iter().copied(), limits, EndReason::WindowDone);
    responder.stop(EndReason::WindowChange);
    responder.resume();
    let (out, reason) = respond(&mut responder, &mut ServerModel::new(10));
    assert_eq!((out, reason), (vec![], EndReason::WindowChange));
}
