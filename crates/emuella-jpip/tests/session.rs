mod support;
use emuella_jpip::*;
use support::{Toy, key, query};

const LIMITS: SessionLimits = SessionLimits {
    sessions: 2,
    channels: 3,
    waiting: 4,
    bins: 100,
    capabilities: 4,
    idle: 100,
    lifetime: 1000,
};
const JPP: StreamKind = StreamKind::Jpp;
struct Server {
    sessions: Sessions,
    now: u64,
}
impl Server {
    fn new() -> Self {
        Self {
            sessions: Sessions::new(LIMITS),
            now: 0,
        }
    }
    fn arrive(&mut self, text: &str, offer: Option<&str>) -> Result<Arrival, SessionError> {
        self.sessions
            .arrive(&query(text), "map-1", JPP, offer, self.now)
    }
    fn queued(&mut self, text: &str) -> Ticket {
        match self.arrive(text, None) {
            Ok(Arrival::Queued {
                ticket,
                new_channel: false,
            }) => ticket,
            other => panic!("{text}: {other:?}"),
        }
    }
    /// Open a channel and answer the request that does.
    fn open(&mut self, text: &str, cid: &str) {
        let Ok(Arrival::Queued {
            ticket,
            new_channel: true,
        }) = self.arrive(text, Some(cid))
        else {
            panic!("{text}")
        };
        assert_eq!(self.turn(&ticket, text), Ok(Turn::Start));
        self.sessions.finish(&ticket, self.now);
    }
    fn turn(&mut self, ticket: &Ticket, text: &str) -> Result<Turn, SessionError> {
        // To ask first, however often, is to have the same answer, unless it is
        // that the request itself cannot be served.
        let due = self.sessions.due(ticket, self.now);
        assert_eq!(self.sessions.due(ticket, self.now), due);
        let turn = self.sessions.turn(ticket, &query(text), &Toy, self.now);
        if turn.is_ok() || turn == Err(SessionError::Channel) {
            assert_eq!(due, turn);
        }
        turn
    }
    fn holds(&mut self, ticket: &Ticket, class: u64, id: u64) -> bool {
        let model = self.sessions.model(ticket).unwrap();
        model.prefix(key(class, id), &Toy).is_none()
    }
}

#[test]
fn a_request_without_a_channel_stands_alone() {
    let mut server = Server::new();
    assert_eq!(server.arrive("fsiz=9,9", None), Ok(Arrival::Alone));
    // A name on offer is of no use to a request that wants none, or that
    // speaks of its cache as only a request on its own can.
    assert_eq!(server.arrive("fsiz=9,9", Some("a")), Ok(Arrival::Alone));
    for text in ["cnew=http&need=P1", "cnew=http&model=P*"] {
        assert_eq!(server.arrive(text, Some("a")), Ok(Arrival::Alone));
    }
    assert_eq!(server.arrive("cnew=http", None), Ok(Arrival::Alone));
    assert!(server.sessions.is_empty());
    assert_eq!(server.arrive("cid=a", None), Err(SessionError::Channel));
    assert_eq!(SessionError::Channel.status().code(), 503);
}

#[test]
fn numbered_requests_have_their_turn_in_order() {
    let mut server = Server::new();
    server.open("cnew=http&qid=5", "a");
    let eight = server.queued("cid=a&qid=8&wait=yes");
    let six = server.queued("cid=a&qid=6&wait=yes");
    assert_eq!(server.turn(&eight, "cid=a&qid=8"), Ok(Turn::Wait));
    assert_eq!(server.turn(&six, "cid=a&qid=6"), Ok(Turn::Start));
    // One without a number does not wait for 7, but does for 6.
    let plain = server.queued("cid=a&wait=yes");
    assert_eq!(server.turn(&plain, "cid=a"), Ok(Turn::Wait));
    server.sessions.finish(&six, 0);
    assert_eq!(server.turn(&eight, "cid=a&qid=8"), Ok(Turn::Wait));
    assert_eq!(server.turn(&plain, "cid=a"), Ok(Turn::Start));
    server.sessions.finish(&plain, 0);
    let seven = server.queued("cid=a&qid=7");
    assert_eq!(server.turn(&seven, "cid=a&qid=7"), Ok(Turn::Start));
    server.sessions.finish(&seven, 0);
    assert_eq!(server.turn(&eight, "cid=a&qid=8"), Ok(Turn::Start));
    // A number that is past, in the queue, or has just had its turn.
    for text in ["cid=a&qid=5", "cid=a&qid=8"] {
        assert_eq!(server.arrive(text, None), Err(SessionError::RequestId));
    }
    server.queued("cid=a&qid=11");
    assert_eq!(
        server.arrive("cid=a&qid=11", None),
        Err(SessionError::RequestId)
    );
}

#[test]
fn numbers_after_an_unnumbered_start_begin_at_one_or_two() {
    for first in [1, 2] {
        let mut server = Server::new();
        server.open("cnew=http", "a");
        for qid in first..5 {
            let text = format!("cid=a&qid={qid}");
            let ticket = server.queued(&text);
            assert_eq!(server.turn(&ticket, &text), Ok(Turn::Start));
            server.sessions.finish(&ticket, 0);
        }
        assert_eq!(
            server.arrive("cid=a&qid=1", None),
            Err(SessionError::RequestId)
        );
    }
    // The largest number there is has nothing after it.
    let mut server = Server::new();
    server.open("cnew=http&qid=18446744073709551615", "a");
    assert_eq!(
        server.arrive("cid=a&qid=18446744073709551615", None),
        Err(SessionError::RequestId)
    );
    server.queued("cid=a&qid=0");
}

/// A request that is given up when its turn is there, but not taken, has said
/// nothing about the client's cache, and only its number is spent.
#[test]
fn a_turn_that_is_not_taken_changes_nothing() {
    let mut server = Server::new();
    server.open("cnew=http&qid=1&model=P1", "a");
    let gone = server.queued("cid=a&qid=2&model=-P1&cclose=*");
    assert_eq!(server.sessions.due(&gone, 0), Ok(Turn::Start));
    server.sessions.finish(&gone, 0);
    let next = server.queued("cid=a&qid=3");
    assert_eq!(server.turn(&next, "cid=a&qid=3"), Ok(Turn::Start));
    assert!(server.holds(&next, 0, 1));
}

#[test]
fn a_later_request_takes_over_unless_it_waits() {
    let mut server = Server::new();
    server.open("cnew=http&qid=1", "a");
    let two = server.queued("cid=a&qid=2");
    assert_eq!(server.turn(&two, "cid=a&qid=2"), Ok(Turn::Start));
    assert_eq!(server.sessions.interruption(&two, 0), None);
    let four = server.queued("cid=a&qid=4");
    assert_eq!(server.sessions.interruption(&two, 0), None);
    let three = server.queued("cid=a&qid=3&wait=yes");
    assert_eq!(server.sessions.interruption(&two, 0), None);
    server.sessions.finish(&two, 0);
    // The one that waited is itself overtaken, and what it said still counts.
    let told = "cid=a&qid=3&wait=yes&model=P7&pref=fullwindow";
    assert_eq!(server.turn(&three, told), Ok(Turn::Superseded));
    assert_eq!(server.turn(&four, "cid=a&qid=4"), Ok(Turn::Start));
    assert!(server.holds(&four, 0, 7));
    let profile = server.sessions.profile("a").unwrap();
    assert_eq!(profile.window_handling(), WindowHandling::Full);
    server.queued("cid=a&twait=900");
    assert_eq!(
        server.sessions.interruption(&four, 0),
        Some(EndReason::WindowChange)
    );
}

#[test]
fn a_refused_or_abandoned_request_still_takes_its_number() {
    let mut server = Server::new();
    server.open("cnew=http&qid=1", "a");
    let four = server.queued("cid=a&qid=4");
    server.sessions.refuse("a", Some(2), 0);
    let three = server.queued("cid=a&qid=3");
    // Its client has gone before its turn.
    server.sessions.finish(&three, 0);
    assert_eq!(
        server.turn(&three, "cid=a&qid=3"),
        Err(SessionError::Channel)
    );
    assert_eq!(server.turn(&four, "cid=a&qid=4"), Ok(Turn::Start));
    // Refused while another runs, and not a reason to stop that one.
    server.sessions.refuse("a", Some(5), 0);
    assert_eq!(server.sessions.interruption(&four, 0), None);
    server.sessions.finish(&four, 0);
    // One that cannot be remembered leaves the number used and nothing said.
    let text = "cid=a&qid=6&cap=vc.a,vc.b,vc.c,vc.d,vc.e&model=P7";
    let six = server.queued(text);
    assert_eq!(server.turn(&six, text), Err(SessionError::Capabilities));
    let seven = server.queued("cid=a&qid=7");
    assert_eq!(server.turn(&seven, "cid=a&qid=7"), Ok(Turn::Start));
    assert!(!server.holds(&seven, 0, 7));
    // No such channel, no number, or one that is past.
    server.sessions.refuse("b", Some(8), 0);
    server.sessions.refuse("a", None, 0);
    server.sessions.refuse("a", Some(1), 0);
}

#[test]
fn channels_share_a_model_for_each_target() {
    let mut server = Server::new();
    server.open("cnew=http&pref=fullwindow&model=P1", "a");
    server.open("cid=a&cnew=http", "b");
    assert_eq!(server.sessions.len(), 1);
    // The new channel starts from what the client said on the old one.
    let profile = server.sessions.profile("b").unwrap();
    assert_eq!(profile.window_handling(), WindowHandling::Full);
    let text = "cid=b&model=P2,-P1&pref=progressive";
    let ticket = server.queued(text);
    assert_eq!(server.turn(&ticket, text), Ok(Turn::Start));
    assert!(server.holds(&ticket, 0, 2) && !server.holds(&ticket, 0, 1));
    let ticket = server.queued("cid=a");
    assert_eq!(server.turn(&ticket, "cid=a"), Ok(Turn::Start));
    assert!(server.holds(&ticket, 0, 2) && !server.holds(&ticket, 0, 1));
    let profile = server.sessions.profile("a").unwrap();
    assert_eq!(profile.window_handling(), WindowHandling::Full);

    // Another target needs a channel of its own, and has its own model.
    let mut other =
        |text: &str, tid, kind, offer| server.sessions.arrive(&query(text), tid, kind, offer, 0);
    let jpt = StreamKind::Jpt;
    assert_eq!(
        other("cid=a", "sea-2", JPP, None),
        Err(SessionError::Target)
    );
    let Ok(Arrival::Queued { ticket, .. }) = other("cid=a&cnew=http", "sea-2", jpt, Some("c"))
    else {
        panic!()
    };
    // One form of stream for a target.
    assert_eq!(other("cid=c", "sea-2", JPP, None), Err(SessionError::Type));
    assert_eq!(server.sessions.channel("c"), Some(("sea-2", jpt)));
    assert_eq!(server.turn(&ticket, "cid=a"), Ok(Turn::Start));
    assert!(!server.holds(&ticket, 0, 2));
    // What is said of a cache for another version of the target is of no use.
    server.sessions.finish(&ticket, 0);
    let text = "cid=c&tid=sea-1&model=T1";
    let query = query(text);
    let Ok(Arrival::Queued { ticket, .. }) = server.sessions.arrive(&query, "sea-2", jpt, None, 0)
    else {
        panic!()
    };
    assert_eq!(server.turn(&ticket, text), Ok(Turn::Start));
    assert!(!server.holds(&ticket, 4, 1));
}

#[test]
fn closing_waits_for_the_responses() {
    let mut server = Server::new();
    server.open("cnew=http", "a");
    server.open("cid=a&cnew=http", "b");
    server.open("cid=a&cnew=http", "c");
    server.open("cnew=http", "other");
    let running = server.queued("cid=b");
    assert_eq!(server.turn(&running, "cid=b"), Ok(Turn::Start));
    let waiting = server.queued("cid=b");
    // All must be of one session, and exist.
    for text in ["cid=a&cclose=b,other", "cclose=a,other"] {
        assert_eq!(server.arrive(text, None), Err(SessionError::Close));
    }
    assert_eq!(server.arrive("cclose=x", None), Err(SessionError::Channel));
    let text = "cid=a&cclose=b,a";
    let ticket = server.queued(text);
    assert_eq!(server.turn(&ticket, text), Ok(Turn::Start));
    assert!(server.sessions.channel("b").is_some());
    server.sessions.finish(&ticket, 0);
    assert_eq!(server.sessions.channel("a"), None);
    // The response on b goes on to its end, and nothing else does.
    assert_eq!(server.sessions.interruption(&running, 0), None);
    assert!(server.sessions.model(&running).is_some());
    assert_eq!(server.arrive("cid=b", None), Err(SessionError::Channel));
    assert_eq!(server.turn(&waiting, "cid=b"), Err(SessionError::Channel));
    server.sessions.finish(&running, 0);
    assert_eq!(server.sessions.channel("b"), None);
    assert!(server.sessions.channel("c").is_some());
    // The last channel takes the session with it.
    assert_eq!(server.arrive("cclose=c", None), Ok(Arrival::Alone));
    assert_eq!(server.sessions.len(), 1);
    let text = "cid=other&cclose=*";
    let ticket = server.queued(text);
    assert_eq!(server.turn(&ticket, text), Ok(Turn::Start));
    server.sessions.finish(&ticket, 0);
    assert!(server.sessions.is_empty());
}

#[test]
fn sessions_end_when_their_time_is_up() {
    let mut server = Server::new();
    server.open("cnew=http", "a");
    let ticket = server.queued("cid=a");
    assert_eq!(server.turn(&ticket, "cid=a"), Ok(Turn::Start));
    // Not idle while a response is under way.
    server.now = 500;
    assert_eq!(server.sessions.interruption(&ticket, 500), None);
    server.sessions.finish(&ticket, 500);
    server.sessions.expire(599);
    assert_eq!(server.sessions.len(), 1);
    server.sessions.expire(600);
    assert!(server.sessions.is_empty());
    assert_eq!(server.arrive("cid=a", None), Err(SessionError::Channel));

    // No response lasts longer than a session may.
    server.open("cnew=http", "a");
    let ticket = server.queued("cid=a");
    assert_eq!(server.turn(&ticket, "cid=a"), Ok(Turn::Start));
    assert_eq!(server.sessions.interruption(&ticket, 1499), None);
    assert_eq!(
        server.sessions.interruption(&ticket, 1500),
        Some(EndReason::SessionLimit)
    );
    assert!(server.sessions.model(&ticket).is_none());
    server.sessions.finish(&ticket, 1500);
    // A clock that goes back does no harm.
    server.sessions.expire(0);
}

#[test]
fn numbers_of_sessions_channels_and_requests_are_bounded() {
    let mut server = Server::new();
    server.open("cnew=http", "a");
    assert_eq!(
        server.arrive("cnew=http", Some("a")),
        Err(SessionError::NewChannel)
    );
    assert_eq!(
        server.arrive("cnew=http", Some("a b")),
        Err(SessionError::NewChannel)
    );
    server.open("cid=a&cnew=http", "a2");
    server.open("cid=a&cnew=http", "a3");
    assert_eq!(
        server
            .sessions
            .arrive(&query("cid=a&cnew=http"), "sea-2", JPP, Some("a4"), 0),
        Err(SessionError::Full)
    );
    server.open("cnew=http", "b");
    // Without room for its channel, a request is served without one.
    assert_eq!(server.arrive("cnew=http", Some("c")), Ok(Arrival::Alone));
    let Ok(Arrival::Queued {
        ticket,
        new_channel: false,
    }) = server.arrive("cid=a&cnew=http&qid=2", Some("a4"))
    else {
        panic!()
    };
    assert_eq!(ticket.channel(), "a");
    assert_eq!(SessionError::Full.status().code(), 503);
    for qid in 3..6 {
        server.queued(&format!("cid=a&qid={qid}"));
    }
    assert_eq!(server.arrive("cid=a&qid=9", None), Err(SessionError::Full));
    // A target that no channel is about is not kept.
    for at in 0..50 {
        let tid = format!("t{at}");
        let arrival = server
            .sessions
            .arrive(&query("cid=b&cnew=http"), &tid, JPP, Some("x"), 0);
        assert!(matches!(arrival, Ok(Arrival::Queued { .. })));
        server.sessions.close("x");
        assert_eq!(server.sessions.channel("x"), None);
    }
}

#[test]
fn numbers_that_come_out_of_order_all_have_their_turn() {
    for order in [[1, 2, 3], [2, 1, 3], [3, 2, 1], [2, 3, 1]] {
        let mut server = Server::new();
        let Ok(Arrival::Queued { ticket: open, .. }) = server.arrive("cnew=http", Some("a")) else {
            panic!()
        };
        assert_eq!(server.turn(&open, "cnew=http"), Ok(Turn::Start));
        let text = |qid| format!("cid=a&qid={qid}&wait=yes");
        let mut tickets = order.map(|qid| (qid, server.queued(&text(qid))));
        server.sessions.finish(&open, 0);
        tickets.sort_by_key(|(qid, _)| *qid);
        for (at, (qid, ticket)) in tickets.iter().enumerate() {
            for (later, ticket) in &tickets[at + 1..] {
                assert_eq!(server.turn(ticket, &text(*later)), Ok(Turn::Wait));
            }
            assert_eq!(server.turn(ticket, &text(*qid)), Ok(Turn::Start));
            server.sessions.finish(ticket, 0);
        }
    }
}

#[test]
fn a_number_refused_for_want_of_room_does_not_hold_up_the_rest() {
    let mut server = Server::new();
    server.open("cnew=http&qid=1", "a");
    let text = |qid| format!("cid=a&qid={qid}&wait=yes");
    let tickets = [2, 3, 4, 5].map(|qid| (qid, server.queued(&text(qid))));
    // 6 to 9 are one run, whatever their order, and 11 another.
    for qid in [6, 8, 11, 9, 7] {
        assert_eq!(server.arrive(&text(qid), None), Err(SessionError::Full));
        server.sessions.refuse("a", Some(qid), 0);
    }
    for (qid, ticket) in tickets {
        assert_eq!(server.turn(&ticket, &text(qid)), Ok(Turn::Start));
        server.sessions.finish(&ticket, 0);
    }
    for qid in [6, 9, 11] {
        assert_eq!(
            server.arrive(&text(qid), None),
            Err(SessionError::RequestId)
        );
    }
    for qid in [10, 12] {
        let ticket = server.queued(&text(qid));
        assert_eq!(server.turn(&ticket, &text(qid)), Ok(Turn::Start));
        server.sessions.finish(&ticket, 0);
    }
    // Four runs are remembered. A fifth closes the channel, and so does a
    // request given up in the queue.
    for given_up in [false, true] {
        let mut server = Server::new();
        server.open("cnew=http&qid=1", "a");
        for qid in [10, 20, 30, 40, 20] {
            server.sessions.refuse("a", Some(qid), 0);
        }
        assert!(server.sessions.channel("a").is_some());
        if given_up {
            let ticket = server.queued("cid=a&qid=50");
            server.sessions.finish(&ticket, 0);
        } else {
            server.sessions.refuse("a", Some(50), 0);
        }
        assert_eq!(server.arrive("cid=a", None), Err(SessionError::Channel));
    }
}

#[test]
fn an_error_makes_no_channel() {
    let mut server = Server::new();
    let text = "cnew=http&cap=vc.a,vc.b,vc.c,vc.d,vc.e";
    let Ok(Arrival::Queued { ticket, .. }) = server.arrive(text, Some("a")) else {
        panic!()
    };
    assert_eq!(server.turn(&ticket, text), Err(SessionError::Capabilities));
    assert!(server.sessions.is_empty());
}

/// Its client was never told the name, so nothing could use it.
#[test]
fn an_opening_request_given_up_in_the_queue_leaves_no_channel() {
    for text in ["cnew=http", "cnew=http&qid=7"] {
        let mut server = Server::new();
        let Ok(Arrival::Queued { ticket, .. }) = server.arrive(text, Some("a")) else {
            panic!("{text}")
        };
        server.sessions.finish(&ticket, 0);
        assert!(server.sessions.is_empty(), "{text}");
        // On a channel of a session, only the new one goes.
        server.open("cnew=http", "a");
        let more = ["cid=a&", text].concat();
        let Ok(Arrival::Queued { ticket, .. }) = server.arrive(&more, Some("b")) else {
            panic!("{more}")
        };
        server.sessions.finish(&ticket, 0);
        assert_eq!(server.sessions.channel("b"), None);
        server.queued("cid=a");
    }
}

/// Any order of calls keeps the bounds and lets each request end once.
#[test]
fn random_calls_keep_the_rules() {
    let mut numbers = support::Numbers(5);
    for _ in 0..200 {
        let mut server = Server::new();
        let mut open: Vec<(Ticket, String)> = vec![];
        for at in 0..120 {
            server.now += numbers.below(12);
            let cid = format!("c{}", numbers.below(8));
            let qid = numbers.below(9);
            let wait = ["", "&wait=yes"][numbers.below(2) as usize];
            let close = ["", "", "&cclose=*", "&cclose=c1,c2"][numbers.below(4) as usize];
            match numbers.below(6) {
                0 => {
                    let text = format!("cnew=http&qid={qid}");
                    let offer = format!("c{}", at % 8);
                    if let Ok(Arrival::Queued { ticket, .. }) = server.arrive(&text, Some(&offer)) {
                        open.push((ticket, text));
                    }
                }
                1 => server.sessions.refuse(&cid, Some(qid), server.now),
                2 | 3 => {
                    let text = format!("cid={cid}&qid={qid}{wait}{close}");
                    if let Ok(Arrival::Queued { ticket, .. }) = server.arrive(&text, None) {
                        open.push((ticket, text));
                    }
                }
                _ if !open.is_empty() => {
                    let pick = numbers.below(open.len() as u64) as usize;
                    let (ticket, text) = open[pick].clone();
                    match server.turn(&ticket, &text) {
                        Ok(Turn::Start) => {
                            assert!(server.sessions.model(&ticket).is_some());
                            if numbers.below(2) == 0 {
                                server.sessions.finish(&ticket, server.now);
                                assert!(server.sessions.model(&ticket).is_none());
                                open.remove(pick);
                            }
                        }
                        Ok(Turn::Wait) => {}
                        Ok(Turn::Superseded) | Err(_) => drop(open.remove(pick)),
                    }
                }
                _ => {}
            }
            assert!(server.sessions.len() <= LIMITS.sessions);
        }
        // Nothing waits for a number that has passed: with every gap refused,
        // each request that is left has its turn.
        for qid in 1..=9 {
            for at in 0..8 {
                let cid = format!("c{at}");
                server.sessions.refuse(&cid, Some(qid), server.now);
            }
        }
        for _ in 0..open.len() {
            open.retain(|(ticket, text)| match server.turn(ticket, text) {
                Ok(Turn::Wait) => true,
                _ => {
                    server.sessions.finish(ticket, server.now);
                    false
                }
            });
        }
        assert!(open.is_empty(), "{open:?}");
        server.sessions.expire(server.now + LIMITS.lifetime);
        assert!(server.sessions.is_empty());
    }
}
