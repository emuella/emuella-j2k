//! `serve`: offer image files to JPIP clients.

use crate::arguments::{Argument, Arguments, set};
use crate::{output, print_text, say, signals};
use emuella_j2k_core::{CodestreamSource, SourceError, SourceErrorKind};
use emuella_jpip_http::{Catalogue, CatalogueError, Server, ServerOptions};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, File, Metadata};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime};

pub(crate) const HELP: &str = "\
usage: emuella-j2k serve [options] PATH...

Offer images to JPIP clients over HTTP, until a signal comes or standard input
ends. A PATH is a raw codestream, a JP2 or JPH file, or a directory of them. Of
a directory, the files in it whose names end as those of JPEG 2000 files are
offered: not the hidden ones, the links or what is in other directories. A JPX or
Motion JPEG 2000 file is offered only when it is a JP2 file too, as that file.

Clients ask for an image by the name of its file, and can get nothing else. Only
programs on this machine can reach the server, unless --address says otherwise.
There is no encryption and no authentication.

Standard error tells the URL of each image, which files are left out and why, and
where the server listens.

options:
  --address IP             listen on this address, not 127.0.0.1
  --port N                 listen on this port, not on one that the system gives
  --host NAME              answer requests for this host name too; may be repeated
  --ignore-input           do not stop when standard input ends
  --max-connections N      hold at most N connections, not 64
  --max-sessions N         keep at most N sessions, not 32
  --max-index-bytes N      use at most N bytes to find packets, not 268435456
  --help                   show this help
";

/// The files of a directory that are offered, or named when they cannot be.
const EXTENSIONS: [&str; 10] = [
    "jp2", "jph", "jpx", "jpf", "mj2", "mjp2", "j2k", "j2c", "jpc", "jhc",
];
/// How soon a signal is seen.
const PAUSE: Duration = Duration::from_millis(100);

#[derive(Debug)]
struct Request {
    paths: Vec<PathBuf>,
    options: ServerOptions,
    ignore_input: bool,
}

pub(crate) fn run(arguments: Vec<OsString>) -> Result<(), String> {
    let Some(request) = parse(arguments)? else {
        return print_text(HELP);
    };
    let connections = request.options.limits.connections;
    let host = request.options.hosts.first().cloned();
    let shelf = Shelf::fill(&request.paths, connections)?;
    signals::note(1);
    let asked = request.options.address;
    let server = Server::start(shelf.catalogue, request.options)
        .map_err(|error| format!("cannot listen on {asked}: {error}"))?;
    let address = server.address();
    let at = match host {
        Some(host) if !address.ip().is_loopback() => format!("{host}:{}", address.port()),
        _ if address.ip().is_unspecified() => format!("localhost:{}", address.port()),
        _ => address.to_string(),
    };
    for (name, path) in &shelf.offered {
        say(&format!("http://{at}/{} is {path:?}", encoded(name)));
    }
    if !address.ip().is_loopback() {
        say(&format!(
            "everyone who can reach {address} can see these images, over plain HTTP"
        ));
    }
    let until = if request.ignore_input {
        "until a signal comes"
    } else {
        "until a signal comes or standard input ends"
    };
    say(&format!("listening on {address} {until}"));
    let why = wait(request.ignore_input);
    say(&format!("stopping, as {why}"));
    server.stop();
    Ok(())
}

/// Wait for the end, and tell what brought it.
fn wait(ignore_input: bool) -> String {
    let (ended, end) = mpsc::channel();
    // Without a reader the channel would seem to have ended.
    let _open = ended.clone();
    if !ignore_input {
        // It cannot be stopped while it reads, and ends with the program.
        thread::spawn(move || {
            let mut input = io::stdin().lock();
            loop {
                match input.read(&mut [0; 4096]) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    // Another program with the same input may have asked for this.
                    Err(error) if error.kind() == ErrorKind::WouldBlock => thread::sleep(PAUSE),
                    Err(_) => break,
                }
            }
            let _ = ended.send(());
        });
    }
    loop {
        if let Some(signal) = signals::caught() {
            return format!("{signal} came");
        }
        if end.recv_timeout(PAUSE).is_ok() {
            return "standard input ended; --ignore-input goes on without it".to_owned();
        }
    }
}

/// The request, or `None` for `--help`.
fn parse(arguments: Vec<OsString>) -> Result<Option<Request>, String> {
    let mut arguments = Arguments::new(arguments);
    let mut options = ServerOptions::default();
    let (mut paths, mut address, mut port, mut ignore_input) = (Vec::new(), None, None, None);
    let (mut connections, mut sessions, mut index) = (None, None, None);
    while let Some(argument) = arguments.next()? {
        let name = match argument {
            Argument::Option(name) => name,
            Argument::Positional(path) => {
                paths.push(path);
                continue;
            }
        };
        match name.as_str() {
            "--help" => return Ok(None),
            "--ignore-input" => set(&mut ignore_input, &name, ())?,
            "--address" => {
                let value = arguments.value(&name)?;
                let value = value
                    .parse::<IpAddr>()
                    .map_err(|_| format!("{name}: {value:?} is not an IP address"))?;
                set(&mut address, &name, value)?;
            }
            "--port" => {
                let value = arguments.number::<u16>(&name)?;
                set(&mut port, &name, value)?;
            }
            "--host" => {
                let value = arguments.value(&name)?;
                let named = |byte: u8| byte.is_ascii_alphanumeric() || b"-._".contains(&byte);
                if value.is_empty() || !value.bytes().all(named) {
                    return Err(format!(
                        "{name}: {value:?} is not a host name; it goes without a port"
                    ));
                }
                options.hosts.push(value);
            }
            "--max-connections" => set(&mut connections, &name, positive(&mut arguments, &name)?)?,
            "--max-sessions" => set(&mut sessions, &name, positive(&mut arguments, &name)?)?,
            "--max-index-bytes" => set(&mut index, &name, positive(&mut arguments, &name)?)?,
            _ => return Err(format!("serve has no option {name:?}\n{HELP}")),
        }
    }
    if paths.is_empty() {
        return Err(format!(
            "serve takes the files or directories to offer\n{HELP}"
        ));
    }
    let default = options.address;
    options.address = SocketAddr::new(address.unwrap_or(default.ip()), port.unwrap_or(0));
    let limits = &mut options.limits;
    limits.connections = connections.unwrap_or(limits.connections);
    limits.sessions.sessions = sessions.unwrap_or(limits.sessions.sessions);
    limits.index_bytes = index.unwrap_or(limits.index_bytes);
    Ok(Some(Request {
        paths,
        options,
        ignore_input: ignore_input.is_some(),
    }))
}

fn positive(arguments: &mut Arguments, name: &str) -> Result<usize, String> {
    match arguments.number(name)? {
        0 => Err(format!("{name} must be at least 1")),
        value => Ok(value),
    }
}

/// The images to offer.
#[derive(Default)]
struct Shelf {
    catalogue: Catalogue,
    /// The name of each in the catalogue, and its file.
    offered: Vec<(String, PathBuf)>,
}

/// Why a file is not offered.
enum Fault {
    /// It is the file's own fault.
    File(String),
    /// It would be the same with any other.
    All(String),
}

impl Shelf {
    /// Every file of `paths`, or an error when one that is named cannot be
    /// offered. What cannot be of a directory is told and left out.
    fn fill(paths: &[PathBuf], connections: usize) -> Result<Self, String> {
        let mut shelf = Self::default();
        for path in paths {
            let failed = |error: &dyn std::fmt::Display| format!("cannot serve {path:?}: {error}");
            let metadata = fs::metadata(path).map_err(|error| failed(&error))?;
            if !metadata.is_dir() {
                match shelf.add(path, None) {
                    Ok(()) => continue,
                    Err(Fault::File(error) | Fault::All(error)) => return Err(failed(&error)),
                }
            }
            for file in files_in(path).map_err(|error| failed(&error))? {
                let left_out = match fs::symlink_metadata(&file) {
                    Ok(metadata) if metadata.is_symlink() => {
                        "it is a link; name it to offer what it leads to".to_owned()
                    }
                    Ok(metadata) if metadata.is_dir() => continue,
                    Ok(metadata) => match shelf.add(&file, Some(&metadata)) {
                        Ok(()) => continue,
                        Err(Fault::File(error)) => error,
                        Err(Fault::All(error)) => {
                            return Err(format!("cannot serve {file:?}: {error}"));
                        }
                    },
                    Err(error) => error.to_string(),
                };
                say(&format!("left out {file:?}: {left_out}"));
            }
        }
        if shelf.offered.is_empty() {
            return Err("there is no image to serve".to_owned());
        }
        shelf.leave_room(connections)?;
        Ok(shelf)
    }

    /// `seen` is what a directory had under this name.
    fn add(&mut self, path: &Path, seen: Option<&Metadata>) -> Result<(), Fault> {
        let own = |error: String| Fault::File(error);
        let name = path
            .file_name()
            .ok_or_else(|| own("it has no name".to_owned()))?
            .to_str()
            .ok_or_else(|| own("its name is not UTF-8".to_owned()))?;
        let source = Unchanged::open(path, name, seen)?;
        if let Some(kind) = kind_alone(&source) {
            return Err(own(format!(
                "it is a {kind} file and not a JP2 file too; only the one image of a JP2 or JPH \
                 file is served"
            )));
        }
        let id = source.id.clone();
        self.catalogue
            .add(name, &id, source)
            .map_err(|error| match error {
                CatalogueError::Taken => {
                    Fault::All(format!("another file with the name {name:?} is offered"))
                }
                CatalogueError::Image(error) => own(error.to_string()),
                _ => own("its name cannot be used in a URL".to_owned()),
            })?;
        self.offered.push((name.to_owned(), path.to_owned()));
        Ok(())
    }

    /// Fail when the open files leave no room for the connections, since the
    /// server could then not answer.
    fn leave_room(&self, connections: usize) -> Result<(), String> {
        /// What else a server opens, with the connections that it turns away.
        const OTHERS: usize = 16;
        let Some((_, path)) = self.offered.first() else {
            return Ok(());
        };
        let mut open = Vec::new();
        for _ in 0..connections.saturating_add(OTHERS) {
            open.push(open_at_once(path).map_err(|error| {
                format!(
                    "there is no room to open {} images and {connections} connections: {error}",
                    self.offered.len()
                )
            })?);
        }
        Ok(())
    }
}

/// The files of a directory that have the name of an image, in order.
fn files_in(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let hidden = path
            .file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b"."));
        let known = output::extension(&path).is_some_and(|end| EXTENSIONS.contains(&end.as_str()));
        if known && !hidden {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

/// A file whose bytes must stay as they were when it was opened. Parts of two
/// images would otherwise be sent as one.
struct Unchanged {
    file: Mutex<File>,
    length: u64,
    modified: SystemTime,
    /// What clients know the image by. It is made from the name, the length and
    /// the times of the file, so the same file has the same one the next time.
    id: String,
}

impl Unchanged {
    fn open(path: &Path, name: &str, seen: Option<&Metadata>) -> Result<Self, Fault> {
        let own = |error: io::Error| Fault::File(error.to_string());
        let not_a_file = || Fault::File("it is not a file".to_owned());
        if !fs::metadata(path).map_err(own)?.is_file() {
            return Err(not_a_file());
        }
        let file = open_at_once(path).map_err(|error| match error.raw_os_error() {
            // Too many files are open, in this program or in all.
            Some(23 | 24) if cfg!(unix) => Fault::All(error.to_string()),
            _ => own(error),
        })?;
        let metadata = file.metadata().map_err(own)?;
        if !metadata.is_file() {
            return Err(not_a_file());
        }
        // A link may have taken the place of the file since then. Only Unix tells
        // one file from another here.
        if seen.is_some_and(|seen| place(seen)[2..] != place(&metadata)[2..]) {
            return Err(Fault::File("another has just taken its place".to_owned()));
        }
        let modified = metadata.modified().map_err(own)?;
        let mut hasher = DefaultHasher::new();
        (name, metadata.len(), modified).hash(&mut hasher);
        place(&metadata).hash(&mut hasher);
        Ok(Self {
            file: Mutex::new(file),
            length: metadata.len(),
            modified,
            id: format!("{:016x}", hasher.finish()),
        })
    }
}

/// Open a file to read, without the wait for a writer when a named pipe has just
/// taken its place. Files are read as ever.
#[cfg(unix)]
fn open_at_once(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = File::options();
    options.read(true).custom_flags(O_NONBLOCK).open(path)
}

#[cfg(not(unix))]
fn open_at_once(path: &Path) -> io::Result<File> {
    File::open(path)
}

/// The flag of `open` as Linux has it, on nearly every processor.
#[cfg(any(target_os = "linux", target_os = "android"))]
const O_NONBLOCK: i32 = if cfg!(any(
    target_arch = "mips",
    target_arch = "mips64",
    target_arch = "mips32r6",
    target_arch = "mips64r6"
)) {
    0x80
} else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
    0x4000
} else {
    0x800
};
/// The flag as macOS and the systems of the BSD family have it.
#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "netbsd",
    target_os = "openbsd"
))]
const O_NONBLOCK: i32 = 4;
/// No flag, so a pipe is waited for.
#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "netbsd",
        target_os = "openbsd"
    ))
))]
const O_NONBLOCK: i32 = 0;

/// What tells a file from others with the same length and time.
#[cfg(unix)]
fn place(metadata: &Metadata) -> [i64; 4] {
    use std::os::unix::fs::MetadataExt;
    [
        metadata.ctime(),
        metadata.ctime_nsec(),
        metadata.dev().cast_signed(),
        metadata.ino().cast_signed(),
    ]
}

#[cfg(not(unix))]
fn place(_: &Metadata) -> [i64; 4] {
    [0; 4]
}

impl CodestreamSource for Unchanged {
    fn len(&self) -> Result<u64, SourceError> {
        Ok(self.length)
    }

    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), SourceError> {
        let length = destination.len() as u64;
        let failed =
            |error: String| SourceError::new(SourceErrorKind::Io, offset, length, 0, error);
        let mut file = self
            .file
            .lock()
            .map_err(|_| failed("an earlier read broke off".to_owned()))?;
        let mut read = || -> io::Result<bool> {
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(destination)?;
            let metadata = file.metadata()?;
            Ok(metadata.len() == self.length && metadata.modified()? == self.modified)
        };
        match read() {
            Ok(true) => Ok(()),
            Ok(false) => Err(failed("the file has changed".to_owned())),
            Err(error) => Err(failed(error.to_string())),
        }
    }
}

/// What a file is that is of the JP2 family and neither a JP2 nor a JPH file, as
/// its File Type box tells. Everything else has the codec's own refusal.
fn kind_alone(source: &impl CodestreamSource) -> Option<&'static str> {
    /// More brands than any file needs.
    const MOST: u64 = 4096;
    let length = source.len().ok()?.min(MOST);
    let mut start = vec![0; usize::try_from(length).ok()?];
    source.read_exact_at(0, &mut start).ok()?;
    // The signature box has 12 bytes. The brand and the list of brands have four
    // bytes each, and the minor version is between them.
    let boxes = start.strip_prefix(b"\0\0\0\x0cjP  \r\n\x87\n")?;
    let (header, contents) = boxes.split_first_chunk::<8>()?;
    let [a, b, c, d, b'f', b't', b'y', b'p'] = *header else {
        return None;
    };
    let length = usize::try_from(u32::from_be_bytes([a, b, c, d])).ok()?;
    let contents = contents.get(..length.checked_sub(header.len())?)?;
    let (brand, list) = contents.split_first_chunk::<4>()?;
    let is = |wanted: &[u8; 4]| {
        let list = list.get(4..).unwrap_or_default();
        brand == wanted || list.as_chunks().0.contains(wanted)
    };
    match () {
        () if is(b"jp2 ") || is(b"jph ") => None,
        () if is(b"mjp2") => Some("Motion JPEG 2000"),
        () if is(b"jpx ") => Some("JPX"),
        () => None,
    }
}

/// The name as the path of a URL has it.
fn encoded(name: &str) -> String {
    let mut path = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            path.push(char::from(byte));
        } else {
            // Writing to a string does not fail.
            let _ = write!(path, "%{byte:02X}");
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Option<Request>, String> {
        parse(line.split_whitespace().map(OsString::from).collect())
    }

    #[test]
    fn only_this_machine_is_served_unless_the_caller_says_so() {
        let request = read("a.jp2 folder").unwrap().unwrap();
        assert_eq!(request.paths, [Path::new("a.jp2"), Path::new("folder")]);
        assert_eq!(request.options.address.to_string(), "127.0.0.1:0");
        assert!(!request.ignore_input);
        let line = "--address=:: --port 8080 --host a.test --host b.test --ignore-input \
                    --max-connections 5 --max-sessions 6 --max-index-bytes 7 a";
        let Request {
            options,
            ignore_input,
            ..
        } = read(line).unwrap().unwrap();
        assert_eq!(options.address.to_string(), "[::]:8080");
        assert_eq!(options.hosts, ["a.test", "b.test"]);
        let limits = options.limits;
        assert_eq!(
            (
                limits.connections,
                limits.sessions.sessions,
                limits.index_bytes
            ),
            (5, 6, 7)
        );
        assert!(ignore_input);
        assert!(read("--help").unwrap().is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_takes_the_place_of_a_file_is_not_followed() {
        let folder = std::env::temp_dir().join(format!("emuella-serve-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let [file, secret] = ["a.jp2", "secret"].map(|name| folder.join(name));
        for path in [&file, &secret] {
            fs::write(path, "same").unwrap();
        }
        let seen = fs::symlink_metadata(&file).unwrap();
        assert!(Unchanged::open(&file, "a.jp2", Some(&seen)).is_ok());
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&secret, &file).unwrap();
        let opened = Unchanged::open(&file, "a.jp2", Some(&seen));
        assert!(matches!(opened, Err(Fault::File(_))));
        fs::remove_dir_all(&folder).unwrap();
    }

    /// What [`Unchanged::open`] looks at first may be a file still.
    #[cfg(unix)]
    #[test]
    fn a_pipe_that_takes_the_place_of_a_file_is_not_waited_for() {
        let folder = std::env::temp_dir().join(format!("emuella-pipe-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let pipe = folder.join("a.jp2");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let (opened, open) = mpsc::channel();
        let path = pipe.clone();
        thread::spawn(move || opened.send(open_at_once(&path)));
        let file = open.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(!file.unwrap().metadata().unwrap().is_file());
        assert!(matches!(
            Unchanged::open(&pipe, "a.jp2", None),
            Err(Fault::File(_))
        ));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_name_is_written_as_a_url_has_it() {
        assert_eq!(encoded("Map-1_a~.jp2"), "Map-1_a~.jp2");
        assert_eq!(encoded("a b+c%/é?#.jp2"), "a%20b%2Bc%25%2F%C3%A9%3F%23.jp2");
    }
}
