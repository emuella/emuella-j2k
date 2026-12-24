//! Many clients at once, most of which do harm, and what is left of the server
//! afterwards. `scripts/soak-jpip-server.sh` runs this for longer.
mod common;

use common::{NAME, Shelf, serve_shelf};
use emuella_j2k::{
    ComponentLayout, DataBinRebuild, GeneralEncodeComponent, GeneralEncodeControl,
    GeneralEncodeImage, GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions, Image,
    PartialDecodeOptions, Region, decode_partial, encode_general_with,
};
use emuella_jpip::{FrameSize, Query, Round, StreamKind};
use emuella_jpip_http::{Client, ClientError, ClientOptions, Server};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const SIDE: u32 = 384;
const TILE: u32 = 64;
const GOOD: usize = 6;

fn image() -> Vec<u8> {
    let mut noise = Noise(1);
    let samples: Vec<u8> = (0..SIDE * SIDE)
        .map(|at| ((at % SIDE / 5 + at / SIDE / 3) % 190 + noise.below(40)) as u8)
        .collect();
    let component = GeneralEncodeComponent::new(8, false, &samples, SIDE as usize);
    encode_general_with(
        &GeneralEncodeImage::new(SIDE, SIDE, std::slice::from_ref(&component)),
        &GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_code_block_exponents(4, 4)
            .with_precinct_exponents([(4, 4); 33])
            .with_tile_size(TILE, TILE),
        &GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&[5, 12, 255])),
        &GeneralEncodeControl::default(),
    )
    .unwrap()
}

struct Noise(u32);

impl Noise {
    fn below(&mut self, below: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) % below
    }
}

fn samples(bytes: &[u8], region: Region) -> Image {
    let options = PartialDecodeOptions::default()
        .with_target_layout(ComponentLayout::Planar)
        .with_region(Some(region));
    decode_partial(bytes, &options).unwrap()
}

/// What the clients that keep to the rules got in one part of the run.
#[derive(Default)]
struct Served {
    /// From the first request for a window to its picture.
    times: Vec<Duration>,
    /// Windows given up since the server had no room or time.
    refused: usize,
}

/// Fetch one window after another, and compare each with the image.
fn good(address: SocketAddr, image: &[u8], seed: usize, stop: &AtomicBool, all: &Mutex<Served>) {
    let mut noise = Noise(seed as u32 * 77 + 5);
    let form = [StreamKind::Jpp, StreamKind::Jpt][seed % 2];
    while !stop.load(Ordering::SeqCst) {
        let mut options = ClientOptions::default();
        options.form = form;
        options.limits.pause = Duration::from_millis(20);
        let mut client = Client::new(&format!("http://{address}/{NAME}"), options).unwrap();
        // More than one for each session.
        for _ in 0..3 {
            let [x, y] = [(); 2].map(|()| noise.below(SIDE - 100));
            let [width, height] = [(); 2].map(|()| 20 + noise.below(80));
            let mut wanted = Query::default();
            wanted.fsiz = Some(FrameSize {
                size: [SIDE.into(); 2],
                round: Round::Down,
            });
            wanted.roff = Some([x.into(), y.into()]);
            wanted.rsiz = Some([width.into(), height.into()]);
            let start = Instant::now();
            let done = loop {
                match client.fetch(&wanted) {
                    Ok(fetched) if fetched.is_complete() => break true,
                    Ok(_) => {}
                    // The server is full, or had no time.
                    Err(
                        ClientError::Status(408 | 503)
                        | ClientError::Io(_)
                        | ClientError::Stalled(_),
                    ) => {
                        break false;
                    }
                    Err(error) => panic!("{error}"),
                }
            };
            if !done {
                all.lock().unwrap().refused += 1;
                thread::sleep(Duration::from_millis(20));
                break;
            }
            all.lock().unwrap().times.push(start.elapsed());
            let DataBinRebuild::Rebuilt(picture) = client.picture().unwrap() else {
                panic!("a complete window without a picture");
            };
            let region = Region {
                x,
                y,
                width,
                height,
            };
            assert!(samples(&picture.bytes, region) == samples(image, region));
        }
        if noise.below(2) == 0 {
            client.close();
        }
    }
}

/// The ways to do harm.
#[derive(Clone, Copy, Debug)]
enum Harm {
    /// Bytes that are no request.
    Noise,
    /// A request that comes a byte at a time and never ends.
    Slow,
    /// Many requests, and no response is read.
    Deaf,
    /// Sessions that are opened and left.
    Opener,
    /// Connections that go in the middle of a response.
    Leaver,
    /// A connection without a request.
    Idle,
    /// Statements that make the server look at every bin many times.
    Heavy,
    /// Tiles that the server does not have at hand, one after another.
    Churner,
    /// Several connections that use one channel, with numbers left out.
    Crowd,
}

const EVERY: [Harm; 9] = [
    Harm::Noise,
    Harm::Slow,
    Harm::Deaf,
    Harm::Opener,
    Harm::Leaver,
    Harm::Idle,
    Harm::Heavy,
    Harm::Churner,
    Harm::Crowd,
];

fn ask(stream: &mut TcpStream, fields: &str) -> std::io::Result<()> {
    let length = fields.len();
    let head = format!("POST /{NAME} HTTP/1.1\r\nHost: localhost\r\nContent-Length: {length}");
    stream.write_all(format!("{head}\r\n\r\n{fields}").as_bytes())
}

/// Read until the last chunk of a response, and give what came.
fn answer(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let (mut all, mut bytes) = (Vec::new(), [0; 4096]);
    while !all.ends_with(b"\r\n0\r\n\r\n") && !all.ends_with(b"Content-Length: 0\r\n\r\n") {
        match stream.read(&mut bytes)? {
            0 => break,
            count => all.extend_from_slice(&bytes[..count]),
        }
    }
    Ok(all)
}

/// Do harm once, over a new connection. The server may end that at any time.
fn harm(
    kind: Harm,
    address: SocketAddr,
    noise: &mut Noise,
    stop: &AtomicBool,
) -> std::io::Result<()> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let whole = format!("fsiz={SIDE},{SIDE}");
    let going = || !stop.load(Ordering::SeqCst);
    match kind {
        Harm::Noise => {
            let bytes: Vec<u8> = (0..noise.below(3000))
                .map(|_| noise.below(256) as u8)
                .collect();
            stream.write_all(&bytes)?;
            answer(&mut stream)?;
        }
        Harm::Slow => {
            stream.write_all(format!("GET /{NAME}?").as_bytes())?;
            while going() {
                stream.write_all(b"a")?;
                thread::sleep(Duration::from_millis(10));
            }
        }
        Harm::Deaf => {
            for _ in 0..100 {
                ask(&mut stream, &whole)?;
            }
            while going() {
                thread::sleep(Duration::from_millis(50));
                stream.write_all(b"\r\n")?;
            }
        }
        Harm::Opener => {
            ask(&mut stream, "cnew=http")?;
            answer(&mut stream)?;
        }
        Harm::Leaver => {
            ask(&mut stream, &format!("{whole}&cnew=http"))?;
            stream.read_exact(&mut vec![0; 1 + noise.below(20_000) as usize])?;
        }
        Harm::Idle => {
            stream.read_exact(&mut [0])?;
        }
        Harm::Heavy => {
            let model = ["P*:0"; 64].join(",");
            ask(&mut stream, &format!("{whole}&model={model}"))?;
            answer(&mut stream)?;
        }
        Harm::Churner => {
            for tile in (0..(SIDE / TILE).pow(2)).cycle().take_while(|_| going()) {
                let [x, y] = [tile % (SIDE / TILE), tile / (SIDE / TILE)].map(|at| at * TILE);
                ask(&mut stream, &format!("{whole}&roff={x},{y}&rsiz=1,1"))?;
                if answer(&mut stream)?.is_empty() {
                    break;
                }
            }
        }
        Harm::Crowd => {
            ask(&mut stream, "cnew=http&qid=0")?;
            let opened = String::from_utf8_lossy(&answer(&mut stream)?).into_owned();
            let cid = opened.split("cid=").nth(1).unwrap_or("none");
            let cid = cid.split([',', '\r']).next().unwrap_or_default();
            let mut others = Vec::new();
            for number in [2, 1, 9, 9, 4] {
                let mut other = TcpStream::connect(address)?;
                ask(&mut other, &format!("{whole}&cid={cid}&qid={number}"))?;
                others.push(other);
            }
            ask(&mut stream, &format!("cclose={cid}"))?;
            answer(&mut stream)?;
        }
    }
    Ok(())
}

/// Serve clients that keep to the rules for `time`, next to those that do not.
fn run(server: &Server, image: &[u8], time: Duration, harmful: &[Harm]) -> Served {
    let (stop, all) = (AtomicBool::new(false), Mutex::new(Served::default()));
    let harms = AtomicUsize::new(0);
    thread::scope(|scope| {
        let (stop, all, harms, address) = (&stop, &all, &harms, server.address());
        for number in 0..GOOD {
            scope.spawn(move || good(address, image, number, stop, all));
        }
        for (number, &kind) in harmful.iter().enumerate() {
            scope.spawn(move || {
                let mut noise = Noise(number as u32);
                while !stop.load(Ordering::SeqCst) {
                    // A connection that ends, or none, is what they deserve.
                    let _ = harm(kind, address, &mut noise, stop);
                    harms.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(5));
                }
            });
        }
        thread::sleep(time);
        // A busy machine may need longer for the first window.
        let start = Instant::now();
        while all.lock().unwrap().times.is_empty() && start.elapsed() < Duration::from_secs(60) {
            thread::sleep(Duration::from_millis(10));
        }
        stop.store(true, Ordering::SeqCst);
    });
    let mut all = all.into_inner().unwrap();
    all.times.sort_unstable();
    let at = |part: usize| all.times.get(all.times.len() * part / 100);
    eprintln!(
        "{} harmful clients, {} attempts: {} windows, {} refused, median {:?}, 99th of 100 {:?}, \
         longest {:?}, {:?}",
        harmful.len(),
        harms.load(Ordering::SeqCst),
        all.times.len(),
        all.refused,
        at(50),
        at(99),
        all.times.last(),
        resources(),
    );
    all
}

/// The threads, open files and kilobytes of memory of this process, where the
/// system tells them.
fn resources() -> Option<[usize; 3]> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let value = |name: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(name))?;
        line.split_whitespace().next()?.parse().ok()
    };
    let files = std::fs::read_dir("/proc/self/fd").ok()?.count();
    Some([value("Threads:")?, files, value("VmRSS:")?])
}

#[test]
fn a_server_outlasts_its_clients() {
    let seconds = std::env::var("EMUELLA_SOAK_SECONDS").map_or(2.0, |text| text.parse().unwrap());
    let time = |part: f64| Duration::from_secs_f64(seconds * part);
    let image = image();
    let before = resources();
    let server = serve_shelf(Shelf::new(image.clone()), |limits| {
        limits.connections = 40;
        limits.idle_time = Duration::from_millis(700);
        limits.request_time = Duration::from_millis(400);
        limits.queue_time = Duration::from_millis(300);
        limits.write_time = Duration::from_millis(300);
        limits.response_time = Duration::from_secs(5);
        limits.sessions.sessions = 16;
        limits.sessions.idle = 500;
        // Room for a few of the tiles.
        limits.index_bytes = 32 << 10;
    });

    // The limits on time are so short that a busy machine may break one, which a
    // short run must not take for a fault.
    let served = |part: Served| {
        assert!(!part.times.is_empty());
        assert!(seconds < 60.0 || part.refused == 0);
    };
    served(run(&server, &image, time(0.15), &[]));
    served(run(&server, &image, time(0.15), &[Harm::Churner]));
    let every: Vec<Harm> = EVERY.into_iter().cycle().take(3 * EVERY.len()).collect();
    let rounds = (seconds / 60.0).ceil() as u32;
    let mut memory = Vec::new();
    for _ in 0..rounds {
        let part = run(&server, &image, time(0.7) / rounds, &every);
        assert!(!part.times.is_empty());
        memory.extend(resources().map(|[_, _, memory]| memory));
    }
    // It does not grow with time.
    if let Some((first, rest)) = memory.split_first() {
        assert!(
            rest.iter().all(|now| *now < first + (64 << 10)),
            "{memory:?}"
        );
    }

    // Everybody has gone, and the next client finds a server as it was.
    let start = Instant::now();
    loop {
        let after = run(&server, &image, Duration::from_millis(100), &[]);
        if after.refused == 0 && !after.times.is_empty() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60));
    }
    // Some are in the middle of something when it stops.
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let (address, stop) = (server.address(), &stop);
        for kind in EVERY {
            scope.spawn(move || harm(kind, address, &mut Noise(3), stop));
        }
        thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        server.stop();
        assert!(start.elapsed() < Duration::from_secs(5));
        stop.store(true, Ordering::SeqCst);
    });
    // The system may take a moment to clear away a thread that has ended.
    let left = || {
        before
            .zip(resources())
            .filter(|(before, after)| before[..2] != after[..2])
    };
    let start = Instant::now();
    while let Some(left) = left() {
        assert!(start.elapsed() < Duration::from_secs(5), "{left:?}");
        thread::sleep(Duration::from_millis(5));
    }
}
