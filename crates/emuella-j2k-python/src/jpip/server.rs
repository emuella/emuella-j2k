//! The server, the images that it has, and its end with the interpreter's.

use std::collections::hash_map::DefaultHasher;
use std::fs::{File, Metadata};
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Seek, SeekFrom};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::SystemTime;

use emuella_j2k_core::{
    CodestreamSource, SliceSource, SourceError as ReadError, SourceErrorKind, SourceFileLimits,
};
use emuella_jpip_http::{Catalogue, CatalogueError, Server, ServerLimits, ServerOptions};
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyTuple};

use super::{JpipCatalogueError, JpipServerError, Patience, limits, locked, wait, with_attribute};
use crate::dict::kept;
use crate::general::{codec_error, invalid};

/// A JPIP server of files and bytes, which runs until it is stopped.
///
/// `images` is a dictionary of names, by which clients ask for them, with a path
/// or the `bytes` of a raw codestream or a JP2 or JPH file for each. Bytes are
/// copied. A file is read as clients need it, and stays open. It must not change:
/// what was read of it is an error for clients once it has.
///
/// The server listens on `address`, an IP address, and `port`, or a free port if
/// that is 0. The default is this machine alone. There is no encryption, no
/// authentication and no limit on what one client takes, and everyone who can
/// reach the port can see every image. To serve others, put a reverse proxy that
/// has these in front of the server.
///
/// `hosts` are names besides IP addresses and `localhost` under which clients may
/// reach the server. `ids` has what clients know the bytes of an image by, for
/// the names that it has. It must change whenever the bytes do, and is otherwise
/// made from the contents of bytes, and from the name, the length and the times
/// of a file. Limits are keyword arguments with the names that `limits` has, and
/// times in seconds.
///
/// It stops at `stop`, at the end of a `with` block, when nothing holds it any
/// more and when the interpreter ends.
#[pyclass(frozen, module = "emuella_j2k")]
pub(super) struct JpipServer {
    address: SocketAddr,
    names: Vec<String>,
    limits: (ServerLimits, SourceFileLimits),
    running: Arc<Slot>,
}

/// A server until it is stopped.
struct Slot {
    /// The process that started it. One that `fork` made of that has a copy of
    /// this, and none of the threads.
    process: u32,
    server: Mutex<Option<Server>>,
}

impl Slot {
    fn is_ours(&self) -> bool {
        self.process == std::process::id()
    }

    fn stop(&self) {
        if self.is_ours() {
            // The lock is held until the server has stopped, so that another call
            // that stops it returns no sooner.
            let mut server = locked(&self.server);
            if let Some(server) = server.take() {
                server.stop();
            }
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if !self.is_ours() {
            // Stopping would wait for threads that are not there, and shut the
            // socket on which the first process listens.
            let server = self.server.get_mut();
            std::mem::forget(server.unwrap_or_else(PoisonError::into_inner).take());
        }
    }
}

/// The servers to stop when the interpreter ends.
static SERVERS: Mutex<Vec<Weak<Slot>>> = Mutex::new(Vec::new());

/// Have the interpreter stop the server at its end.
fn watch(py: Python<'_>, slot: &Arc<Slot>) -> PyResult<()> {
    static WATCHED: pyo3::sync::PyOnceLock<()> = pyo3::sync::PyOnceLock::new();
    WATCHED.get_or_try_init(py, || {
        let stop_all = wrap_pyfunction!(stop_all, py)?;
        py.import("atexit")?
            .call_method1("register", (stop_all,))
            .map(drop)
    })?;
    let mut servers = SERVERS.lock().unwrap_or_else(PoisonError::into_inner);
    servers.retain(|server| server.strong_count() > 0);
    servers.push(Arc::downgrade(slot));
    Ok(())
}

#[pyfunction]
fn stop_all(py: Python<'_>) {
    let servers = std::mem::take(&mut *SERVERS.lock().unwrap_or_else(PoisonError::into_inner));
    py.detach(|| {
        servers
            .iter()
            .filter_map(Weak::upgrade)
            .for_each(|slot| slot.stop())
    });
}

/// What Python gives as an image.
enum Given {
    Bytes(Vec<u8>),
    Path(PathBuf),
}

/// Bytes in memory.
struct Shelf(Vec<u8>);

impl CodestreamSource for Shelf {
    fn len(&self) -> Result<u64, ReadError> {
        SliceSource::new(&self.0).len()
    }

    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), ReadError> {
        SliceSource::new(&self.0).read_exact_at(offset, destination)
    }
}

/// A file whose bytes must stay as they were when it was opened. Parts of two
/// images would otherwise be sent as one.
struct Unchanged {
    file: Mutex<File>,
    length: u64,
    modified: SystemTime,
}

impl Unchanged {
    fn open(path: &Path) -> io::Result<(Self, Metadata)> {
        // To open a pipe would wait for another program.
        if !std::fs::metadata(path)?.is_file() {
            return Err(io::Error::other("it is not a file"));
        }
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        let unchanged = Self {
            file: Mutex::new(file),
            length: metadata.len(),
            modified: metadata.modified()?,
        };
        Ok((unchanged, metadata))
    }
}

impl CodestreamSource for Unchanged {
    fn len(&self) -> Result<u64, ReadError> {
        Ok(self.length)
    }

    fn read_exact_at(&self, offset: u64, destination: &mut [u8]) -> Result<(), ReadError> {
        let length = destination.len() as u64;
        let failed = |error: String| ReadError::new(SourceErrorKind::Io, offset, length, 0, error);
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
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

/// What tells a file from others with the same name, length and time.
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

fn id_of(value: impl Hash) -> String {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Why there is no server.
enum Fault {
    File(String, io::Error),
    Image(String, CatalogueError),
    Start(io::Error),
}

impl Fault {
    fn raise(self, py: Python<'_>, address: SocketAddr) -> PyErr {
        let (name, error, cause) = match self {
            Self::File(name, error) => {
                let message = format!("the image {name:?} cannot be opened: {error}");
                (name, message, Some(error.into()))
            }
            Self::Image(name, error) => {
                let message = format!("the image {name:?} cannot be served: {error}");
                let cause = match error {
                    CatalogueError::Image(error) => Some(codec_error(py, error)),
                    _ => None,
                };
                (name, message, cause)
            }
            Self::Start(error) => {
                let raised = JpipServerError::new_err(format!(
                    "the server cannot listen on {address}: {error}"
                ));
                raised.set_cause(py, Some(error.into()));
                return raised;
            }
        };
        let raised = JpipCatalogueError::new_err(error);
        raised.set_cause(py, cause);
        with_attribute(py, raised, "name", name)
    }
}

fn start(
    images: Vec<(String, Given, Option<String>)>,
    limits: SourceFileLimits,
    options: ServerOptions,
) -> Result<Server, Fault> {
    let mut catalogue = Catalogue::new();
    for (name, given, id) in images {
        let added = match given {
            Given::Bytes(bytes) => {
                let id = id.unwrap_or_else(|| id_of((&name, &bytes)));
                catalogue.add_with_limits(&name, &id, Shelf(bytes), limits)
            }
            Given::Path(path) => match Unchanged::open(&path) {
                Ok((file, metadata)) => {
                    let id = id.unwrap_or_else(|| {
                        id_of((&name, file.length, file.modified, place(&metadata)))
                    });
                    catalogue.add_with_limits(&name, &id, file, limits)
                }
                Err(error) => return Err(Fault::File(name, error)),
            },
        };
        added.map_err(|error| Fault::Image(name, error))?;
    }
    Server::start(catalogue, options).map_err(Fault::Start)
}

/// The name as the path of a URL has it.
fn encoded(name: &str) -> String {
    let mut path = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            path.push(char::from(byte));
        } else {
            path.push_str(&format!("%{byte:02X}"));
        }
    }
    path
}

#[pymethods]
impl JpipServer {
    #[new]
    #[pyo3(signature = (images, *, address="127.0.0.1", port=0, hosts=vec![], ids=None, **limits))]
    fn new(
        py: Python<'_>,
        images: &Bound<'_, PyDict>,
        address: &str,
        port: u16,
        hosts: Vec<String>,
        ids: Option<&Bound<'_, PyDict>>,
        limits: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        let address: IpAddr = address
            .parse()
            .map_err(|_| invalid("address must be an IP address, such as '127.0.0.1'"))?;
        let mut options = ServerOptions::default();
        options.address = (address, port).into();
        options.hosts = hosts;
        let mut of_images = SourceFileLimits::default();
        limits::set(limits::server(&mut options.limits, &mut of_images), limits)?;

        let ids = ids.map_or_else(|| Ok(PyDict::new(py)), |ids| ids.copy())?;
        let mut names = Vec::new();
        let mut given = Vec::new();
        for (name, image) in images {
            let name: String = name.extract()?;
            let id = match ids.get_item(&name)? {
                Some(id) => {
                    ids.del_item(&name)?;
                    Some(id.extract()?)
                }
                None => None,
            };
            let image = if let Ok(bytes) = image.cast::<PyBytes>() {
                let bytes = kept(bytes.as_bytes()).map_err(|error| codec_error(py, error))?;
                Given::Bytes(bytes)
            } else {
                let path = image.extract().map_err(|_| {
                    PyTypeError::new_err(format!("the image {name:?} must be a path or bytes"))
                })?;
                Given::Path(path)
            };
            names.push(name.clone());
            given.push((name, image, id));
        }
        if let Some(name) = ids.keys().iter().next() {
            return Err(invalid(&format!("ids has {name:?}, which is no image")));
        }

        let (wanted, server_limits) = (options.address, options.limits);
        let server = wait(py, &Patience::default(), move |_| {
            start(given, of_images, options)
        })?
        .map_err(|fault| fault.raise(py, wanted))?;
        let server = Self {
            address: server.address(),
            names,
            limits: (server_limits, of_images),
            running: Arc::new(Slot {
                process: std::process::id(),
                server: Mutex::new(Some(server)),
            }),
        };
        watch(py, &server.running)?;
        Ok(server)
    }

    /// The IP address and the port on which the server listens, as a tuple.
    #[getter]
    fn address(&self) -> (String, u16) {
        (self.address.ip().to_string(), self.address.port())
    }

    /// The names of the images, in order.
    #[getter]
    fn names<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, &self.names)
    }

    /// Whether the server has not been stopped.
    #[getter]
    fn running(&self) -> bool {
        // Who has the lock is stopping it.
        let server = self.running.server.try_lock();
        self.running.is_ours() && server.is_ok_and(|server| server.is_some())
    }

    /// Every limit by name, as a new dictionary. Times are in seconds.
    #[getter]
    fn limits<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let (mut limits, mut images) = self.limits;
        limits::dict(py, limits::server(&mut limits, &mut images))
    }

    /// The URL of an image, for clients on this machine if the server listens on
    /// every address.
    fn url(&self, name: &str) -> PyResult<String> {
        if !self.names.iter().any(|known| known == name) {
            return Err(invalid(&format!("there is no image {name:?}")));
        }
        let mut address = self.address;
        match address.ip() {
            IpAddr::V4(ip) if ip.is_unspecified() => address.set_ip(Ipv4Addr::LOCALHOST.into()),
            IpAddr::V6(ip) if ip.is_unspecified() => address.set_ip(Ipv6Addr::LOCALHOST.into()),
            _ => {}
        }
        Ok(format!("http://{address}/{}", encoded(name)))
    }

    /// Stop the server. Answers under way have the limit `stop_time` to end, and
    /// are cut off then. All its connections and threads are gone when this
    /// returns. It does nothing the second time.
    fn stop(&self, py: Python<'_>) -> PyResult<()> {
        let running = Arc::clone(&self.running);
        wait(py, &Patience::default(), move |_| running.stop())
    }

    fn __enter__(this: Py<Self>) -> Py<Self> {
        this
    }

    #[pyo3(signature = (*_exception))]
    fn __exit__(&self, py: Python<'_>, _exception: &Bound<'_, PyTuple>) -> PyResult<()> {
        self.stop(py)
    }

    fn __repr__(&self) -> String {
        format!("JpipServer({:?})", self.address.to_string())
    }
}

impl Drop for JpipServer {
    fn drop(&mut self) {
        // Other threads of Python go on meanwhile. Without an interpreter, there
        // are none.
        if Python::try_attach(|py| py.detach(|| self.running.stop())).is_none() {
            self.running.stop();
        }
    }
}
