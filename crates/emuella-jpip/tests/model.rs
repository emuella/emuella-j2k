mod support;
use emuella_jpip::*;
use support::{Numbers, TILES, Toy, key, query};

/// A cache as one flag for each byte. The last stands for all further bytes
/// and for knowing where the bin ends.
const SPAN: usize = 48;
type Flags = [bool; SPAN];

fn flags(model: &ServerModel, key: BinKey) -> Flags {
    let mut held = [true; SPAN];
    let mut from = 0;
    while let Some((start, end)) = model.gap(key, from, &Toy) {
        for flag in &mut held[start as usize..(end.min(SPAN as u64)) as usize] {
            *flag = false;
        }
        if end == u64::MAX {
            break;
        }
        from = end;
    }
    held
}
/// Every key of a kind of statement, found by walking rows and columns.
fn rectangle(first: u64, last: u64, across: u64) -> Vec<u64> {
    let mut out = vec![];
    for row in first / across..=last / across {
        for column in first % across..=last % across {
            out.push(row * across + column);
        }
    }
    out
}
fn indices(index: Option<PlaceIndex>, count: u64, across: Option<u64>) -> Vec<u64> {
    match index {
        None | Some(PlaceIndex::Every) => (0..count).collect(),
        Some(PlaceIndex::One(one)) => vec![one],
        Some(PlaceIndex::Range(first, last)) => match across {
            Some(across) => rectangle(first, last, across),
            None => (first..=last).collect(),
        },
    }
}
/// What the statements mean, each applied to every bin that it names.
fn reference(query: &Query) -> std::collections::BTreeMap<BinKey, Flags> {
    let keys = (0..TILES)
        .flat_map(|id| [key(2, id), key(4, id)])
        .chain(Toy::precinct_ids().map(|id| key(0, id)))
        .chain([key(6, 0), key(8, 0), key(8, 1)]);
    let needs = query.need.is_some() || query.tpneed.is_some();
    let mut cache: std::collections::BTreeMap<_, _> =
        keys.map(|key| (key, [needs; SPAN])).collect();
    let mut set = |key: BinKey, remove: bool, range: std::ops::Range<u64>| {
        if let Some(flags) = cache.get_mut(&key) {
            for (at, flag) in flags.iter_mut().enumerate() {
                if range.contains(&(at as u64)) {
                    *flag = !remove;
                }
            }
        }
    };
    let whole = SPAN as u64;
    for statement in query.model.iter().chain(&query.need).flatten() {
        let Statement::Bins {
            remove,
            bins,
            amount,
        } = statement
        else {
            panic!("only bins here")
        };
        let ids = |id: &BinId, class: u64| match id {
            BinId::One(id) => vec![key(class, *id)],
            BinId::Every => (0..99).map(|id| key(class, id)).collect(),
        };
        let keys = match bins {
            BinChoice::MainHeader => vec![key(6, 0)],
            BinChoice::Metadata(id) => ids(id, 8),
            BinChoice::Tile(id) => ids(id, 4),
            BinChoice::TileHeader(id) => ids(id, 2),
            BinChoice::Precinct(id) => ids(id, 0),
            BinChoice::Places(places) => {
                let mut keys = vec![];
                for tile in indices(places.tile, TILES, Some(3)) {
                    for component in indices(places.component, 2, None) {
                        for resolution in indices(places.resolution, 2, None) {
                            let shape = [(1, 1), (4, 2)].get(resolution as usize);
                            let Some((count, across)) = shape else {
                                continue;
                            };
                            for position in indices(places.position, *count, Some(*across)) {
                                let place = PrecinctPlace {
                                    tile,
                                    component,
                                    resolution,
                                    position,
                                };
                                keys.extend(Toy.precinct(place).map(|id| key(0, id)));
                            }
                        }
                    }
                }
                keys
            }
        };
        let remove = *remove || needs;
        for key in keys {
            let kept = match amount {
                Amount::Whole if remove => 0,
                Amount::Whole => whole,
                Amount::Bytes(bytes) => *bytes,
                Amount::Layers(layers) => match Toy.layer_end(key.id, *layers) {
                    Some(end) => end,
                    None => continue,
                },
            };
            set(key, remove, if remove { kept..whole } else { 0..kept });
        }
    }
    for statement in query.tpmodel.iter().chain(&query.tpneed).flatten() {
        let TilePartStatement::TileParts {
            remove,
            tiles,
            parts,
        } = statement
        else {
            panic!("only tile-parts here")
        };
        for tile in tiles[0]..=tiles[1] {
            for part in parts[0]..=parts[1] {
                if let Some([start, end]) = Toy.tile_part(tile, part) {
                    let remove = *remove || needs;
                    // Without its last part a client cannot know the end.
                    let last = Toy.tile_parts(tile) == Some(part + 1);
                    let end = if remove && last { whole } else { end };
                    set(key(4, tile), remove, start..end);
                }
            }
        }
    }
    cache
}
fn index(numbers: &mut Numbers, name: &str, count: u64, across: u64, many: bool) -> String {
    match numbers.below(if many { 5 } else { 2 }) {
        0 => String::new(),
        1 => format!("{name}{}", numbers.below(count + 1)),
        2 => format!("{name}*"),
        _ => {
            let (rows, columns) = (count.div_ceil(across), across);
            let mut corner = |least: [u64; 2]| {
                [
                    least[0] + numbers.below(rows - least[0]),
                    least[1] + numbers.below(columns - least[1]),
                ]
            };
            let first = corner([0, 0]);
            let last = corner(first);
            let raster = |at: [u64; 2]| at[0] * across + at[1];
            format!("{name}{}-{}", raster(first), raster(last))
        }
    }
}
fn statements(numbers: &mut Numbers, remove: bool, many: bool) -> String {
    let mut all = vec![];
    for _ in 0..1 + numbers.below(9) {
        let sign = ["", "-"][usize::from(remove && numbers.below(2) == 0)];
        let id = |numbers: &mut Numbers, count| match numbers.below(4) {
            0 if many => "*".to_string(),
            _ => numbers.below(count).to_string(),
        };
        let bytes = match numbers.below(2) {
            0 => String::new(),
            _ => format!(":{}", numbers.below(47)),
        };
        let layers = match numbers.below(2) {
            0 => String::new(),
            _ => format!(":L{}", numbers.below(5)),
        };
        let place = [
            index(numbers, "t", 6, 3, many),
            index(numbers, "c", 2, 1, many),
            index(numbers, "r", 2, 1, many),
            index(numbers, "p", 4, 2, many),
        ]
        .concat();
        all.push(match numbers.below(7) {
            0 => format!("{sign}Hm{bytes}"),
            1 => format!("{sign}H{}{bytes}", id(numbers, 6)),
            2 => format!("{sign}M{}{bytes}", id(numbers, 2)),
            3 => format!("{sign}T{}{bytes}", id(numbers, 6)),
            4 => format!("{sign}P{}{bytes}", id(numbers, 60)),
            _ if !place.is_empty() => format!("{sign}{place}{layers}"),
            _ => format!("{sign}P{}{layers}", id(numbers, 60)),
        });
    }
    all.join(",")
}
fn tile_parts(numbers: &mut Numbers, remove: bool) -> String {
    let mut all = vec![];
    for _ in 0..1 + numbers.below(4) {
        let sign = ["", "-"][usize::from(remove && numbers.below(2) == 0)];
        let (tile, part) = (numbers.below(6), numbers.below(4));
        let last = (tile + numbers.below(3), part + numbers.below(3));
        all.push(match numbers.below(2) {
            0 => format!("{sign}{tile}.{part}"),
            _ => format!("{sign}{tile}.{part}-{}.{}", last.0, last.1),
        });
    }
    all.join(",")
}

#[test]
fn a_request_on_its_own_matches_a_flag_for_each_byte() {
    let mut numbers = Numbers(7);
    for round in 0..3000 {
        let text = match round % 4 {
            0 => format!("need={}", statements(&mut numbers, false, true)),
            1 => format!(
                "need={}&tpneed={}",
                statements(&mut numbers, false, true),
                tile_parts(&mut numbers, false)
            ),
            2 => format!("model={}", statements(&mut numbers, true, true)),
            _ => format!(
                "model={}&tpmodel={}",
                statements(&mut numbers, true, true),
                tile_parts(&mut numbers, true)
            ),
        };
        let query = query(&text);
        let model = ServerModel::for_request(&query, &Toy, true, 1000).unwrap();
        for (key, expected) in reference(&query) {
            assert_eq!(flags(&model, key), expected, "{text} for {key:?}");
        }
        let other = ServerModel::for_request(&query, &Toy, false, 1000).unwrap();
        assert_eq!(flags(&other, key(6, 0)), [false; SPAN]);
    }
}

/// In a session a model lasts, a removal always counts, and an addition that
/// names one bin or tile-parts does too.
#[test]
fn a_session_matches_a_flag_for_each_byte() {
    let mut numbers = Numbers(11);
    for _ in 0..400 {
        let mut model = ServerModel::new(1000);
        let mut told = vec![];
        let mut parts = vec![];
        for _ in 0..4 {
            // Additions that name many bins may be passed over, so none here.
            let text = statements(&mut numbers, true, false);
            let kept: Vec<&str> = text
                .split(',')
                .filter(|entry| {
                    let entry = entry.split(':').next().unwrap();
                    entry.starts_with('-')
                        || !entry.starts_with(['t', 'c', 'r', 'p'])
                        || ["t", "c", "r", "p"].iter().all(|name| entry.contains(name))
                })
                .collect();
            let more = tile_parts(&mut numbers, true);
            let mut request = "cid=a".to_string();
            if !kept.is_empty() {
                request += &format!("&model={}", kept.join(","));
                told.push(kept.join(","));
            }
            // Tiles are told of in one field at a time, to keep their order.
            if !kept.iter().any(|entry| entry.contains('T')) {
                request += &format!("&tpmodel={more}");
                parts.push((told.len(), more));
            }
            model.update(&query(&request), &Toy);
        }
        if parts.len() < 4 && told.iter().any(|text| text.contains('T')) {
            continue;
        }
        let mut whole = Query::default();
        whole.model =
            (!told.is_empty()).then(|| query(&format!("model={}", told.join(","))).model.unwrap());
        let joined: Vec<String> = parts.into_iter().map(|(_, text)| text).collect();
        whole.tpmodel = query(&format!("tpmodel={}", joined.join(","))).tpmodel;
        for (key, expected) in reference(&whole) {
            assert_eq!(flags(&model, key), expected, "{whole:?} for {key:?}");
        }
    }
}

#[test]
fn statements_of_another_codestream_change_nothing() {
    let model = |text: &str| ServerModel::for_request(&query(text), &Toy, true, 9).unwrap();
    let head = key(6, 0);
    for (text, held) in [
        ("model=Hm", true),
        ("model=[1],Hm", false),
        ("model=[1-],Hm,[0],-Hm:3,Hm", true),
        ("model=[0-4],Hm,[3],-Hm", true),
        // The first codestream asked for is the one that is meant.
        ("stream=2,0&model=Hm", false),
        ("stream=2,0&model=[0],Hm", true),
    ] {
        let prefix = model(text).prefix(head, &Toy);
        assert_eq!(prefix.is_none(), held, "{text}");
    }
    let tile = key(4, 1);
    assert_eq!(model("tpmodel=[3],1.0-1.1").prefix(tile, &Toy), Some(0));
    assert_eq!(model("tpmodel=[0],1.0").prefix(tile, &Toy), Some(10));
}

/// Tiles 2 to 3 are the end of one row and the start of the next, so they are
/// no rectangle. The safe reading holds the client to have less.
#[test]
fn corners_the_wrong_way_round_never_add_and_always_remove() {
    let model = |text: &str| ServerModel::for_request(&query(text), &Toy, true, 9).unwrap();
    let held = |model: &ServerModel, tile| model.prefix(key(0, tile), &Toy).is_none();
    let adds = model("model=t2-3r0");
    assert!((0..6).all(|tile| !held(&adds, tile)));
    let removes = model("model=P*,-t2-3r0");
    let left: Vec<u64> = (0..6).filter(|&tile| held(&removes, tile)).collect();
    assert_eq!(left, [0, 1, 4, 5]);
}

#[test]
fn a_model_without_room_forgets_and_never_invents() {
    let mut model = ServerModel::new(2);
    model.update(&query("cid=a&model=P1,P2,P3,P4,Hm"), &Toy);
    assert_eq!(model.len(), 2);
    assert_eq!(model.prefix(key(0, 1), &Toy), None);
    assert_eq!(model.prefix(key(0, 3), &Toy), Some(0));
    assert!(!model.sent(key(0, 3), 0, 9, &Toy));
    model.update(&query("cid=a&model=-P1,P3:4"), &Toy);
    assert_eq!(model.prefix(key(0, 1), &Toy), Some(0));
    assert_eq!(model.prefix(key(0, 3), &Toy), Some(4));
    // Far-off tiles, of which only six exist.
    let mut model = ServerModel::new(1000);
    model.update(&query("cid=a&tpmodel=0.0-18446744073709551615.9"), &Toy);
    assert_eq!(model.len(), 6);
    // A bin in many pieces: more than are kept are forgotten.
    let mut model = ServerModel::new(1);
    for at in 0..40 {
        model.sent(key(0, 0), 1 + at * 2, 2 + at * 2, &Toy);
    }
    let gap = model.gap(key(0, 0), 0, &Toy);
    assert_eq!(gap, Some((0, 1)));
    assert_eq!(model.gap(key(0, 0), 60, &Toy), Some((60, u64::MAX)));
    model.unsent(key(0, 0), 1, &Toy);
    assert!(model.is_empty());
    // Too many entries that each stand for many bins.
    let text = format!("model={}", vec!["P*"; MOST_PATTERNS + 1].join(","));
    assert_eq!(
        ServerModel::for_request(&query(&text), &Toy, true, 9).unwrap_err(),
        Error::Limit
    );
}

#[test]
fn a_client_tells_what_it_has_gained_and_lost() {
    let believed: CacheModel = [
        (key(6, 0), Known::Complete),
        (key(0, 1), Known::Complete),
        (key(0, 2), Known::Prefix(20)),
        (key(0, 3), Known::Prefix(5)),
        (key(8, 0), Known::Prefix(5)),
    ]
    .into();
    let held: CacheModel = [
        (key(6, 0), Known::Complete),
        (key(0, 2), Known::Prefix(8)),
        (key(0, 3), Known::Complete),
        (key(4, 1), Known::Prefix(12)),
        (key(8, 0), Known::Prefix(5)),
    ]
    .into();
    let mut request = Query::default();
    request.model = Some(Statement::correct(&believed, &held));
    assert_eq!(request.encode().unwrap(), "model=-P1,-P2:8,P3,T1:12");
    let mut told = Query::default();
    told.model = Some(Statement::declare(&believed));
    let mut model = ServerModel::for_request(&told, &Toy, true, 99).unwrap();
    model.update(&request, &Toy);
    for id in 0..5 {
        for class in [0, 4] {
            let expected = match held.get(&key(class, id)) {
                None => Some(0),
                Some(Known::Prefix(bytes)) => Some(*bytes),
                Some(Known::Complete) => None,
            };
            assert_eq!(model.prefix(key(class, id), &Toy), expected);
        }
    }
    assert!(Statement::correct(&held, &held).is_empty());
}
