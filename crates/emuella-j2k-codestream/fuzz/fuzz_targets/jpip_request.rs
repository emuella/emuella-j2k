#![no_main]

use emuella_jpip::{
    ImageArea, Query, QueryLimits, Reply, Request, ResponseFields, ServerModel, Window,
    format_model, parse_model,
};
use libfuzzer_sys::fuzz_target;
use std::sync::LazyLock;

#[path = "support/jpip.rs"]
mod jpip;
#[path = "support/jpip_query.rs"]
mod jpip_query;
use jpip::*;

static SERVED: LazyLock<Vec<Served<'static>>> = LazyLock::new(|| {
    let served = SAMPLES.iter().map(|sample| Served::new(sample));
    served.map(|served| served.expect("a sample")).collect()
});

// Whatever is read of a request or of the headers of a response is written as
// text that means the same, and what a server does with it has bounds.
fuzz_target!(|data: &[u8]| {
    let mut input = Input(data);
    match input.byte() % 4 {
        0 => headers(&mut input),
        1 => older(input.0),
        _ => request(&mut input),
    }
});

fn request(input: &mut Input<'_>) {
    let text = jpip_query::text(input);
    let small = QueryLimits {
        bytes: 256,
        entries: 4,
    };
    let limits = QueryLimits::default();
    let of_sender = Query::sender(&text, &limits);
    let Ok(query) = Query::parse(&text, &limits) else {
        assert!(Query::parse(&text, &small).is_err());
        return;
    };
    assert_eq!(of_sender, (query.cid.clone(), query.qid));
    let limits = QueryLimits {
        bytes: 1 << 20,
        ..limits
    };
    let encoded = query.encode().expect("what was read can be written");
    let mut again = Query::parse(&encoded, &limits).expect("what was written can be read");
    again.ignored.clone_from(&query.ignored);
    assert_eq!(again, query, "{encoded}");

    let mut reply = Reply::to(&query, ID, &["http"]);
    let start = [input.byte().into(), input.byte().into()];
    let area = ImageArea {
        start,
        end: [
            start[0] + u32::from(input.byte()),
            start[1] + input.short() as u32,
        ],
    };
    if let Some(window) = Window::for_query(area, &query) {
        for axis in 0..2 {
            assert!(window.offset[axis] + window.size[axis] <= window.frame[axis]);
        }
        reply.set_window(&query, &window);
    }
    let headers = reply.headers().expect("headers of our own");
    let pairs = headers.iter().map(|(name, value)| (&name[..], &value[..]));
    assert_eq!(Reply::parse(pairs, 1 << 12), Ok(reply));

    let served = input.one_of(&SERVED);
    if let Ok(mut model) = ServerModel::for_request(&query, served, true, 1 << 10) {
        let before = model.len();
        assert!(before <= 1 << 10);
        model.update(&query, served);
        assert!(model.len() <= 1 << 10);
        for tile in &served.tiles {
            let place = emuella_j2k::PrecinctPlace {
                tile: tile.tile(),
                component: 0,
                resolution: 0,
                position: 0,
            };
            let precinct = tile.precinct(place).expect("a first precinct");
            let key = bin_key(emuella_j2k::DataBin::Precinct(precinct));
            if let Some((start, end)) = model.gap(key, 0, served) {
                assert!(start < end || end == u64::MAX);
                model.sent(key, start, end, served);
                if model.len() < 1 << 10 {
                    assert!(
                        model
                            .gap(key, start, served)
                            .is_none_or(|(at, _)| at > start)
                    );
                }
            }
        }
    }
}

fn headers(input: &mut Input<'_>) {
    let mut text = Vec::new();
    for _ in 0..input.byte() % 8 {
        text.extend(input.one_of(HEADERS).as_bytes());
        text.push(b'\n');
    }
    if text.is_empty() {
        text = input.take(1 << 12).to_vec();
    } else {
        input.spoil(&mut text);
    }
    let text = String::from_utf8_lossy(&text);
    let pairs = text.lines().filter_map(|line| line.split_once(": "));
    let Ok(reply) = Reply::parse(pairs, 64) else {
        return;
    };
    let headers = reply.headers().expect("what was read can be written");
    let pairs = headers.iter().map(|(name, value)| (&name[..], &value[..]));
    assert_eq!(Reply::parse(pairs, 64), Ok(reply), "{headers:?}");
}

const HEADERS: &[&str] = &[
    "JPIP-tid: a.1",
    "JPIP-cnew: cid=k1,transport=http,path=a",
    "JPIP-cnew: cid=k3,port=1,host=h",
    "JPIP-qid: 3",
    "JPIP-fsiz: 23,17",
    "JPIP-rvsiz: 4,3",
    "JPIP-roff: 0,9",
    "JPIP-comps: 0-1",
    "JPIP-stream: 0-0",
    "JPIP-roi: roi=no-roi",
    "JPIP-layers: 2",
    "JPIP-metareq: [xml_]!!",
    "JPIP-len: 40",
    "JPIP-quality: -1",
    "JPIP-type: jpp-stream",
    "JPIP-mset: 0",
    "JPIP-cap: vc.e:2",
    "JPIP-pref: progressive/r",
    "JPIP-align: yes",
    "JPIP-handled: tid,cnew=http",
];

/// The interface for requests without a session.
fn older(bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    if let Ok(request) = Request::parse(&text, 1 << 12, 64) {
        let written = request.query().expect("what was read can be written");
        assert_eq!(Request::parse(&written, 1 << 14, 64), Ok(request));
    }
    if let Ok(model) = parse_model(&text, 64) {
        assert!(model.len() <= 64);
        let written = format_model(&model).expect("what was read can be written");
        assert_eq!(parse_model(&written, 64), Ok(model));
    }
    let mut parts = text.splitn(4, '\n');
    let mut part = || parts.next().unwrap_or_default();
    if let Ok(fields) = ResponseFields::parse(part(), part(), part(), part()) {
        fields.headers().expect("what was read can be written");
    }
}
