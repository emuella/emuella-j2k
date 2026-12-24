#![no_main]

use emuella_jpip::{
    Arrival, EndReason, Query, QueryLimits, SessionLimits, Sessions, StreamKind, Ticket, Turn,
};
use libfuzzer_sys::fuzz_target;
use std::sync::LazyLock;

#[path = "support/jpip.rs"]
mod jpip;
#[path = "support/jpip_query.rs"]
mod jpip_query;
use jpip::*;

static SERVED: LazyLock<Served<'static>> =
    LazyLock::new(|| Served::new(&SAMPLES[0]).expect("a sample"));

const LIMITS: SessionLimits = SessionLimits {
    sessions: 3,
    channels: 2,
    waiting: 3,
    bins: 16,
    capabilities: 4,
    idle: 50,
    lifetime: 400,
};

// Requests of many clients in any order: channels stay within their limits,
// one request of a channel runs at a time, and in the end every request that
// waits has its turn, is told that its channel is over, or waits for a number.
fuzz_target!(|data: &[u8]| {
    let mut input = Input(data);
    let served = &*SERVED;
    let mut sessions = Sessions::new(LIMITS);
    let mut waiting: Vec<(Ticket, Query)> = Vec::new();
    let mut running: Vec<Ticket> = Vec::new();
    let (mut now, mut names) = (0, 0);
    while !input.0.is_empty() {
        now += u64::from(input.byte() % 16);
        match input.byte() % 8 {
            0..=2 => {
                let text = jpip_query::text(&mut input);
                let Ok(query) = Query::parse(&text, &QueryLimits::default()) else {
                    continue;
                };
                names += 1;
                let offer = format!("k{names}");
                let tid = *input.one_of(&["a.1", "b.1"]);
                let arrival = sessions.arrive(&query, tid, StreamKind::Jpp, Some(&offer), now);
                match arrival {
                    Ok(Arrival::Queued {
                        ticket,
                        new_channel,
                    }) => {
                        assert_eq!(new_channel, ticket.channel() == offer);
                        assert!(sessions.channel(ticket.channel()).is_some());
                        waiting.push((ticket, query));
                    }
                    Ok(Arrival::Alone) => {}
                    Err(error) => {
                        assert!(error.status().code() >= 400);
                        if let Some(cid) = &query.cid {
                            sessions.refuse(cid, query.qid, now);
                        }
                    }
                }
            }
            3 | 4 if !waiting.is_empty() => {
                let at = usize::from(input.byte()) % waiting.len();
                let (ticket, query) = &waiting[at];
                let _ = sessions.due(ticket, now);
                match sessions.turn(ticket, query, served, now) {
                    Ok(Turn::Wait) => {}
                    Ok(Turn::Start) => {
                        let channel = ticket.channel();
                        assert!(running.iter().all(|other| other.channel() != channel));
                        let model = sessions.model(ticket).expect("a model of the session");
                        assert!(model.len() <= LIMITS.bins);
                        running.push(waiting.swap_remove(at).0);
                    }
                    Ok(Turn::Superseded) | Err(_) => {
                        waiting.swap_remove(at);
                    }
                }
            }
            5 | 6 if !running.is_empty() => {
                let at = usize::from(input.byte()) % running.len();
                let ticket = running.swap_remove(at);
                let _ = sessions.interruption(&ticket, now);
                sessions.finish(&ticket, now);
            }
            7 if !waiting.is_empty() => {
                let at = usize::from(input.byte()) % waiting.len();
                sessions.finish(&waiting.swap_remove(at).0, now);
            }
            _ => {}
        }
        // A channel may have closed while a request ran on it.
        running
            .retain(|ticket| sessions.interruption(ticket, now) != Some(EndReason::SessionLimit));
        assert!(sessions.len() <= LIMITS.sessions);
    }
    for ticket in running {
        sessions.finish(&ticket, now);
    }
    while !waiting.is_empty() {
        let before = waiting.len();
        waiting.retain(
            |(ticket, query)| match sessions.turn(ticket, query, served, now) {
                Ok(Turn::Wait) => true,
                Ok(Turn::Start) => {
                    sessions.finish(ticket, now);
                    false
                }
                Ok(Turn::Superseded) | Err(_) => false,
            },
        );
        if waiting.len() == before {
            // They wait for a number that has not come, until the server gives
            // them up.
            assert!(waiting.iter().all(|(_, query)| query.qid > Some(0)));
            let (ticket, _) = waiting.swap_remove(0);
            sessions.finish(&ticket, now);
        }
    }
    sessions.expire(now + LIMITS.lifetime);
    assert!(sessions.is_empty());
});
