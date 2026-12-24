//! What a server may spend on its clients.

use emuella_jpip::{QueryLimits, SessionLimits};
use std::{
    net::{Ipv4Addr, SocketAddr},
    time::Duration,
};

/// Where a server listens, whom it answers and what it may spend.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ServerOptions {
    /// Where to listen. The default is the local machine alone, on a port that
    /// the system chooses.
    pub address: SocketAddr,
    /// The names, without a port, under which clients may ask for the server.
    /// `localhost` and any numeric address are always allowed. A request for
    /// another name is refused, so that a page in a browser cannot reach the
    /// server through a name of its own that leads here.
    pub hosts: Vec<String>,
    pub limits: ServerLimits,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            address: (Ipv4Addr::LOCALHOST, 0).into(),
            hosts: Vec::new(),
            limits: ServerLimits::default(),
        }
    }
}

/// The most that clients can make a server hold and do.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ServerLimits {
    /// Connections that are served at once, each with a thread of its own. Up to
    /// eight more that were turned away stay open, so that their answer arrives.
    pub connections: usize,
    /// Requests on one connection.
    pub requests: usize,
    /// Bytes of a request line and its headers.
    pub head_bytes: usize,
    /// Headers of one request.
    pub headers: usize,
    /// Bytes of the body of a POST request.
    pub body_bytes: usize,
    /// From one request on a connection to the first byte of the next.
    pub idle_time: Duration,
    /// From the first byte of a request to its last.
    pub request_time: Duration,
    /// For a request to have its turn on its channel.
    pub queue_time: Duration,
    /// For the client to take in one part of a response.
    pub write_time: Duration,
    /// For a whole response, which then ends where it is.
    pub response_time: Duration,
    /// For responses under way to end when the server stops.
    pub stop_time: Duration,
    /// The query of a request, whether in its URL or its body.
    pub query: QueryLimits,
    /// Sessions, whose times are in milliseconds. The number of bins is for the
    /// model of a request without a session too.
    pub sessions: SessionLimits,
    /// The body of one JPIP message.
    pub message_bytes: u64,
    /// All messages of one response, with their headers.
    pub response_bytes: u64,
    /// Data-bins and layers of them that one response looks at, sent or already
    /// held. A window that has more must be asked for in smaller parts.
    pub response_steps: u64,
    /// Memory for the packets of tiles and the plans of windows, for all
    /// clients together, with a half for each. The tile with the most packets
    /// must fit in its half.
    pub index_bytes: usize,
    /// Tiles whose packets may be found at the same time. One can take many
    /// times the memory that it keeps.
    pub indexing: usize,
}

impl Default for ServerLimits {
    fn default() -> Self {
        Self {
            connections: 64,
            requests: 1000,
            head_bytes: 32 << 10,
            headers: 100,
            body_bytes: 64 << 10,
            idle_time: Duration::from_secs(60),
            request_time: Duration::from_secs(10),
            queue_time: Duration::from_secs(30),
            write_time: Duration::from_secs(20),
            response_time: Duration::from_secs(60),
            stop_time: Duration::from_secs(2),
            query: QueryLimits::default(),
            sessions: SessionLimits {
                sessions: 32,
                channels: 4,
                waiting: 8,
                bins: 1 << 14,
                capabilities: 64,
                idle: 5 * 60 * 1000,
                lifetime: 12 * 60 * 60 * 1000,
            },
            message_bytes: 64 << 10,
            response_bytes: 256 << 20,
            response_steps: 1 << 18,
            index_bytes: 256 << 20,
            indexing: 1,
        }
    }
}
