//! A server on the loopback interface, and as much of a client as the tests
//! need.
#![allow(dead_code)]

use emuella_j2k::{
    CodestreamSource, DataBin, DataBinForm, DataBinRebuild, DataBinRebuildLimits, FileColor,
    FileFormat, FileWriteOptions, GeneralEncodeComponent, GeneralEncodeControl, GeneralEncodeImage,
    GeneralEncodeLayers, GeneralEncodeMarkers, GeneralEncodeOptions, GeneralEncodeTileParts,
    HeldDataBin, RebuiltImage, SourceError, SourceErrorKind, encode_general_file, rebuild_file,
};
use emuella_jpip::{BinKey, Cache, CacheLimits, Decoder, EndReason, Event, StreamKind};
use emuella_jpip_http::{Catalogue, Server, ServerLimits, ServerOptions};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::TcpStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub const WIDTH: u32 = 75;
pub const HEIGHT: u32 = 52;
/// The name of the file in the catalogue, and its identifier.
pub const NAME: &str = "maps/harbour";
pub const ID: &str = "harbour.v7";
pub const WHOLE: &str = "fsiz=75,52";

/// Three components in four tiles, with three layers and three resolutions.
pub fn file() -> Vec<u8> {
    let planes = [3_u32, 5, 11].map(|step| {
        (0..HEIGHT)
            .flat_map(|y| (0..WIDTH).map(move |x| (x * step + y * y / 7 + (x ^ y)) as u8))
            .collect::<Vec<_>>()
    });
    let components = planes
        .each_ref()
        .map(|plane| GeneralEncodeComponent::new(8, false, plane, WIDTH as usize));
    encode_general_file(
        &GeneralEncodeImage::new(WIDTH, HEIGHT, &components),
        &GeneralEncodeOptions::default()
            .with_decomposition_levels(2)
            .with_code_block_exponents(3, 3)
            .with_precinct_exponents([(4, 4); 33])
            .with_component_transform(true)
            .with_tile_size(40, 30)
            .with_tile_parts(GeneralEncodeTileParts::ByResolution),
        &GeneralEncodeMarkers::default()
            .with_quality_layers(GeneralEncodeLayers::Passes(&[4, 11, 255])),
        &GeneralEncodeControl::default(),
        &FileWriteOptions::new(FileFormat::Jp2, FileColor::Srgb),
    )
    .unwrap()
}

/// Bytes in memory that can be made to fail, or to take their time.
#[derive(Clone)]
pub struct Shelf {
    pub bytes: Arc<Vec<u8>>,
    pub broken: Arc<AtomicBool>,
    pub slow: Arc<AtomicBool>,
}

impl Shelf {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes: Arc::new(bytes),
            broken: Arc::default(),
            slow: Arc::default(),
        }
    }
}

impl CodestreamSource for Shelf {
    fn len(&self) -> Result<u64, SourceError> {
        Ok(self.bytes.len() as u64)
    }
    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), SourceError> {
        if self.slow.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let start = offset as usize;
        let bytes = self.bytes.get(start..start + destination.len());
        match bytes.filter(|_| !self.broken.load(Ordering::SeqCst)) {
            Some(bytes) => destination.copy_from_slice(bytes),
            None => {
                let (kind, length) = (SourceErrorKind::Io, destination.len() as u64);
                return Err(SourceError::new(kind, offset, length, 0, "broken"));
            }
        }
        Ok(())
    }
}

/// Serve [`file`] with the default limits as `change` has them.
pub fn serve(change: impl FnOnce(&mut ServerLimits)) -> Server {
    serve_shelf(Shelf::new(file()), change)
}

pub fn serve_shelf(shelf: Shelf, change: impl FnOnce(&mut ServerLimits)) -> Server {
    let mut catalogue = Catalogue::new();
    catalogue.add(NAME, ID, shelf).unwrap();
    let mut options = ServerOptions::default();
    change(&mut options.limits);
    let server = Server::start(catalogue, options).unwrap();
    assert!(server.address().ip().is_loopback());
    server
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    /// By name in lower case.
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    /// The messages, as bins with their ranges, and the reason at the end.
    pub fn messages(&self, kind: StreamKind) -> (Vec<(BinKey, u64, usize)>, EndReason) {
        let (mut messages, mut end) = (Vec::new(), None);
        let mut decoder = Decoder::for_stream(kind, 1 << 20);
        decoder
            .push(&self.body, |event| {
                match event {
                    Event::Data(data) => messages.push((data.key, data.offset, data.bytes.len())),
                    Event::End { reason, .. } => end = Some(EndReason::from_code(reason)),
                }
                Ok(())
            })
            .unwrap();
        decoder.finish().unwrap();
        (messages, end.unwrap())
    }
}

/// One connection.
pub struct Client {
    pub stream: TcpStream,
    /// What has come and was not read yet.
    pub rest: Vec<u8>,
}

impl Client {
    pub fn new(server: &Server) -> Self {
        let stream = TcpStream::connect(server.address()).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        Self {
            stream,
            rest: Vec::new(),
        }
    }

    pub fn send(&mut self, bytes: impl AsRef<[u8]>) {
        self.stream.write_all(bytes.as_ref()).unwrap();
    }

    /// Ask for the file with these fields, and do not wait.
    pub fn ask(&mut self, fields: &str) {
        self.send(format!(
            "GET /{NAME}?{fields} HTTP/1.1\r\nHost: localhost\r\n\r\n"
        ));
    }

    pub fn get(&mut self, fields: &str) -> Response {
        self.ask(fields);
        self.read()
    }

    fn fill(&mut self) -> bool {
        let mut bytes = [0; 4096];
        let count = self.stream.read(&mut bytes).unwrap();
        self.rest.extend_from_slice(&bytes[..count]);
        count > 0
    }

    /// Up to and with the next line break.
    fn line(&mut self) -> String {
        loop {
            if let Some(at) = self.rest.windows(2).position(|two| two == b"\r\n") {
                let line = self.rest.drain(..at + 2).collect();
                return String::from_utf8(line).unwrap().trim_end().into();
            }
            assert!(self.fill(), "the server has gone: {:?}", self.rest);
        }
    }

    fn take(&mut self, count: usize) -> Vec<u8> {
        while self.rest.len() < count {
            assert!(self.fill(), "the server has gone");
        }
        self.rest.drain(..count).collect()
    }

    pub fn read(&mut self) -> Response {
        let line = self.line();
        let status = line.strip_prefix("HTTP/1.1 ").unwrap()[..3]
            .parse()
            .unwrap();
        let mut headers = BTreeMap::new();
        loop {
            let line = self.line();
            let Some((name, value)) = line.split_once(": ") else {
                assert_eq!(line, "");
                break;
            };
            let earlier = headers.insert(name.to_ascii_lowercase(), value.to_string());
            assert_eq!(earlier, None, "{name}");
        }
        let mut body = Vec::new();
        if let Some(length) = headers.get("content-length") {
            body = self.take(length.parse().unwrap());
        } else if headers.contains_key("transfer-encoding") {
            loop {
                let size = usize::from_str_radix(&self.line(), 16).unwrap();
                body.extend(self.take(size));
                assert_eq!(self.take(2), b"\r\n");
                if size == 0 {
                    break;
                }
            }
        } else {
            while self.fill() {}
            body = std::mem::take(&mut self.rest);
        }
        assert!(headers.contains_key("date"));
        assert_eq!(headers["cache-control"], "no-cache");
        Response {
            status,
            headers,
            body,
        }
    }

    /// Whether the server ends the connection without another byte.
    pub fn is_over(&mut self) -> bool {
        self.rest.is_empty() && !matches!(self.stream.read(&mut [0; 1]), Ok(1))
    }
}

pub fn empty_cache(kind: StreamKind) -> Cache {
    let limits = CacheLimits {
        bytes: 1 << 24,
        bins: 4096,
        ranges_per_bin: 16,
        max_bin_length: 1 << 24,
    };
    let mut cache = Cache::for_stream(kind, limits);
    cache.bind_identity(ID).unwrap();
    cache
}

/// Put the messages of a response in the cache.
pub fn take(cache: &mut Cache, kind: StreamKind, response: &Response) -> EndReason {
    assert_eq!(response.status, 200, "{:?}", response.headers);
    let mut end = None;
    Decoder::for_stream(kind, 1 << 20)
        .push(&response.body, |event| match event {
            Event::Data(message) => cache.insert(message),
            Event::End { reason, .. } => {
                end = Some(EndReason::from_code(reason));
                Ok(())
            }
        })
        .unwrap();
    end.unwrap()
}

pub fn key(bin: DataBin) -> BinKey {
    let (class, id) = match bin {
        DataBin::Precinct(precinct) => (0, precinct),
        DataBin::TileHeader(tile) => (2, tile.into()),
        DataBin::Tile(tile) => (4, tile.into()),
        DataBin::MainHeader => (6, 0),
        DataBin::Metadata(number) => (8, number),
        _ => unreachable!(),
    };
    BinKey { class, id }
}

pub fn rebuild(cache: &Cache, kind: StreamKind) -> RebuiltImage {
    let form = match kind {
        StreamKind::Jpp => DataBinForm::Precincts,
        StreamKind::Jpt => DataBinForm::Tiles,
    };
    let held = |bin| {
        let (bytes, complete) = cache.held(key(bin))?;
        Some(HeldDataBin::new(bytes, complete))
    };
    match rebuild_file(&held, form, &DataBinRebuildLimits::default()).unwrap() {
        DataBinRebuild::Rebuilt(image) => image,
        other => panic!("{other:?}"),
    }
}
