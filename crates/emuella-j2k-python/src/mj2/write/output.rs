//! Where a file that is written in parts goes: a path, which has no file until
//! the last part is written, or a file object of the caller's.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

/// The most bytes that one call of a file object's `write` gets, which are
/// copied for it.
const PIECE_BYTES: usize = 1 << 20;

/// The names that are tried for a temporary file.
const TEMPORARY_NAMES: u32 = 1 << 20;

/// The links that are followed to a file that is not there yet.
const MAX_LINKS: usize = 40;

pub(super) enum Output {
    Path(File, Temporary),
    /// A device or pipe, which cannot be replaced.
    Device(File),
    Object(Py<PyAny>),
    /// A path that has its file.
    Finished,
}

/// A file that is removed when this is dropped, or takes the place of another.
pub(super) struct Temporary {
    /// None once it has the other's name.
    path: Option<PathBuf>,
    /// What the file is to be called.
    target: PathBuf,
}

impl Temporary {
    fn rename(mut self) -> io::Result<()> {
        if let Some(path) = &self.path {
            fs::rename(path, &self.target)?;
        }
        self.path = None;
        Ok(())
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            // What brought this about is what the caller hears of.
            let _ = fs::remove_file(path);
        }
    }
}

impl Output {
    /// Open a path or a binary file object.
    pub(super) fn open(file: &Bound<'_, PyAny>) -> PyResult<Self> {
        if file.hasattr("write")? {
            return Ok(Self::Object(file.clone().unbind()));
        }
        let path: PathBuf = file
            .extract()
            .map_err(|_| PyTypeError::new_err("file must be a path or a binary file object"))?;
        Ok(file.py().detach(|| Self::create(&path))?)
    }

    fn create(path: &Path) -> io::Result<Self> {
        let target = destination(path)?;
        let existing = fs::metadata(&target).ok();
        // The whole path of a device of Windows, such as `NUL`, has no folder.
        if target.file_name().is_none()
            || existing
                .as_ref()
                .is_some_and(|metadata| !metadata.is_file())
        {
            let file = OpenOptions::new().write(true).open(&target)?;
            return Ok(Self::Device(file));
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        if existing.is_some() {
            private(&mut options);
        }
        for number in 0..TEMPORARY_NAMES {
            let name = format!(".emuella-j2k-{}-{number}.tmp", std::process::id());
            let path = target.with_file_name(name);
            let file = match options.open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            };
            let path = Some(path);
            let temporary = Temporary { path, target };
            if let Some(metadata) = &existing {
                keep_mode(&file, metadata)?;
            }
            return Ok(Self::Path(file, temporary));
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    /// Write all of `bytes`, or fail and leave it unknown how many were.
    pub(super) fn write(&mut self, py: Python<'_>, bytes: &[u8]) -> PyResult<()> {
        match self {
            Self::Path(file, _) | Self::Device(file) => Ok(py.detach(|| file.write_all(bytes))?),
            Self::Object(object) => write_object(object.bind(py), bytes),
            Self::Finished => Ok(()),
        }
    }

    /// Give a path its file, after the last write.
    pub(super) fn finish(&mut self, py: Python<'_>) -> PyResult<()> {
        if matches!(self, Self::Object(_)) {
            return Ok(());
        }
        let Self::Path(file, temporary) = std::mem::replace(self, Self::Finished) else {
            return Ok(());
        };
        py.detach(|| {
            // A file system may tell only here, or in a close that says nothing,
            // that it has not stored what it took.
            let stored = file.sync_all();
            // An open file cannot be renamed or removed everywhere.
            drop(file);
            stored?;
            temporary.rename()
        })?;
        Ok(())
    }
}

/// Where the file of `path` goes: the name of a link stays, and what it leads to
/// is replaced or, where there is nothing, made. The program may change its
/// folder before the end.
fn destination(path: &Path) -> io::Result<PathBuf> {
    let error = match fs::canonicalize(path) {
        Ok(target) => return Ok(target),
        Err(error) => error,
    };
    let mut target = std::path::absolute(path)?;
    for _ in 0..MAX_LINKS {
        let Ok(next) = fs::read_link(&target) else {
            return Ok(target);
        };
        // A link leads on from the folder that it is in, unless it has a whole path.
        target.pop();
        target.push(next);
    }
    Err(error)
}

/// Let only the user open the files that `options` makes, until [`keep_mode`]
/// lets others: whoever opens a file first can go on reading it.
#[cfg(unix)]
fn private(options: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn private(_: &mut OpenOptions) {}

/// Let those read and write `file` who could the file that it replaces.
#[cfg(unix)]
fn keep_mode(file: &File, replaced: &fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = |metadata: &fs::Metadata| metadata.permissions().mode() & 0o777;
    // Some file systems have one mode for every file and take no other.
    if mode(&file.metadata()?) == mode(replaced) {
        return Ok(());
    }
    file.set_permissions(fs::Permissions::from_mode(mode(replaced)))
}

#[cfg(not(unix))]
fn keep_mode(_: &File, _: &fs::Metadata) -> io::Result<()> {
    Ok(())
}

/// Write all of `bytes` to a file object, whose `write` may take a part of what
/// it gets.
fn write_object(object: &Bound<'_, PyAny>, bytes: &[u8]) -> PyResult<()> {
    let py = object.py();
    let mut rest = bytes;
    while !rest.is_empty() {
        let piece = &rest[..rest.len().min(PIECE_BYTES)];
        let taken = object.call_method1("write", (PyBytes::new(py, piece),))?;
        let taken: usize = taken.extract().map_err(|_| {
            PyTypeError::new_err("write() must return the number of bytes that it wrote")
        })?;
        if taken == 0 || taken > piece.len() {
            return Err(PyValueError::new_err(format!(
                "write() of {} bytes returned {taken}",
                piece.len()
            )));
        }
        rest = &rest[taken..];
    }
    Ok(())
}
