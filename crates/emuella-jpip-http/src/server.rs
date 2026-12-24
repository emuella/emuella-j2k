//! Connections and the threads that look after them.

use crate::{
    answer::{Outlet, Shared, answer},
    catalogue::Catalogue,
    http,
    limits::{ServerLimits, ServerOptions},
};
use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    io::{self, ErrorKind, Read},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// A JPIP server that runs until it is stopped or dropped.
///
/// It has a thread of its own that accepts connections, and one for each
/// connection. It has no encryption and does not ask who a client is. To serve
/// others than the users of this machine, put a reverse proxy that does in front
/// of it.
pub struct Server {
    address: SocketAddr,
    control: Arc<Control>,
    thread: Option<JoinHandle<()>>,
    handle: wake::Handle,
}

impl Server {
    /// Listen for clients that want images of `catalogue`.
    ///
    /// # Errors
    /// Those of the system, when it does not give the address or a thread.
    pub fn start(catalogue: Catalogue, options: ServerOptions) -> io::Result<Self> {
        let listener = TcpListener::bind(options.address)?;
        let address = listener.local_addr()?;
        let handle = wake::of(&listener)?;
        let control = Arc::new(Control::default());
        let ours = Arc::clone(&control);
        let thread = thread::Builder::new()
            .name("jpip-server".into())
            .spawn(move || run(&listener, &catalogue, options, &ours))?;
        Ok(Self {
            address,
            control,
            thread: Some(thread),
            handle,
        })
    }

    /// Where the server listens, with the port that it has.
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Stop, as dropping the server does.
    ///
    /// No more connections and requests are accepted. Responses under way have
    /// [`ServerLimits::stop_time`] to end, and are cut off then. They end sooner
    /// where they need the packets of a tile that are not at hand. All threads
    /// and connections are gone when this returns. It waits longer for a thread
    /// that is in the middle of finding the packets of a tile. If the address has
    /// left this machine, some systems do not let the server stop its thread that
    /// accepts connections. It then ends the others and leaves that one.
    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.control.stopping.store(true, Ordering::SeqCst);
        wake::wake(&self.handle);
        // Where that does not wake the thread that accepts connections, it wakes
        // up for one.
        let mut address = self.address;
        if address.ip().is_unspecified() {
            address.set_ip(match address.ip() {
                IpAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                IpAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
            });
        }
        let deadline = Instant::now() + WAKING;
        while !self.control.closed.load(Ordering::SeqCst) && !thread.is_finished() {
            if Instant::now() >= deadline {
                self.control.shut(Shutdown::Both);
                return;
            }
            thread::sleep(Duration::from_millis(1));
            let _ = TcpStream::connect_timeout(&address, Duration::from_millis(100));
        }
        // A panic has been reported where it happened.
        let _ = thread.join();
    }
}

/// How long to go on waking the thread that accepts connections.
const WAKING: Duration = Duration::from_secs(5);

/// A second handle of the socket that listens. Shutting that down ends the wait
/// for a connection on Linux, whatever became of the address. Other systems may
/// not let a socket that listens be shut down.
#[cfg(unix)]
mod wake {
    use std::{
        io,
        net::{Shutdown, TcpListener, TcpStream},
        os::fd::OwnedFd,
    };

    pub type Handle = TcpStream;

    pub fn of(listener: &TcpListener) -> io::Result<Handle> {
        Ok(OwnedFd::from(listener.try_clone()?).into())
    }

    pub fn wake(handle: &Handle) {
        let _ = handle.shutdown(Shutdown::Both);
    }
}

#[cfg(not(unix))]
mod wake {
    use std::{io, net::TcpListener};

    pub struct Handle;

    pub fn of(_: &TcpListener) -> io::Result<Handle> {
        Ok(Handle)
    }

    pub fn wake(_: &Handle) {}
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Server")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// How many connections that were turned away are open at once.
const TURNED_AWAY: usize = 8;

#[derive(Default)]
struct Control {
    stopping: AtomicBool,
    /// No more connections are accepted.
    closed: AtomicBool,
    connections: Mutex<BTreeMap<u64, Arc<TcpStream>>>,
    /// The last connections that were turned away, none of which is read.
    turned_away: Mutex<VecDeque<Arc<TcpStream>>>,
    /// A connection has ended.
    ended: Condvar,
}

impl Control {
    fn connections(&self) -> MutexGuard<'_, BTreeMap<u64, Arc<TcpStream>>> {
        self.connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn shut(&self, how: Shutdown) {
        for stream in self.connections().values() {
            let _ = stream.shutdown(how);
        }
        self.turned_away().clear();
    }

    fn turned_away(&self) -> MutexGuard<'_, VecDeque<Arc<TcpStream>>> {
        self.turned_away
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// There are too many connections. The thread that accepts them must not wait
    /// for this one. If it were closed now, the request of the client would come
    /// back as an error, and some systems then drop an answer that the client has
    /// not read yet. So it stays open until others have taken its place.
    fn turn_away(&self, stream: Arc<TcpStream>) {
        let out = Outlet {
            stream: &stream,
            // A new connection has room for this, so there is no wait. A busy
            // machine may need some time to get this far.
            write_time: Duration::from_secs(1),
            old: false,
            close: true,
        };
        if out.empty(503, &[]).is_err() || stream.shutdown(Shutdown::Write).is_err() {
            return;
        }
        let mut turned_away = self.turned_away();
        if turned_away.len() >= TURNED_AWAY {
            turned_away.pop_front();
        }
        turned_away.push_back(stream);
    }

    /// Wait until all connections have ended, or for `time`.
    fn wait(&self, time: Duration) {
        let open = |connections: &mut BTreeMap<_, _>| !connections.is_empty();
        let waited = self
            .ended
            .wait_timeout_while(self.connections(), time, open);
        drop(waited);
    }
}

fn run(listener: &TcpListener, catalogue: &Catalogue, options: ServerOptions, control: &Control) {
    let ServerOptions { hosts, limits, .. } = options;
    // The catalogue has seen that this works.
    let Ok(tiles) = catalogue
        .targets
        .iter()
        .map(|target| target.index.tiles())
        .collect()
    else {
        return;
    };
    let shared = Shared::new(catalogue, tiles, limits, hosts, &control.stopping);
    thread::scope(|scope| {
        let mut number = 0;
        for stream in listener.incoming() {
            if shared.is_stopping() {
                break;
            }
            let Ok(stream) = stream else {
                // There may be no room for another connection at the moment.
                thread::sleep(Duration::from_millis(50));
                continue;
            };
            let stream = Arc::new(stream);
            number += 1;
            let mut connections = control.connections();
            if connections.len() >= limits.connections {
                drop(connections);
                control.turn_away(stream);
                continue;
            }
            connections.insert(number, Arc::clone(&stream));
            drop(connections);
            let open = Open {
                control,
                number,
                stream,
            };
            // Without a thread the connection is closed.
            let _ = thread::Builder::new()
                .name("jpip-connection".into())
                .spawn_scoped(scope, {
                    let shared = &shared;
                    move || look_after(shared, &open.stream)
                });
        }
        control.closed.store(true, Ordering::SeqCst);
        // Those that wait for a request see the end of their connection.
        control.shut(Shutdown::Read);
        shared.stop_waiting();
        control.wait(limits.stop_time);
        control.shut(Shutdown::Both);
    });
}

/// One connection, for as long as it is in the list.
struct Open<'a> {
    control: &'a Control,
    number: u64,
    stream: Arc<TcpStream>,
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
        self.control.connections().remove(&self.number);
        self.control.ended.notify_all();
    }
}

/// Why nothing more is read.
enum End {
    /// There is nobody to answer.
    Gone,
    /// The client is too slow.
    Late,
}

/// Windows does not wake a thread that waits to read or write when another one
/// shuts the connection. There a thread that reads looks for itself this often. One
/// that writes does so ten times as often, since it has to find out for itself when
/// there is room too.
pub(crate) const LOOK: Duration = Duration::from_millis(50);

/// Read what there is, until `deadline`.
fn read_more(stream: &TcpStream, buffer: &mut Vec<u8>, deadline: Instant) -> Result<(), End> {
    let mut bytes = [0; 4096];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(End::Late);
        }
        let wait = if cfg!(windows) { left.min(LOOK) } else { left };
        stream.set_read_timeout(Some(wait)).map_err(|_| End::Gone)?;
        let read = if cfg!(windows) {
            // A read there that ends with its time may lose what comes just then.
            // This takes nothing, and the read after it does not wait.
            stream.peek(&mut [0])
        } else {
            Ok(1)
        };
        match read.and_then(|_| (&mut &*stream).read(&mut bytes)) {
            Ok(0) => return Err(End::Gone),
            Ok(count) => {
                buffer.extend_from_slice(&bytes[..count]);
                return Ok(());
            }
            Err(error) => match error.kind() {
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted => {}
                _ => return Err(End::Gone),
            },
        }
    }
}

/// Answer the requests of one connection in their order.
fn look_after(shared: &Shared<'_>, stream: &TcpStream) {
    let limits = &shared.limits;
    let _ = stream.set_nodelay(true);
    let mut buffer = Vec::new();
    for number in 1..=limits.requests {
        let mut out = Outlet {
            stream,
            write_time: limits.write_time,
            old: false,
            close: true,
        };
        let request = match read_request(shared, &mut buffer, &out) {
            Ok(request) => request,
            Err(None) => return,
            Err(Some(status)) => {
                if out.empty(status, &[]).is_ok() {
                    let_go(stream);
                }
                return;
            }
        };
        let Request { head, body, ends } = request;
        out.old = head.old;
        out.close = head.close || number == limits.requests || shared.is_stopping();
        let answered = answer(shared, &head, body.as_deref().unwrap_or(&head.query), &out);
        if answered.is_err() {
            return;
        }
        if out.close {
            let_go(stream);
            return;
        }
        buffer.drain(..ends);
    }
}

struct Request {
    head: http::Head,
    body: Option<String>,
    /// Where the next one starts.
    ends: usize,
}

/// The next request, of which `buffer` may hold a part, and more after it. An
/// error is the status to answer with, or none when there is nobody to answer.
fn read_request(
    shared: &Shared<'_>,
    buffer: &mut Vec<u8>,
    out: &Outlet<'_>,
) -> Result<Request, Option<u16>> {
    let limits: &ServerLimits = &shared.limits;
    let late = |end| match end {
        End::Gone => None,
        End::Late => Some(408),
    };
    if buffer.is_empty() {
        let idle = Instant::now() + limits.idle_time;
        read_more(out.stream, buffer, idle).map_err(|_| None)?;
    }
    let deadline = Instant::now() + limits.request_time;
    let mut looked = 0;
    let ends = loop {
        // An empty line before a request is passed over (RFC 9112 2.2).
        if looked == 0 && buffer.starts_with(b"\r\n") {
            buffer.drain(..2);
        }
        let found = http::head_end(buffer, looked);
        if found.unwrap_or(buffer.len()) > limits.head_bytes {
            let line = buffer.windows(2).position(|two| two == b"\r\n");
            let long = line.is_none_or(|at| at > limits.head_bytes);
            return Err(Some(if long { 414 } else { 431 }));
        }
        if let Some(end) = found {
            break end;
        }
        looked = if buffer.len() < 2 { 0 } else { buffer.len() };
        read_more(out.stream, buffer, deadline).map_err(late)?;
    };
    let head = http::parse(&buffer[..ends], limits.headers, &shared.hosts).map_err(Some)?;
    let Some(length) = head.body else {
        return Ok(Request {
            head,
            body: None,
            ends,
        });
    };
    if length > limits.body_bytes {
        return Err(Some(413));
    }
    let start = ends;
    let ends = start + length;
    if head.expects && buffer.len() < ends {
        out.write(b"HTTP/1.1 100 Continue\r\n\r\n")
            .map_err(|_| None)?;
    }
    while buffer.len() < ends {
        read_more(out.stream, buffer, deadline).map_err(late)?;
    }
    let body = std::str::from_utf8(&buffer[start..ends]).map_err(|_| Some(400))?;
    Ok(Request {
        body: Some(body.into()),
        head,
        ends,
    })
}

/// End a connection so that its last response arrives. If bytes of the client
/// were left unread, the system would take back what it has not received yet.
fn let_go(stream: &TcpStream) {
    const TIME: Duration = Duration::from_secs(1);
    const BYTES: usize = 64 << 10;
    let _ = stream.shutdown(Shutdown::Write);
    let deadline = Instant::now() + TIME;
    let mut rest = Vec::new();
    while rest.len() < BYTES && read_more(stream, &mut rest, deadline).is_ok() {}
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// As when the address has left the machine.
    #[test]
    fn a_server_stops_though_its_address_leads_nowhere() {
        let options = ServerOptions::default();
        let mut server = Server::start(Catalogue::new(), options).unwrap();
        let address = server.address;
        let mut open = TcpStream::connect(address).unwrap();
        // Nobody listens there.
        server.address.set_port(1);
        let start = Instant::now();
        server.stop();
        assert!(start.elapsed() < WAKING);
        assert!(!matches!(open.read(&mut [0]), Ok(1)));
        assert!(TcpStream::connect(address).is_err());
    }
}
