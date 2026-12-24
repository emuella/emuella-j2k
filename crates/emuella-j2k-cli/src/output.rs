//! The files that `decode`, `encode` and `fetch` write.

use crate::{say, signals};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, ErrorKind, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

/// How long a program that a signal asks to stop may take to do so by itself.
const GRACE: Duration = Duration::from_secs(2);
/// How long it may take to say why it stops.
const LAST_WORDS: Duration = Duration::from_secs(1);
/// How often it looks for a signal.
const PAUSE: Duration = Duration::from_millis(50);

/// The lower-case extension of `path`.
pub(crate) fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

/// One file being written.
struct Target {
    path: PathBuf,
    /// The file that holds the contents until `path` is replaced.
    temporary: Option<PathBuf>,
    /// Whether this program made the file that it writes, and so may remove it.
    made: bool,
}

/// A file that takes nothing more once a signal has been noted, so that a long
/// write ends soon and what it made is removed.
struct Interruptible(File);

impl Write for Interruptible {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match signals::caught() {
            Some(signal) => Err(io::Error::other(came(signal))),
            None => self.0.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Refuse to write to `path` when it exists without `force`, or leads to one of
/// `inputs`.
pub(crate) fn check(path: &Path, inputs: &[&Path], force: bool) -> Result<(), String> {
    if !force && (path.symlink_metadata().is_ok() || device(path)) {
        return Err(exists(path));
    }
    if inputs.iter().any(|input| same_file(path, input)) {
        return Err(format!("{} is the input", path.display()));
    }
    Ok(())
}

/// Files that are written one after another, and all kept or none: those that
/// this made are removed when it is dropped before [`Self::finish`], and a file
/// that `force` replaces stays whole until then.
pub(crate) struct Files<'a> {
    inputs: &'a [&'a Path],
    force: bool,
    /// They are locked while they are given their names or removed.
    targets: Arc<Mutex<Vec<Target>>>,
    /// The numbers of temporary files that have not been tried.
    temporary_names: Range<u32>,
}

impl<'a> Files<'a> {
    /// No file may be one of `inputs`.
    pub(crate) fn new(inputs: &'a [&'a Path], force: bool) -> Self {
        Self {
            inputs,
            force,
            targets: Arc::default(),
            temporary_names: 0..1 << 20,
        }
    }

    /// Only note signals from now on, however many come. The first ends the
    /// writing, so that this removes what it made. A pipe without a reader can
    /// hold that up, and then another thread removes it and ends the program.
    pub(crate) fn stop_at_a_signal(&self) -> Result<(), String> {
        let targets = Arc::clone(&self.targets);
        let watch = move || {
            let signal = loop {
                match signals::caught() {
                    Some(signal) => break signal,
                    None => thread::sleep(PAUSE),
                }
            };
            thread::sleep(GRACE);
            // Locked to the end, so that no file is given its name any more.
            let mut targets = lock(&targets);
            remove(&mut targets);
            // Standard error may be what holds the program up.
            let (said, wait) = mpsc::channel();
            let words = thread::Builder::new().spawn(move || {
                say(&came(signal));
                let _ = said.send(());
            });
            if words.is_ok() {
                let _ = wait.recv_timeout(LAST_WORDS);
            }
            std::process::exit(2)
        };
        thread::Builder::new()
            .spawn(watch)
            .map_err(|error| format!("cannot watch for signals: {error}"))?;
        signals::note(u32::MAX);
        Ok(())
    }

    /// Write one file. `write` puts the contents in it.
    pub(crate) fn add(
        &mut self,
        path: &Path,
        write: impl FnOnce(&mut dyn Write) -> Result<(), String>,
    ) -> Result<(), String> {
        check(path, self.inputs, self.force)?;
        if let Some(signal) = signals::caught() {
            return Err(cannot_write(path, came(signal)));
        }
        let (file, target) = open(path, self.force, &mut self.temporary_names)?;
        let made = target.made;
        lock(&self.targets).push(target);
        let mut out = BufWriter::new(Interruptible(file));
        write(&mut out).map_err(|error| cannot_write(path, error))?;
        out.flush().map_err(|error| cannot_write(path, error))?;
        if made {
            // The system can fail to store what it has accepted. This says so
            // while the old file is still there, and closing cannot.
            let stored = out.get_ref().0.sync_all();
            stored.map_err(|error| cannot_write(path, error))?;
        }
        Ok(())
    }

    /// Give every file its name. They are replaced one by one, so a failure
    /// leaves those before it replaced.
    pub(crate) fn finish(self) -> Result<(), String> {
        let mut targets = lock(&self.targets);
        for target in targets.iter_mut() {
            if let Some(temporary) = &target.temporary {
                // Renaming replaces the name. What another name of the old
                // file holds, or a link led to, stays as it is.
                fs::rename(temporary, &target.path)
                    .map_err(|error| cannot_write(&target.path, error))?;
                target.temporary = None;
                target.made = false;
            }
        }
        targets.clear();
        Ok(())
    }
}

impl Drop for Files<'_> {
    fn drop(&mut self) {
        remove(&mut lock(&self.targets));
    }
}

fn lock(targets: &Mutex<Vec<Target>>) -> MutexGuard<'_, Vec<Target>> {
    targets.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Remove the files that this program made.
fn remove(targets: &mut Vec<Target>) {
    for target in targets.drain(..).filter(|target| target.made) {
        // The error that brought this about is the one to report.
        let _ = fs::remove_file(target.temporary.as_deref().unwrap_or(&target.path));
    }
}

fn came(signal: &str) -> String {
    format!("{signal} came")
}

/// Write every file, or none, as [`Files`] does. When one cannot be written for
/// its name alone, no other is opened.
pub(crate) fn write<T>(
    files: &[(PathBuf, T)],
    inputs: &[&Path],
    force: bool,
    write: impl Fn(&T, &mut dyn Write) -> Result<(), String>,
) -> Result<(), String> {
    for (path, _) in files {
        check(path, inputs, force)?;
    }
    let mut written = Files::new(inputs, force);
    for (path, contents) in files {
        written.add(path, |out| write(contents, out))?;
    }
    written.finish()
}

/// Open a file for what `path` is to hold, never one that exists
/// unless it is a device, a pipe or a standard stream. `temporary_names` has the
/// numbers of temporary files that this call has not tried.
fn open(
    path: &Path,
    force: bool,
    temporary_names: &mut impl Iterator<Item = u32>,
) -> Result<(File, Target), String> {
    let mut options = OpenOptions::new();
    options.write(true);
    let existing = if force { fs::metadata(path).ok() } else { None };
    let direct = match &existing {
        _ if force && device(path) => Some(options.open(path)),
        // The name leads to a file that this program was started with, such
        // as /dev/stdout, so replacing the name would not reach it.
        Some(metadata) if metadata.is_file() => standard_stream(metadata).map(Ok),
        Some(_) => Some(options.open(path)),
        None => None,
    };
    if let Some(file) = direct {
        let file = file.map_err(|error| cannot_write(path, error))?;
        let target = Target {
            path: path.to_owned(),
            temporary: None,
            made: false,
        };
        return Ok((file, target));
    }
    options.create_new(true);
    if !force {
        // Another program may have made the file since it was looked for.
        let file = options.open(path).map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists {
                exists(path)
            } else {
                cannot_write(path, error)
            }
        })?;
        let target = Target {
            path: path.to_owned(),
            temporary: None,
            made: true,
        };
        return Ok((file, target));
    }
    if existing.is_some() {
        private(&mut options);
    }
    for number in temporary_names {
        let name = format!(".emuella-j2k-{}-{number}.tmp", std::process::id());
        let temporary = path.with_file_name(name);
        let file = match options.open(&temporary) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(cannot_write(path, error)),
        };
        if let Some(metadata) = &existing
            && let Err(error) = keep_mode(&file, metadata)
        {
            // The first error is the one to report.
            let _ = fs::remove_file(temporary);
            return Err(cannot_write(path, error));
        }
        let target = Target {
            path: path.to_owned(),
            temporary: Some(temporary),
            made: true,
        };
        return Ok((file, target));
    }
    Err(cannot_write(
        path,
        "every name for a temporary file beside it is taken",
    ))
}

/// Whether `path` is the name of a device of Windows, such as `NUL`, which every
/// folder has and whose metadata cannot be read.
#[cfg(windows)]
fn device(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Ok(path) = std::path::absolute(path) else {
        return false;
    };
    let mut parts = path.components();
    let device = matches!(
        parts.next(),
        Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::DeviceNS(_))
    );
    // What follows is a file of a drive, or a pipe.
    device && !parts.any(|part| matches!(part, Component::Normal(_)))
}

/// Elsewhere the metadata tells.
#[cfg(not(windows))]
fn device(_: &Path) -> bool {
    false
}

/// The standard output or error stream, when it is the file of `metadata`. It
/// is written from where the stream stands, or at the end of one that appends.
#[cfg(unix)]
fn standard_stream(metadata: &fs::Metadata) -> Option<File> {
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    let (output, error) = (std::io::stdout(), std::io::stderr());
    [output.as_fd(), error.as_fd()]
        .into_iter()
        .filter_map(|stream| stream.try_clone_to_owned().ok())
        .map(File::from)
        .find(|stream| {
            stream.metadata().is_ok_and(|stream| {
                (stream.dev(), stream.ino()) == (metadata.dev(), metadata.ino())
            })
        })
}

#[cfg(not(unix))]
fn standard_stream(_: &fs::Metadata) -> Option<File> {
    None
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
fn keep_mode(file: &File, replaced: &fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = |metadata: &fs::Metadata| metadata.permissions().mode() & 0o777;
    // Some file systems have one mode for every file and take no other.
    if mode(&file.metadata()?) == mode(replaced) {
        return Ok(());
    }
    file.set_permissions(fs::Permissions::from_mode(mode(replaced)))
}

#[cfg(not(unix))]
fn keep_mode(_: &File, _: &fs::Metadata) -> std::io::Result<()> {
    Ok(())
}

fn cannot_write(path: &Path, error: impl std::fmt::Display) -> String {
    format!("cannot write {}: {error}", path.display())
}

fn exists(path: &Path) -> String {
    format!("{} exists; --force replaces it", path.display())
}

fn same_file(output: &Path, input: &Path) -> bool {
    match (output.canonicalize(), input.canonicalize()) {
        (Ok(output), Ok(input)) => output == input,
        _ => false,
    }
}
