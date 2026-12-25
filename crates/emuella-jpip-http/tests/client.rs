//! What the client gets from the server of this package, over connections that
//! hold and ones that do not.
mod common;

use common::{HEIGHT, ID, NAME, Relay, Shelf, WIDTH, file, serve, serve_shelf};
use emuella_j2k::{
    ComponentLayout, DataBin, DataBinRebuild, GeneralEncodeComponent, GeneralEncodeControl,
    GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions,
    GeneralEncodePacketHeaders, Image, J2kError, PartialDecodeOptions, RebuiltImage, Region,
    decode_partial, encode_general_with,
};
use emuella_jpip::{BinKey, EndReason, FrameSize, Query, Round, StreamKind};
use emuella_jpip_http::{Client, ClientError, ClientOptions, Fetched, Server};
use std::{sync::atomic::Ordering, time::Duration};

const FORMS: [StreamKind; 2] = [StreamKind::Jpp, StreamKind::Jpt];

fn options(form: StreamKind) -> ClientOptions {
    let mut options = ClientOptions::default();
    options.form = form;
    options.limits.pause = Duration::ZERO;
    options
}

fn url(server: &Server) -> String {
    format!("http://{}/{NAME}", server.address())
}

/// The window of a region at the size of the whole image.
fn window(size: [u32; 2], offset: [u32; 2], region: [u32; 2]) -> Query {
    let mut query = Query::default();
    let round = Round::Down;
    let size = size.map(u64::from);
    query.fsiz = Some(FrameSize { size, round });
    query.roff = Some(offset.map(u64::from));
    query.rsiz = Some(region.map(u64::from));
    query
}

fn whole() -> Query {
    window([WIDTH, HEIGHT], [0, 0], [WIDTH, HEIGHT])
}

fn picture(client: &Client) -> RebuiltImage {
    match client.picture().unwrap() {
        DataBinRebuild::Rebuilt(image) => image,
        other => panic!("{other:?}"),
    }
}

fn decode(bytes: &[u8], region: Option<Region>) -> Image {
    let options = PartialDecodeOptions::default()
        .with_target_layout(ComponentLayout::Planar)
        .with_region(region);
    decode_partial(bytes, &options).unwrap()
}

/// Ask until the window is complete, and count the responses.
fn finish(client: &mut Client, wanted: &Query) -> usize {
    let mut responses = 1;
    while !client.fetch(wanted).unwrap().is_complete() {
        responses += 1;
    }
    responses
}

/// A large image with detail everywhere, in one tile or several.
fn large_image(side: u32, tile: u32) -> Vec<u8> {
    let mut state = 1_u32;
    let samples: Vec<u8> = (0..side * side)
        .map(|at| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let (x, y) = (at % side, at / side);
            ((x / 9 + y / 7) % 180 + (state >> 27)) as u8
        })
        .collect();
    let component = GeneralEncodeComponent::new(8, false, &samples, side as usize);
    encode_general_with(
        &GeneralEncodeImage::new(side, side, std::slice::from_ref(&component)),
        &GeneralEncodeOptions::default()
            .with_decomposition_levels(4)
            .with_code_block_exponents(6, 6)
            .with_precinct_exponents([(7, 7); 33])
            .with_tile_size(tile, tile),
        &GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&[6, 13, 255])),
        &GeneralEncodeControl::default(),
    )
    .unwrap()
}

/// The end-to-end proof: a region of a large image takes a small part of the
/// bytes that the image has, there is a picture at each step on the way, and
/// the last one has the samples of the original there. That holds over
/// connections that break in the middle.
#[test]
fn a_region_of_a_large_image_takes_a_part_of_its_bytes() {
    const SIDE: u32 = 1536;
    let image = large_image(SIDE, SIDE);
    let region = Region {
        x: 700,
        y: 900,
        width: 200,
        height: 160,
    };
    let original = decode(&image, Some(region));
    let server = serve_shelf(Shelf::new(image.clone()), |_| {});
    // The second and the third connection are cut in their responses.
    let relay = Relay::start(server.address(), &[None, Some(9000), Some(20_000)]);
    let url = format!("http://{}/{NAME}", relay.address());
    let mut client = Client::new(&url, options(StreamKind::Jpp)).unwrap();

    // The size of the image, to choose a window by.
    let first = client.fetch(&Query::default()).unwrap();
    assert!(first.is_complete());
    assert_eq!(client.image_size(), Some([SIDE, SIDE]));
    assert_eq!(picture(&client).packets, 0);
    relay.cut();

    let mut wanted = window([SIDE; 2], [700, 900], [200, 160]);
    wanted.len = Some(16_000);
    let (mut packets, mut steps, mut attempts) = (0, 0, 0);
    loop {
        let fetched = client.fetch(&wanted).unwrap();
        attempts += fetched.attempts;
        let image = picture(&client);
        assert!(image.packets > packets);
        packets = image.packets;
        steps += 1;
        let shown = decode(&image.bytes, Some(region));
        if fetched.is_complete() {
            assert_eq!(shown, original);
            break;
        }
        assert_eq!(fetched.end, EndReason::ByteLimit);
        assert_ne!(shown, original);
    }
    assert!(steps >= 4, "{steps}");
    // The first was gone, and two broke.
    assert_eq!(attempts, steps + 2);
    assert_eq!(relay.connections(), 4);

    // The region is a seventieth of the image, and its precincts reach further.
    let (received, size) = (client.bytes_received(), image.len() as u64);
    println!("{received} bytes for a region of an image of {size}");
    assert!(received * 8 < size, "{received} of {size}");
    client.close();
}

#[test]
fn a_window_comes_in_either_form() {
    let server = serve(|_| {});
    for form in FORMS {
        let mut client = Client::new(&url(&server), options(form)).unwrap();
        assert!(client.picture().is_ok_and(|picture| {
            picture == DataBinRebuild::Waiting(DataBin::MainHeader)
                || picture == DataBinRebuild::Waiting(DataBin::Metadata(0))
        }));
        assert_eq!((client.image_size(), client.image_area()), (None, None));
        let region = Region {
            x: 45,
            y: 5,
            width: 20,
            height: 20,
        };
        let fetched = client.fetch(&window([WIDTH, HEIGHT], [45, 5], [20, 20]));
        let fetched = fetched.unwrap();
        assert!(fetched.is_complete());
        assert_eq!((fetched.end, fetched.attempts), (EndReason::WindowDone, 1));
        assert_eq!(fetched.bytes, client.bytes_received());
        assert_eq!(client.cache().identity(), Some(ID));
        assert_eq!(client.image_size(), Some([WIDTH, HEIGHT]));
        let area = client.image_area().unwrap();
        assert_eq!((area.start, area.end), ([0; 2], [WIDTH, HEIGHT]));
        let image = picture(&client);
        assert!(!image.is_complete());
        assert_eq!(
            decode(&image.bytes, Some(region)),
            decode(&file(), Some(region))
        );
        assert!(client.fetch(&whole()).unwrap().is_complete());
        let image = picture(&client);
        assert!(image.is_complete());
        assert_eq!(decode(&image.bytes, None), decode(&file(), None));
        // The codestream alone has the same samples, and none of the boxes.
        let DataBinRebuild::Rebuilt(codestream) = client.codestream().unwrap() else {
            panic!("the codestream has not come");
        };
        assert_eq!(codestream.bytes[..2], [0xff, 0x4f]);
        assert!(image.bytes.ends_with(&codestream.bytes));
        assert_eq!(
            decode(&codestream.bytes, None).data,
            decode(&file(), None).data
        );
        // There is no more, and the server knows it.
        let nothing = client.fetch(&whole()).unwrap();
        assert!(nothing.is_complete() && nothing.bytes < 300);
        client.close();
    }
}

/// What the server says of a window that it does not serve as it was asked for.
#[test]
fn the_reply_says_what_was_served() {
    let server = serve(|_| {});
    let mut client = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    let mut wanted = window([40, 30], [0, 0], [40, 30]);
    let Fetched { reply, .. } = client.fetch(&wanted).unwrap();
    assert_eq!(reply.fsiz, Some([38, 26]));
    // Only the headers are wanted.
    wanted.len = Some(0);
    let nothing = client.fetch(&wanted).unwrap();
    assert_eq!(nothing.end, EndReason::ByteLimit);
    assert_eq!(nothing.reply.fsiz, Some([38, 26]));
}

/// After a response that breaks at any of the bytes tried, nothing that came is sent
/// again but headers.
#[test]
fn a_connection_breaks_in_a_response() {
    // A session whose name the client never learnt stays for its idle time.
    let server = serve(|limits| limits.sessions.sessions = 4000);
    for (form, step) in FORMS.into_iter().zip([7, 19]) {
        let mut wanted = whole();
        wanted.len = Some(700);
        let mut sound = Client::new(&url(&server), options(form)).unwrap();
        let first = sound.fetch(&wanted).unwrap().bytes as usize;
        finish(&mut sound, &whole());
        let expected = picture(&sound).bytes;
        let all = sound.bytes_received();
        for cut in (0..first).step_by(step) {
            let relay = Relay::start(server.address(), &[Some(cut)]);
            let url = format!("http://{}/{NAME}", relay.address());
            let mut client = Client::new(&url, options(form)).unwrap();
            let fetched = client.fetch(&wanted).unwrap();
            // The last bytes are the end of a chunk and an empty one.
            let lost = if fetched.attempts == 1 { 7 } else { first };
            assert!(first - cut <= lost, "{cut} of {first}");
            assert!(fetched.attempts <= 2 && fetched.reply.cnew.is_some());
            finish(&mut client, &whole());
            assert_eq!(picture(&client).bytes, expected, "{cut}");
            // The heads of three responses, and the headers of messages.
            assert!(client.bytes_received() < all + 1200, "{cut}");
            client.close();
        }
    }
}

/// The server closes connections that are idle, and keeps the session.
#[test]
fn an_idle_connection_is_replaced() {
    let server = serve(|limits| limits.idle_time = Duration::from_millis(300));
    let mut client = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    let mut wanted = whole();
    wanted.len = Some(700);
    let first = client.fetch(&wanted).unwrap();
    assert!(first.reply.cnew.is_some());
    std::thread::sleep(Duration::from_millis(600));
    let next = client.fetch(&wanted).unwrap();
    assert_eq!((next.attempts, next.reply.cnew), (1, None));
}

/// A session that has ended is followed by another, which is told what there
/// is.
#[test]
fn a_session_that_is_over_is_replaced() {
    for form in FORMS {
        let server = serve(|limits| limits.sessions.idle = 300);
        let mut client = Client::new(&url(&server), options(form)).unwrap();
        let mut wanted = whole();
        wanted.len = Some(2500);
        let first = client.fetch(&wanted).unwrap().reply.cnew.unwrap();
        std::thread::sleep(Duration::from_millis(600));
        let next = client.fetch(&whole()).unwrap();
        assert!(next.is_complete());
        // The channel is gone, and so is the one to close.
        assert_eq!(next.attempts, 3);
        assert_ne!(next.reply.cnew.unwrap().cid, first.cid);
        assert_eq!(decode(&picture(&client).bytes, None), decode(&file(), None));
    }
}

/// A server without sessions is told each time what the client holds, in a long
/// request once that is much.
#[test]
fn a_server_without_sessions_is_told_each_time() {
    let server = serve(|limits| limits.sessions.sessions = 0);
    for form in FORMS {
        let mut client = Client::new(&url(&server), options(form)).unwrap();
        let mut wanted = whole();
        wanted.len = Some(1500);
        assert!(client.fetch(&wanted).unwrap().reply.cnew.is_none());
        assert!(finish(&mut client, &wanted) > 3);
        assert_eq!(decode(&picture(&client).bytes, None), decode(&file(), None));
    }
    let image = large_image(1000, 100);
    let server = serve_shelf(Shelf::new(image.clone()), |limits| {
        limits.sessions.sessions = 0;
    });
    let mut client = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    let mut wanted = window([1000; 2], [0, 0], [1000; 2]);
    wanted.len = Some(300_000);
    let responses = finish(&mut client, &wanted) as u64;
    assert!(client.cache().bin_count() > 500);
    assert_eq!(decode(&picture(&client).bytes, None), decode(&image, None));
    let most = image.len() as u64 * 11 / 10 + responses * 1000;
    assert!(client.bytes_received() < most);
}

/// What is dropped is sent again, over a session of its own.
#[test]
fn what_is_forgotten_comes_again() {
    let server = serve(|_| {});
    let mut client = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    finish(&mut client, &whole());
    let all = client.bytes_received();
    client.forget();
    assert_eq!((client.cache().bin_count(), client.image_size()), (0, None));
    finish(&mut client, &whole());
    assert_eq!(client.bytes_received(), 2 * all);
    assert!(picture(&client).is_complete());
}

/// Asks until there is an error.
fn stall(client: &mut Client, wanted: &Query) -> EndReason {
    for _ in 0..200 {
        match client.fetch(wanted) {
            Ok(fetched) => assert!(!fetched.is_complete()),
            Err(ClientError::Stalled(reason)) => return reason,
            Err(error) => panic!("{error}"),
        }
    }
    panic!("no end after 200 calls");
}

/// Calls until a window is complete come to an end, even when it never is.
#[test]
fn a_window_that_never_completes_is_an_error() {
    // The server forgets what it has sent, and starts from the front.
    let server = serve(|limits| limits.sessions.bins = 40);
    let mut client = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    let mut wanted = whole();
    wanted.len = Some(3000);
    assert_eq!(stall(&mut client, &wanted), EndReason::ByteLimit);
    let held = client.cache().bin_count();
    // A part of the same window is still to be had.
    assert!(finish(&mut client, &window([WIDTH, HEIGHT], [0, 0], [9, 9])) > 0);
    assert!(held > 40 && client.cache().bin_count() >= held);
    // Nor does room for a message come.
    let mut client = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    wanted.len = Some(1);
    assert_eq!(stall(&mut client, &wanted), EndReason::ByteLimit);

    // An image that cannot be read any more, and then can.
    let shelf = Shelf::new(file());
    let broken = shelf.broken.clone();
    let server = serve_shelf(shelf, |_| {});
    let mut client = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    wanted.len = Some(3000);
    assert!(!client.fetch(&wanted).unwrap().is_complete());
    broken.store(true, Ordering::SeqCst);
    assert_eq!(stall(&mut client, &wanted), EndReason::Unspecified);
    broken.store(false, Ordering::SeqCst);
    finish(&mut client, &wanted);
    assert_eq!(decode(&picture(&client).bytes, None), decode(&file(), None));
}

/// A cache that is full says so, and keeps what it has.
#[test]
fn a_full_cache_is_an_error() {
    let server = serve(|_| {});
    let mut sound = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    finish(&mut sound, &whole());
    let (bytes, bins) = (sound.cache().bytes(), sound.cache().bin_count());
    let with = |bytes, bins| {
        let mut options = options(StreamKind::Jpp);
        (options.limits.cache.bytes, options.limits.cache.bins) = (bytes, bins);
        Client::new(&url(&server), options).unwrap()
    };
    finish(&mut with(bytes, bins), &whole());
    for (bytes, bins) in [(bytes - 1, bins), (bytes, bins - 1)] {
        let mut client = with(bytes, bins);
        for _ in 0..2 {
            let error = client.fetch(&whole()).unwrap_err();
            assert!(matches!(error, ClientError::CacheFull), "{error}");
            assert_eq!(client.cache().eviction_count(), 0);
            assert!(client.cache().is_complete(BinKey { class: 6, id: 0 }));
            assert!(picture(&client).packets > 0);
        }
    }
}

/// Fields that would upset what the client does are its own, and no request
/// goes out with them.
#[test]
fn the_client_sets_its_own_fields() {
    let server = serve(|_| {});
    let mut client = Client::new(&url(&server), options(StreamKind::Jpp)).unwrap();
    let set: [fn(&mut Query); 8] = [
        |query| query.target = Some("other".into()),
        |query| query.tid = Some("0".into()),
        |query| query.cid = Some("a".into()),
        |query| query.cnew = vec!["http".into()],
        |query| query.qid = Some(1),
        |query| query.wait = Some(true),
        |query| query.model = Some(vec![]),
        // Not one of these, but it cannot be sent.
        |query| query.quality = Some(101),
    ];
    for set in set {
        let mut wanted = whole();
        set(&mut wanted);
        let result = client.fetch(&wanted);
        assert!(matches!(result, Err(ClientError::Request(_))), "{wanted:?}");
    }
    assert_eq!(client.bytes_received(), 0);

    let elsewhere = format!("http://{}/nothing", server.address());
    let mut client = Client::new(&elsewhere, options(StreamKind::Jpp)).unwrap();
    let result = client.fetch(&whole());
    assert!(
        matches!(result, Err(ClientError::Status(404))),
        "{result:?}"
    );
    for url in ["https://localhost/a", "localhost/a", "http://localhost/a?b"] {
        let result = Client::new(url, ClientOptions::default());
        assert!(matches!(result, Err(ClientError::Url)), "{url}");
    }
}

/// Packet headers of several tiles in the main header, without the lengths that
/// would tell them apart, come over but make no picture. The error says why.
#[test]
fn packed_packet_headers_of_unknown_tiles_are_refused_by_name() {
    let samples: Vec<u8> = (0..64 * 64_u32).map(|at| (at * 7 % 251) as u8).collect();
    let component = GeneralEncodeComponent::new(8, false, &samples, 64);
    let image = GeneralEncodeImage::new(64, 64, std::slice::from_ref(&component));
    let encode = |tile| {
        let headers = GeneralEncodePacketHeaders::MainHeader;
        encode_general_with(
            &image,
            &GeneralEncodeOptions::default().with_tile_size(tile, tile),
            &GeneralEncodeMarkers::default().with_packet_headers(headers),
            &GeneralEncodeControl::default(),
        )
        .unwrap()
    };
    let fetch = |image: &[u8], form| {
        let server = serve_shelf(Shelf::new(image.to_vec()), |_| {});
        let mut client = Client::new(&url(&server), options(form)).unwrap();
        finish(&mut client, &window([64; 2], [0; 2], [64; 2]));
        client.picture()
    };
    let (one, several) = (encode(64), encode(32));
    for form in FORMS {
        let Ok(DataBinRebuild::Rebuilt(image)) = fetch(&one, form) else {
            panic!("one tile leaves no doubt");
        };
        assert_eq!(decode(&image.bytes, None), decode(&one, None));
        match fetch(&several, form) {
            Err(ClientError::Image(J2kError::Unsupported { detail, .. })) => {
                assert!(detail.contains("PPM") && detail.contains("TLM"), "{detail}");
            }
            other => panic!("{other:?}"),
        }
    }
}
