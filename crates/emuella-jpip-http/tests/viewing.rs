//! What clients that keep to the rules get.
mod common;

use common::*;
use emuella_j2k::{ComponentLayout, Image, PartialDecodeOptions, Region, decode_partial};
use emuella_jpip::{EndReason, StreamKind};
use std::{sync::atomic::Ordering, time::Duration};

const KINDS: [(StreamKind, &str); 2] = [
    (StreamKind::Jpp, "jpp-stream"),
    (StreamKind::Jpt, "jpt-stream"),
];

fn decode(file: &[u8], region: Option<Region>) -> Image {
    let options = PartialDecodeOptions::default()
        .with_target_layout(ComponentLayout::Planar)
        .with_region(region);
    decode_partial(file, &options).unwrap()
}

/// The name of the channel in a `JPIP-cnew` header.
fn channel(response: &Response) -> String {
    let header = response.header("jpip-cnew").unwrap();
    let mut parts = header.split(',');
    let name = parts.next().unwrap().strip_prefix("cid=").unwrap();
    assert_eq!(parts.collect::<Vec<_>>(), ["transport=http"]);
    name.into()
}

#[test]
fn a_picture_comes_whole_or_a_little_at_a_time() {
    let original = decode(&file(), None);
    let server = serve(|_| {});
    for (kind, name) in KINDS {
        let mut client = Client::new(&server);
        let all = client.get(&format!("{WHOLE}&type={name}"));
        assert_eq!(all.header("content-type"), Some(&*format!("image/{name}")));
        assert_eq!(all.header("jpip-tid"), Some(ID));
        let mut cache = empty_cache(kind);
        assert_eq!(take(&mut cache, kind, &all), EndReason::WindowDone);
        let image = rebuild(&cache, kind);
        assert!(image.is_complete());
        assert_eq!(decode(&image.bytes, None), original);

        // In a session, the server remembers what it has sent.
        let mut cache = empty_cache(kind);
        let first = client.get(&format!("{WHOLE}&type={name}&cnew=http&len=900"));
        assert_eq!(take(&mut cache, kind, &first), EndReason::ByteLimit);
        let (cid, mut requests) = (channel(&first), 1);
        loop {
            // A session does not mind on which connection a request comes.
            if requests % 3 == 0 {
                client = Client::new(&server);
            }
            let next = client.get(&format!("{WHOLE}&cid={cid}&len=900"));
            assert_eq!(next.header("jpip-tid"), Some(ID));
            assert_eq!(next.header("jpip-cnew"), None);
            requests += 1;
            if take(&mut cache, kind, &next) == EndReason::WindowDone {
                break;
            }
        }
        assert!(requests > 5, "{requests}");
        assert_eq!(decode(&rebuild(&cache, kind).bytes, None), original);
        // The parts together are the whole, but for a header of each message.
        let again = client.get(&format!("{WHOLE}&cid={cid}"));
        assert_eq!(again.messages(kind), (vec![], EndReason::WindowDone));

        let last = client.get(&format!("cid={cid}&cclose=*"));
        assert_eq!(last.status, 200);
        assert_eq!(client.get(&format!("{WHOLE}&cid={cid}")).status, 503);
    }
}

#[test]
fn a_window_is_that_of_the_original() {
    let server = serve(|_| {});
    let region = Region {
        x: 33,
        y: 4,
        width: 25,
        height: 17,
    };
    let mut client = Client::new(&server);
    for (kind, name) in KINDS {
        let response = client.get(&format!("fsiz=75,52&roff=33,4&rsiz=25,17&type={name}"));
        assert_eq!(response.header("jpip-fsiz"), None);
        let mut cache = empty_cache(kind);
        assert_eq!(take(&mut cache, kind, &response), EndReason::WindowDone);
        let image = rebuild(&cache, kind);
        // Two of the four tiles are not in the window.
        assert!(!image.is_complete() && image.absent_packets > 0);
        assert_eq!(
            decode(&image.bytes, Some(region)),
            decode(&file(), Some(region))
        );
    }
    // A frame that no resolution has is made one that there is.
    let smaller = client.get("fsiz=50,50&layers=9&comps=1,4-6");
    assert_eq!(smaller.header("jpip-fsiz"), Some("38,26"));
    assert_eq!(smaller.header("jpip-rsiz"), Some("38,26"));
    assert_eq!(smaller.header("jpip-layers"), Some("3"));
    assert_eq!(smaller.header("jpip-comps"), Some("1"));
    let fewer = client.get("fsiz=38,26&layers=1&comps=1");
    assert_eq!(fewer.header("jpip-layers"), None);
    assert_eq!(fewer.header("jpip-comps"), None);
    assert!(fewer.body.len() < smaller.body.len());
}

#[test]
fn a_request_may_want_less_than_a_picture() {
    let server = serve(|_| {});
    let mut client = Client::new(&server);
    let classes = |response: &Response, kind| {
        let (messages, end) = response.messages(kind);
        assert_eq!(end, EndReason::WindowDone);
        messages
            .iter()
            .map(|(key, ..)| key.class)
            .collect::<Vec<_>>()
    };
    // Without a frame size, the main header and what goes with it.
    for (kind, name) in KINDS {
        let headers = classes(&client.get(&format!("type={name}")), kind);
        assert_eq!(headers.last(), Some(&6));
        assert!(headers.len() > 1 && headers[..headers.len() - 1].iter().all(|class| *class == 8));
    }
    let boxes = classes(
        &client.get(&format!("{WHOLE}&metareq=[jp2h]!!")),
        StreamKind::Jpp,
    );
    assert!(!boxes.is_empty() && boxes.iter().all(|class| *class == 8));
    // Boxes with priority go before the image, and the others after it.
    let after = classes(
        &client.get(&format!("{WHOLE}&metareq=[*:9]")),
        StreamKind::Jpp,
    );
    assert_eq!(after.iter().filter(|class| **class == 6).count(), 1);

    let none = client.get(&format!("{WHOLE}&len=0&layers=5"));
    assert_eq!((none.status, none.body.len()), (200, 0));
    assert_eq!(none.header("content-length"), Some("0"));
    assert_eq!(none.header("jpip-layers"), Some("3"));
    assert_eq!(none.header("content-type"), Some("image/jpp-stream"));
    let little = client.get(&format!("{WHOLE}&len=1"));
    assert_eq!(
        little.messages(StreamKind::Jpp),
        (vec![], EndReason::ByteLimit)
    );
    let enough = little.header("jpip-len").unwrap();
    let some = client.get(&format!("{WHOLE}&len={enough}"));
    assert_eq!(some.messages(StreamKind::Jpp).0.len(), 1);
    assert_eq!(some.header("jpip-len"), None);
}

#[test]
fn a_client_says_what_it_has() {
    let server = serve(|_| {});
    let mut client = Client::new(&server);
    let bins = |response: Response| {
        let (messages, _) = response.messages(StreamKind::Jpp);
        messages
            .into_iter()
            .map(|(key, start, _)| ([key.class, key.id], start))
    };
    let all: Vec<_> = bins(client.get(WHOLE)).collect();
    // Precinct 1 is the first of tile 1, by its number and by its place.
    for name in ["P1", "t1c0r0p0"] {
        let part: Vec<_> = bins(client.get(&format!("{WHOLE}&model=Hm,{name}:L2,P2:3"))).collect();
        assert!(!part.iter().any(|(key, _)| *key == [6, 0]));
        let first = |id| part.iter().find(|(key, _)| *key == [0, id]).unwrap().1;
        assert!(first(1) > 0);
        assert_eq!((first(0), first(2)), (0, 3));
    }
    assert!(all.contains(&([6, 0], 0)));
    // What is said of another version of the image does not count.
    let other = client.get(&format!("{WHOLE}&tid=harbour.v6&model=Hm"));
    assert_eq!(other.header("jpip-tid"), Some(ID));
    assert!(bins(other).any(|bin| bin == ([6, 0], 0)));
    let same = client.get(&format!("{WHOLE}&tid={ID}&model=Hm,P*"));
    assert_eq!(same.header("jpip-tid"), None);
    assert!(bins(same).all(|(key, _)| key[0] != 6 && key[0] != 0));

    // The same in a session, where it also takes back.
    let opened = client.get(&format!("{WHOLE}&cnew=http&model=t1c0r0p0:L2"));
    let cid = channel(&opened);
    assert!(bins(opened).find(|(key, _)| *key == [0, 1]).unwrap().1 > 0);
    let lost: Vec<_> = bins(client.get(&format!("{WHOLE}&cid={cid}&model=-P1:L1,-Hm"))).collect();
    assert_eq!(lost.iter().filter(|(key, _)| *key != [0, 1]).count(), 1);
    assert!(lost.contains(&([6, 0], 0)));
    assert!(lost.iter().any(|(key, start)| *key == [0, 1] && *start > 0));
}

#[test]
fn requests_of_a_channel_have_their_turn() {
    let server = serve(|_| {});
    let mut clients = [(); 3].map(|()| Client::new(&server));
    let [one, two, three] = &mut clients;
    let cid = channel(&one.get("cnew=http&qid=1"));
    // The third waits for the second.
    one.ask(&format!("cid={cid}&qid=3&wait=yes"));
    std::thread::sleep(Duration::from_millis(100));
    let second = two.get(&format!("cid={cid}&qid=2&{WHOLE}"));
    assert_eq!(second.header("jpip-qid"), Some("2"));
    let third = one.read();
    assert_eq!((third.status, third.header("jpip-qid")), (200, Some("3")));

    // The sixth takes over from the fifth, which has not started.
    one.ask(&format!("cid={cid}&qid=5"));
    two.ask(&format!("cid={cid}&qid=6"));
    std::thread::sleep(Duration::from_millis(100));
    three.ask(&format!("cid={cid}&qid=4&wait=yes"));
    assert!([200, 202].contains(&three.read().status));
    let fifth = one.read();
    assert_eq!((fifth.status, fifth.header("jpip-qid")), (202, Some("5")));
    assert_eq!(fifth.header("content-length"), Some("0"));
    assert_eq!(two.read().status, 200);

    // A request that is refused has had its turn too.
    let refused = one.get(&format!("cid={cid}&qid=7&fsiz=0x5"));
    assert_eq!(
        (refused.status, refused.header("jpip-qid")),
        (400, Some("7"))
    );
    assert_eq!(one.get(&format!("cid={cid}&qid=8")).status, 200);
    assert_eq!(one.get(&format!("cid={cid}&qid=8")).status, 400);
}

#[test]
fn preferences_and_forms_are_kept_to_or_refused() {
    let server = serve(|_| {});
    let mut client = Client::new(&server);
    let unmet = client.get("pref=meta:orig/r,progressive/r");
    assert_eq!(
        (unmet.status, unmet.header("jpip-pref")),
        (501, Some("meta:orig/r"))
    );
    assert_eq!(
        client.get("pref=meta:orig,progressive/r,concise").status,
        200
    );

    let longer = client.get(&format!("{WHOLE}&type=jpp-stream;ptype=ext&align=yes"));
    assert_eq!(
        longer.header("content-type"),
        Some("image/jpp-stream;ptype=ext")
    );
    let (messages, _) = longer.messages(StreamKind::Jpp);
    assert!(messages.iter().any(|(key, ..)| key.class == 0));

    let accepting = |client: &mut Client, media: &str| {
        client.send(format!(
            "GET /{NAME}?{WHOLE} HTTP/1.1\r\nHost: localhost\r\nAccept: {media}\r\n\r\n"
        ));
        client.read().header("content-type").unwrap().to_string()
    };
    assert_eq!(
        accepting(&mut client, "image/jpt-stream"),
        "image/jpt-stream"
    );
    let both = "image/jpt-stream, image/jpp-stream";
    assert_eq!(accepting(&mut client, both), "image/jpp-stream");
    assert_eq!(client.get("type=raw").status, 415);

    // A session keeps to one form.
    let cid = channel(&client.get("cnew=http&type=jpt-stream"));
    let next = client.get(&format!("cid={cid}"));
    assert_eq!(next.header("content-type"), Some("image/jpt-stream"));
    assert_eq!(
        client.get(&format!("cid={cid}&type=jpp-stream")).status,
        415
    );
    // The server has channels over HTTP alone.
    assert_eq!(client.get("cnew=http-udp").header("jpip-cnew"), None);
    channel(&client.get("cnew=http-udp,http"));
}

/// A server that cannot read an image says so, and has not counted as sent what
/// it could not send.
#[test]
fn an_image_that_cannot_be_read_is_an_error_of_the_server() {
    let shelf = Shelf::new(file());
    let broken = shelf.broken.clone();
    let server = serve_shelf(shelf, |_| {});
    let mut client = Client::new(&server);
    let mut cache = empty_cache(StreamKind::Jpp);
    let opened = client.get("cnew=http&qid=1");
    take(&mut cache, StreamKind::Jpp, &opened);
    let cid = channel(&opened);
    broken.store(true, Ordering::SeqCst);
    let failed = client.get(&format!("cid={cid}&qid=2&{WHOLE}"));
    // The headers of the tiles are at hand, so the response has begun.
    assert_eq!(failed.header("jpip-qid"), Some("2"));
    let reason = take(&mut cache, StreamKind::Jpp, &failed);
    assert_eq!(reason, EndReason::Unspecified);
    let nothing = client.get(&format!("cnew=http&{WHOLE}"));
    assert_eq!((nothing.status, nothing.header("jpip-cnew")), (500, None));
    // On a channel that there was before, an error status would have to leave
    // everything as it was. So the response is one without data.
    let nothing = client.get(&format!("cid={cid}&qid=3&{WHOLE}"));
    assert_eq!(
        nothing.messages(StreamKind::Jpp),
        (vec![], EndReason::Unspecified)
    );
    // So is that of a request on its own which has closed a channel.
    let other = channel(&client.get("cnew=http&len=0"));
    let nothing = client.get(&format!("cclose={other}&{WHOLE}"));
    assert_eq!(
        nothing.messages(StreamKind::Jpp),
        (vec![], EndReason::Unspecified)
    );
    broken.store(false, Ordering::SeqCst);
    assert_eq!(client.get(&format!("cid={other}&len=0")).status, 503);

    let rest = client.get(&format!("cid={cid}&qid=4&{WHOLE}"));
    assert_eq!(
        take(&mut cache, StreamKind::Jpp, &rest),
        EndReason::WindowDone
    );
    assert!(rebuild(&cache, StreamKind::Jpp).is_complete());
}

/// The time for a response may end after a request on its own has closed a
/// channel. It is too late to refuse the request then, so it is answered with
/// what there was time for.
#[test]
fn time_may_end_after_a_channel_was_closed() {
    let shelf = Shelf::new(file());
    let slow = shelf.slow.clone();
    let server = serve_shelf(shelf, |limits| {
        limits.response_time = Duration::from_millis(500);
        limits.message_bytes = 20;
    });
    let mut client = Client::new(&server);
    assert_eq!(client.get(WHOLE).status, 200);
    let cid = channel(&client.get("cnew=http&len=0"));
    slow.store(true, Ordering::SeqCst);
    let part = client.get(&format!("cclose={cid}&{WHOLE}"));
    slow.store(false, Ordering::SeqCst);
    assert_eq!(part.status, 200);
    let mut cache = empty_cache(StreamKind::Jpp);
    let reason = take(&mut cache, StreamKind::Jpp, &part);
    assert_eq!(reason, EndReason::ResponseLimit);
    assert!(cache.bytes() > 0);
    assert_eq!(client.get(&format!("cid={cid}&len=0")).status, 503);
    let whole = client.get(WHOLE);
    assert!(whole.body.len() > part.body.len());
}

/// What a refused request says of the client's cache, and the channels that it
/// would close, count for nothing (D.1.4).
#[test]
fn a_refused_request_changes_nothing() {
    // Room for the plan of one tile, and not for that of all four.
    let server = serve(|limits| limits.index_bytes = 4800);
    let mut client = Client::new(&server);
    const PART: &str = "fsiz=75,52&rsiz=9,9&comps=0";
    let cid = channel(&client.get(&format!("cnew=http&{PART}")));
    let refused = client.get(&format!("cid={cid}&{WHOLE}&model=-Hm&cclose=*"));
    assert_eq!(refused.status, 500);
    // Nor does one that is not on the channel.
    let refused = client.get(&format!("cclose={cid}&{WHOLE}"));
    assert_eq!(refused.status, 500);
    let again = client.get(&format!("cid={cid}&{PART}"));
    let nothing = (vec![], EndReason::WindowDone);
    assert_eq!(again.messages(StreamKind::Jpp), nothing);
    let again = client.get(&format!("cid={cid}&{PART}&model=-Hm"));
    let (messages, _) = again.messages(StreamKind::Jpp);
    assert_eq!(messages.len(), 1);
}

/// A source that takes its time, and a response that may not. The response has
/// what there was time for, and the next one goes on from there.
#[test]
fn a_response_ends_when_its_time_is_up() {
    for (kind, name) in KINDS {
        let shelf = Shelf::new(file());
        let slow = shelf.slow.clone();
        let time = Duration::from_millis(250);
        let server = serve_shelf(shelf, |limits| limits.response_time = time);
        let mut client = Client::new(&server);
        let opened = client.get(&format!("cnew=http&type={name}"));
        let mut cache = empty_cache(kind);
        take(&mut cache, kind, &opened);
        let cid = channel(&opened);
        slow.store(true, Ordering::SeqCst);
        let mut part_way = 0;
        loop {
            let response = client.get(&format!("cid={cid}&{WHOLE}"));
            match take(&mut cache, kind, &response) {
                EndReason::WindowDone => break,
                end => assert_eq!(end, EndReason::ResponseLimit),
            }
            part_way += usize::from(!response.messages(kind).0.is_empty());
        }
        assert!(part_way > 0);
        assert_eq!(
            decode(&rebuild(&cache, kind).bytes, None),
            decode(&file(), None)
        );
    }
}
