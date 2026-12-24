mod support;
use emuella_jpip::*;
use support::query;

fn headers(reply: &Reply) -> Vec<String> {
    let headers = reply.headers().unwrap();
    let text = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect();
    let read = Reply::parse(headers.iter().map(|(name, value)| (&**name, &**value)), 100);
    assert_eq!(read.as_ref(), Ok(reply));
    text
}

#[test]
fn a_reply_says_what_differs_and_nothing_else() {
    let plain = query("fsiz=100,50&tid=m1&stream=0&mset=0-2:3&layers=3");
    let area = ImageArea {
        start: [0, 0],
        end: [100, 50],
    };
    let mut reply = Reply::to(&plain, "m1", &["http"]);
    reply.set_window(&plain, &Window::for_query(area, &plain).unwrap());
    assert_eq!(headers(&reply), [""; 0]);

    let asked = query(
        "tid=0&qid=4&fsiz=70,40&roff=60,0&rsiz=20,10&stream=0-3&mset=0,7&roi=lake&quality=90",
    );
    let mut reply = Reply::to(&asked, "m1", &["http"]);
    // Served at 50 by 25: 60 of 70 is 42 of 50, and 80 is past the edge. Down,
    // 10 of 40 is 6.25 of 25.
    reply.set_window(&asked, &Window::for_query(area, &asked).unwrap());
    assert_eq!(
        headers(&reply),
        [
            "JPIP-tid: m1",
            "JPIP-qid: 4",
            "JPIP-fsiz: 50,25",
            "JPIP-rsiz: 8,7",
            "JPIP-roff: 42,0",
            "JPIP-stream: 0",
            "JPIP-roi: roi=no-roi",
            "JPIP-quality: -1",
            "JPIP-mset: 0",
        ]
    );
}

#[test]
fn a_server_lists_the_fields_that_it_handles() {
    let reply = Reply::to(&query("handled&tid=x"), "x", &["http", "https"]);
    let list = reply.handled.clone().unwrap();
    assert!(list.contains(&"cnew=http".into()) && list.contains(&"cnew=https".into()));
    assert!(list.contains(&"tpneed".into()) && !list.contains(&"cnew".into()));
    for absent in ["upload", "context", "csf", "sendto"] {
        assert!(!list.iter().any(|entry| entry == absent));
    }
    assert_eq!(headers(&reply).len(), 1);
}

#[test]
fn every_header_is_written_as_it_is_read() {
    let all = [
        ("JPIP-tid", "m1"),
        (
            "JPIP-cnew",
            "cid=q;7,transport=http,path=/a/b.cgi,host=eu.example,port=8080",
        ),
        ("JPIP-qid", "0"),
        ("JPIP-fsiz", "5,6"),
        ("JPIP-rsiz", "7,8"),
        ("JPIP-roff", "9,1"),
        ("JPIP-comps", "0-2,5-"),
        ("JPIP-stream", "0"),
        ("JPIP-roi", "roi=no-roi"),
        ("JPIP-layers", "2"),
        ("JPIP-metareq", "[xml_:30/g]R0D1"),
        ("JPIP-len", "77"),
        ("JPIP-quality", "100"),
        ("JPIP-type", "jpt-stream"),
        ("JPIP-mset", "0"),
        ("JPIP-cap", "cc.jpx_"),
        ("JPIP-pref", "fullwindow/r"),
        ("JPIP-align", "no"),
        ("JPIP-handled", "fsiz,cnew=http,new-thing=x"),
    ];
    let reply = Reply::parse(all, 9).unwrap();
    let written = reply.headers().unwrap();
    let pairs: Vec<(&str, &str)> = written.iter().map(|(a, b)| (&**a, &**b)).collect();
    assert_eq!(pairs, all);
    let channel = reply.cnew.unwrap();
    assert_eq!(channel.cid, "q;7");
    assert_eq!(channel.parameters[1], ("path".into(), "/a/b.cgi".into()));
}

#[test]
fn a_client_takes_names_in_any_case_and_both_kinds_of_window() {
    let reply = Reply::parse(
        [
            ("Content-Type", "image/jpp-stream"),
            ("jpip-FVSIZ", " 30,20\t"),
            ("JPIP-rvsiz", "3,2"),
            ("JPIP-rvoff", "1,0"),
            ("JPIP-context", "anything"),
            ("JPIP-new", "anything"),
            ("JPIP-", "x"),
        ],
        9,
    )
    .unwrap();
    assert_eq!(
        (reply.fsiz, reply.rsiz, reply.roff),
        (Some([30, 20]), Some([3, 2]), Some([1, 0]))
    );
    for (name, value) in [
        ("JPIP-fvsiz", "1,2,3"),
        ("JPIP-fsiz", "1"),
        ("JPIP-qid", "-1"),
        ("JPIP-quality", "-2"),
        ("JPIP-quality", "101"),
        ("JPIP-tid", ""),
        ("JPIP-cnew", "transport=http,cid=a"),
        ("JPIP-cnew", "cid="),
        ("JPIP-cnew", "cid=a,host=x y"),
        ("JPIP-cnew", "cid=a,host="),
        ("JPIP-align", "maybe"),
        ("JPIP-handled", "a=b=c"),
        ("JPIP-comps", "0,1,2,3,4,5,6,7,8,9"),
    ] {
        assert!(Reply::parse([(name, value)], 9).is_err(), "{name}: {value}");
    }
    let twice = [("JPIP-fsiz", "1,1"), ("JPIP-fvsiz", "1,1")];
    assert_eq!(
        Reply::parse(twice, 9).unwrap_err().field,
        Some(Field::FrameSize)
    );
}

#[test]
fn no_header_can_hold_a_line_break() {
    let mut reply = Reply::default();
    reply.tid = Some("a\r\nX: y".into());
    assert!(reply.headers().is_err());
    let mut reply = Reply::default();
    reply.cnew = Some(NewChannel {
        cid: "a".into(),
        parameters: vec![("path".into(), "/\r\nX".into())],
    });
    assert!(reply.headers().is_err());
    let mut reply = Reply::default();
    reply.image_type = Some(ImageType::Other("a/b\r\nX: y".into()));
    assert!(reply.headers().is_err());
}
