mod support;
use emuella_jpip::*;
use support::{Numbers, query};

fn refusal(text: &str) -> (Option<Field>, Refusal) {
    match Query::parse(text, &QueryLimits::default()) {
        Ok(query) => panic!("{text} was read as {query:?}"),
        Err(error) => (error.field, error.refusal),
    }
}
/// Uses every field that is read, in requests that keep the rules.
const REQUESTS: &[&str] = &[
    "target=plans/north.jp2&tid=0&fsiz=900,700&roff=30,40&rsiz=200,100&comps=0,2-3,7-&\
     stream=0-8:4&layers=5&len=3000&quality=65&align=yes&wait=no&type=jpt-stream;ttype=ext,\
     jpp-stream,raw,image/png&cnew=http,https&qid=12",
    "cid=k;9_a-b.c&cclose=*&qid=0&twait=2500000&fsiz=1,1,closest&handled",
    "cclose=a1,b2&metareq=[asoc:20/ws!;xml_:r;*:0]R6D2,[\\165\\165id/ga]!!",
    "model=Hm,-M0:15,[0],P7:L2,-t1c0r2p5:L1,H3,-T4:900&tpmodel=2.1,-3.0-5.2,[0],1.7&mset=0-3:2",
    "need=[0;2-],P*,t0-5c*r0-1p2:L3,M*,H*,r1&tpneed=0.0-9.1",
    "cap=cc.jp2_,cc.mjp2,vc.example.zoom:2.5,vc.x,depth:12,config:6&pref=mbw:3M,\
     color-enum:5;color-icc:3,slice:4/r,progressive/r,meta:orig,codeseq:interleaved,concise,later:x/r",
];

#[test]
fn every_field_in_use_is_read() {
    let first = query(REQUESTS[0]);
    assert_eq!(first.target.as_deref(), Some("plans/north.jp2"));
    assert_eq!(first.tid.as_deref(), Some("0"));
    assert_eq!(first.cnew, ["http", "https"]);
    assert_eq!(first.qid, Some(12));
    let frame = first.fsiz.unwrap();
    assert_eq!((frame.size, frame.round), ([900, 700], Round::Down));
    assert_eq!((first.roff, first.rsiz), (Some([30, 40]), Some([200, 100])));
    let wanted = |yes: &dyn Fn(u64) -> bool| (0..10).filter(|&at| yes(at)).collect::<Vec<_>>();
    assert_eq!(wanted(&|at| first.wants_component(at)), [0, 2, 3, 7, 8, 9]);
    assert_eq!(wanted(&|at| first.wants_codestream(at)), [0, 4, 8]);
    assert_eq!((first.layers, first.len), (Some(5), Some(3000)));
    assert_eq!(
        (first.quality, first.align, first.wait),
        (Some(65), Some(true), Some(false))
    );
    assert_eq!(first.types[2], ImageType::Raw);
    assert_eq!(first.types[3], ImageType::Other("image/png".into()));
    assert_eq!(first.stream_type(|_| true), Some((StreamKind::Jpt, true)));
    assert_eq!(
        first.stream_type(|kind| kind == StreamKind::Jpp),
        Some((StreamKind::Jpp, false))
    );
    assert_eq!(first.stream_type(|_| false), None);

    let second = query(REQUESTS[1]);
    assert_eq!(second.cid.as_deref(), Some("k;9_a-b.c"));
    assert_eq!(second.cclose, Some(Close::All));
    assert_eq!((second.twait, second.handled), (Some(2_500_000), true));
    assert_eq!(second.fsiz.unwrap().round, Round::Closest);

    let third = query(REQUESTS[2]);
    assert_eq!(
        third.cclose,
        Some(Close::Channels(vec!["a1".into(), "b2".into()]))
    );
    let metadata = third.metareq.unwrap();
    assert!(metadata.only);
    let [first, second] = metadata.groups.as_slice() else {
        panic!("{metadata:?}")
    };
    assert_eq!((first.root, first.depth), (Some(6), Some(2)));
    assert_eq!(first.boxes[0].box_type, Some(*b"asoc"));
    assert_eq!(first.boxes[0].limit, BoxLimit::Bytes(20));
    assert!(first.boxes[0].first && first.boxes[0].contexts.window);
    assert!(first.boxes[0].contexts.stream && !first.boxes[0].contexts.all);
    assert_eq!(first.boxes[1].box_type, Some(*b"xml "));
    assert_eq!(first.boxes[1].limit, BoxLimit::Skeleton);
    assert_eq!(first.boxes[2].box_type, None);
    assert_eq!(second.boxes[0].box_type, Some(*b"uuid"));
    assert!(second.boxes[0].contexts.general && second.boxes[0].contexts.all);
    assert_eq!((second.root, second.depth), (None, None));

    let fourth = query(REQUESTS[3]);
    assert!(fourth.fits_a_session());
    let model = fourth.model.unwrap();
    assert_eq!(model.len(), 7);
    assert_eq!(
        model[1],
        Statement::Bins {
            remove: true,
            bins: BinChoice::Metadata(BinId::One(0)),
            amount: Amount::Bytes(15),
        }
    );
    assert_eq!(
        model[4],
        Statement::Bins {
            remove: true,
            bins: BinChoice::Places(PrecinctPlaces {
                tile: Some(PlaceIndex::One(1)),
                component: Some(PlaceIndex::One(0)),
                resolution: Some(PlaceIndex::One(2)),
                position: Some(PlaceIndex::One(5)),
            }),
            amount: Amount::Layers(1),
        }
    );
    assert_eq!(
        fourth.tpmodel.unwrap()[1],
        TilePartStatement::TileParts {
            remove: true,
            tiles: [3, 5],
            parts: [0, 2],
        }
    );
    assert!(!query(REQUESTS[4]).fits_a_session());

    let sixth = query(REQUESTS[5]);
    assert_eq!(sixth.cap[0], Capability::Brand(*b"jp2 "));
    assert_eq!(sixth.cap[4], Capability::Depth(12));
    assert_eq!(sixth.pref[0].preference, Preference::MaxBandwidth(3 << 20));
    let unmet = sixth.unmet_preferences(|preference| {
        matches!(preference, Preference::Window(_) | Preference::Slice(_))
    });
    assert_eq!(unmet.len(), 1);
    assert_eq!(unmet[0].to_string(), "later:x/r");
}

#[test]
fn a_request_is_written_as_it_is_read() {
    for text in REQUESTS {
        let first = query(text);
        let written = first.encode().unwrap();
        assert_eq!(query(&written), first, "{written}");
        assert!(written.bytes().all(|b| b.is_ascii_graphic()));
    }
    let mut odd = Query::default();
    odd.target = Some("a b&c=d+e%/\u{e9}".into());
    let written = odd.encode().unwrap();
    assert_eq!(written, "target=a%20b%26c%3Dd%2Be%25/%C3%A9");
    assert_eq!(query(&written), odd);
    // What could not be read back is not written.
    let mut lone = Query::default();
    lone.rsiz = Some([4, 4]);
    assert_eq!(lone.encode().unwrap_err().field, Some(Field::RegionSize));
    let mut empty = Query::default();
    empty.comps = Some(vec![]);
    assert!(empty.encode().is_err());
}

#[test]
fn each_field_is_used_passed_over_or_refused_by_name() {
    let mut counts = [0; 3];
    for &field in Field::ALL {
        let text = format!("{}=0", field.name());
        let read = Query::parse(&text, &QueryLimits::default());
        match field.treatment() {
            Treatment::Used => {
                counts[0] += 1;
                if let Err(error) = read {
                    assert_eq!(error.refusal, Refusal::Malformed, "{text}");
                }
            }
            Treatment::Ignored => {
                counts[1] += 1;
                assert_eq!(read.unwrap().ignored, [field]);
            }
            Treatment::Refused => {
                counts[2] += 1;
                let error = read.unwrap_err();
                assert_eq!(
                    (error.field, error.refusal),
                    (Some(field), Refusal::Unsupported)
                );
                assert_eq!(error.status().code(), 501);
            }
        }
    }
    assert_eq!(counts, [27, 7, 7]);
    let unknown = refusal("fsiz=1,1&zoom=2");
    assert_eq!(unknown, (None, Refusal::Malformed));
    // A second codestream is refused, and the first among others is not.
    assert_eq!(
        refusal("stream=1-4"),
        (Some(Field::Codestreams), Refusal::Unsupported)
    );
    assert_eq!(query("stream=5,0-").default_codestream(), 5);
}

#[test]
fn syntax_that_the_text_does_not_have_is_refused() {
    for text in [
        "fsiz=10",
        "fsiz=10,",
        "fsiz=10,10,",
        "fsiz=10,10,up",
        "fsiz=10,10,round-up,1",
        "fsiz=-1,10",
        "fsiz=+1,10",
        "fsiz=1.0,10",
        "fsiz=0x1,1",
        "fsiz=",
        "fsiz",
        "fsiz=1,1&roff=1",
        "fsiz=1,1&rsiz=1,1,1",
        "comps=",
        "comps=1,",
        "comps=3-2",
        "comps=-",
        "comps=1--2",
        "comps=*",
        "stream=0:0",
        "stream=0:",
        "stream=0-:x",
        "layers=x",
        "len=",
        "quality=101",
        "quality=-1",
        "quality=007",
        "align=1",
        "wait=YES",
        "tid=",
        "tid=a/b",
        "cid=a,b",
        "cnew=",
        "cnew=http tcp",
        "cnew=http,",
        "cclose=",
        "cclose=a,*",
        "qid=a",
        "target=",
        "target=a%0Ab",
        "target=a%2",
        "target=a%zz",
        "target=%ff",
        "target=a+b",
        "target=a b",
        "type=",
        "metareq=",
        "metareq=[]",
        "metareq=[xml]",
        "metareq=[xml_x]",
        "metareq=xml_",
        "metareq=[xml_",
        "metareq=[xml_/]",
        "metareq=[xml_/q]",
        "metareq=[xml_:]",
        "metareq=[xml_]D1R1",
        "metareq=[xml_]R",
        "metareq=[xml_]!",
        "metareq=[xml_]!!,[*]",
        "metareq=[\\400xyz]",
        "metareq=[\\18xyz]",
        "model=",
        "model=P",
        "model=P1,",
        "model=Q1",
        "model=Hm1",
        "model=--P1",
        "model=P1:",
        "model=P1:L",
        "model=P1:l2",
        "model=P1-3",
        "model=H1:L2",
        "model=Hm:L1",
        "model=t1:20",
        "model=t1t2",
        "model=t",
        "model=t1x2",
        "model=t3-1",
        "model=t1-",
        "model=t1-2-3",
        "model=[0]",
        "model=[0],[0],P1",
        "model=[],P1",
        "model=[0,P1",
        "model=[a],P1",
        "need=-P1",
        "tpneed=-1.0",
        "tpmodel=1",
        "tpmodel=1.",
        "tpmodel=1.2-0.2",
        "tpmodel=1.2-1.1",
        "tpmodel=1.0:5",
        "tpmodel=*",
        "mset=",
        "cap=jp2_",
        "cap=cc.jp2",
        "cap=vc.",
        "cap=vc.A",
        "cap=vc.a:",
        "cap=depth:",
        "cap=config:256",
        "pref=",
        "pref=mbw:0",
        "pref=mbw:5k",
        "pref=slice:0",
        "pref=color-enum:",
        "pref=fullwindow,progressive",
        "pref=a b",
        "handled=",
        "handled=yes",
        "=1",
        "&",
        "fsiz=1,1&",
        "&fsiz=1,1",
        "Fsiz=1,1",
        "%ff=1",
        "layers=1&layers=1",
        "layers=1&l%61yers=1",
    ] {
        let (_, refusal) = refusal(text);
        assert_eq!(refusal, Refusal::Malformed, "{text}");
    }
    assert_eq!(query(""), Query::default());
    // A preference that is not understood is kept, to be passed over or, when
    // it is required, given back.
    for text in ["meta:x", "codeseq:x"] {
        let read = query(&format!("pref={text}")).pref.remove(0).preference;
        assert_eq!(read, Preference::Other(text.into()));
    }
    // A name may be encoded, as any part of a query may.
    assert_eq!(query("l%61yers=%31").layers, Some(1));
}

#[test]
fn fields_that_do_not_go_together_are_refused() {
    use Field::*;
    for (text, field) in [
        ("roff=1,1", Offset),
        ("rsiz=1,1", RegionSize),
        ("wait=yes&twait=5", TimedWait),
        ("cclose=*", CloseChannel),
        ("cid=a&need=P1", Need),
        ("cid=a&tpneed=1.1", TilePartNeed),
        ("model=P1&need=P2", Need),
        ("tpmodel=1.1&need=P2", Need),
        ("model=P1&tpneed=1.1", TilePartNeed),
        ("cid=a&model=P*", Model),
        ("cid=a&model=-t0-1r0", Model),
        ("cid=a&model=t*", Model),
        ("cid=a&model=[0-1],P1", Model),
        ("cid=a&model=[0;1],P1", Model),
        ("cid=a&model=[0-],P1", Model),
    ] {
        assert_eq!(refusal(text), (Some(field), Refusal::Malformed), "{text}");
    }
    // Ranges of tile-parts may be used in a session, and so may a statement
    // that leaves out a part of a precinct's place.
    query("cid=a&tpmodel=[0-3],0.0-4.4&model=[2],-t1r0");
    query("need=P1&tpneed=1.1");
}

#[test]
fn hostile_sizes_and_counts_meet_a_limit() {
    let limits = QueryLimits {
        bytes: 400,
        entries: 8,
    };
    let refused = |text: &str| Query::parse(text, &limits).unwrap_err();
    let many = |entry: &str, separator: &str| [entry; 9].join(separator);
    for text in [
        format!("target={}", "a".repeat(400)),
        format!("comps={}", many("1", ",")),
        format!("stream={}", many("0", ",")),
        format!("cnew={}", many("http", ",")),
        format!("cclose={}", many("a", ",")),
        format!("type={}", many("raw", ",")),
        format!("model={}", many("P1", ",")),
        format!("model=[{}],P1", many("0", ";")),
        format!("need={}", many("[0],P1", ",")),
        format!("tpmodel={}", many("1.1", ",")),
        format!("metareq=[{}]", many("*", ";")),
        format!("metareq={}", many("[*]", ",")),
        format!("cap={}", many("depth:1", ",")),
        format!("pref={}", many("color-enum", ";")),
        "len=18446744073709551616".into(),
        "fsiz=1,99999999999999999999999".into(),
    ] {
        let error = refused(&text);
        assert_eq!(error.refusal, Refusal::Limit, "{text}");
        assert_eq!(error.status().code(), 501);
    }
    let largest = query("len=18446744073709551615&comps=18446744073709551615-");
    assert_eq!(largest.len, Some(u64::MAX));
    assert!(largest.wants_component(u64::MAX));
}

/// Whatever is read can be written and read again, and nothing panics.
#[test]
fn every_truncation_and_many_changes_are_refused_or_consistent() {
    let limits = QueryLimits::default();
    let check = |text: &str| {
        let _ = Query::sender(text, &limits);
        if let Ok(mut read) = Query::parse(text, &limits) {
            read.ignored.clear();
            let written = read
                .encode()
                .unwrap_or_else(|error| panic!("{text}: {error}"));
            assert_eq!(query(&written), read, "{text}");
        }
    };
    let mut numbers = Numbers(1);
    let bytes = b"0159&=,;:-*[]!/%+.\\LPTHMtcrpR \xc3";
    for text in REQUESTS {
        for end in 0..text.len() {
            check(&text[..end]);
        }
        for _ in 0..4000 {
            let mut changed = text.as_bytes().to_vec();
            for _ in 0..1 + numbers.below(3) {
                let at = numbers.below(changed.len() as u64) as usize;
                let byte = bytes[numbers.below(bytes.len() as u64) as usize];
                match numbers.below(3) {
                    0 => changed[at] = byte,
                    1 => changed.insert(at, byte),
                    _ => drop(changed.remove(at)),
                }
            }
            if let Ok(changed) = std::str::from_utf8(&changed) {
                check(changed);
            }
        }
    }
}

#[test]
fn a_refused_request_still_tells_its_channel_and_place() {
    let limits = QueryLimits::default();
    assert_eq!(
        Query::sender("qid=7&zoom=3&cid=main&fsiz=x", &limits),
        (Some("main".into()), Some(7))
    );
    assert_eq!(Query::sender("%ff=1&qid=7", &limits), (None, Some(7)));
    let small = QueryLimits {
        bytes: 3,
        entries: 1,
    };
    assert_eq!(Query::sender("qid=7", &small), (None, None));
}

#[test]
fn what_a_channel_remembers_is_replaced_by_group() {
    let mut profile = ClientProfile::default();
    assert_eq!(profile.window_handling(), WindowHandling::Progressive);
    let first = query("cap=cc.jp2_,depth:8&pref=fullwindow,slice:2,odd");
    profile.update(&first.cap, &first.pref, 4).unwrap();
    assert_eq!(profile.window_handling(), WindowHandling::Full);
    assert_eq!(profile.preferences.len(), 2);
    let second = query("cap=vc.a,cc.jpx_&pref=slice:9/r");
    profile.update(&second.cap, &second.pref, 4).unwrap();
    let kept: Vec<String> = profile
        .capabilities
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(kept, ["depth:8", "vc.a", "cc.jpx_"]);
    assert_eq!(
        profile.preferences,
        [
            Preference::Window(WindowHandling::Full),
            Preference::Slice(9)
        ]
    );
    let many = query("cap=vc.a,vc.b,vc.c,vc.d");
    let before = profile.clone();
    assert!(profile.update(&many.cap, &[], 4).is_err());
    assert_eq!(profile, before);
}
