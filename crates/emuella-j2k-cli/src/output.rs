//! The files that `decode`, `encode` and `fetch` write.

use crate::{say, signals};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

/// How long the program may take to say why it stops.
const LAST_WORDS: Duration = Duration::from_secs(1);
/// How soon a signal is seen.
const PAUSE: Duration = Duration::from_millis(50);

/// The lower-case extension of `path`.
pub(crate) fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

/// A file that this program made, and so removes when it cannot keep it.
struct Target {
    path: PathBuf,
    /// The file that holds the contents until `path` is replaced.
    temporary: Option<PathBuf>,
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
///
/// From the first of them on, a signal to interrupt, quit, end or hang up ends
/// the program only when they are all removed or all have their names. That holds
/// for one of these at a time, since none knows the files of another.
pub(crate) struct Files<'a> {
    inputs: &'a [&'a Path],
    force: bool,
    /// They are locked while one is made and while they are given their names or
    /// removed, so that a signal finds each either made and listed or not made.
    targets: Arc<Mutex<VecDeque<Target>>>,
    /// Whether signals are watched for.
    watched: bool,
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
            watched: false,
            temporary_names: 0..1 << 20,
        }
    }

    /// Have another thread end the program at a signal, since this one can be
    /// at work for long or wait for the reader of a pipe. A system that allows
    /// no more threads leaves signals to end the program as they would.
    fn watch(&mut self) {
        if self.watched {
            return;
        }
        self.watched = true;
        let targets = Arc::clone(&self.targets);
        let watch = move || {
            loop {
                if signals::caught().is_some() {
                    stop_at_a_signal(&mut lock(&targets));
                }
                thread::sleep(PAUSE);
            }
        };
        if thread::Builder::new().spawn(watch).is_ok() {
            signals::note(u32::MAX);
        }
    }

    /// Write one file. `write` puts the contents in it.
    pub(crate) fn add(
        &mut self,
        path: &Path,
        write: impl FnOnce(&mut dyn Write) -> Result<(), String>,
    ) -> Result<(), String> {
        check(path, self.inputs, self.force)?;
        self.watch();
        let existing = if self.force {
            fs::metadata(path).ok()
        } else {
            None
        };
        // This can wait for the reader of a pipe, so nothing is locked.
        let direct = if self.force {
            open_directly(path, existing.as_ref())?
        } else {
            None
        };
        let made = direct.is_none();
        let file = match direct {
            Some(file) => file,
            None => {
                let mut targets = lock(&self.targets);
                let names = self.force.then_some(&mut self.temporary_names);
                let (file, target) = create(path, existing.as_ref(), names, keep_mode)?;
                targets.push_back(target);
                file
            }
        };
        let mut out = BufWriter::new(file);
        write(&mut out).map_err(|error| cannot_write(path, error))?;
        out.flush().map_err(|error| cannot_write(path, error))?;
        if made {
            // The system can fail to store what it has accepted. This says so
            // while the old file is still there, and closing cannot.
            let stored = out.get_ref().sync_all();
            stored.map_err(|error| cannot_write(path, error))?;
        }
        Ok(())
    }

    /// Give every file its name. They are replaced one by one, so a failure
    /// leaves those before it replaced.
    pub(crate) fn finish(self) -> Result<(), String> {
        let mut targets = lock(&self.targets);
        stop_at_a_signal(&mut targets);
        while let Some(target) = targets.front() {
            if let Some(temporary) = &target.temporary {
                // Renaming replaces the name. What another name of the old
                // file holds, or a link led to, stays as it is.
                fs::rename(temporary, &target.path)
                    .map_err(|error| cannot_write(&target.path, error))?;
            }
            targets.pop_front();
        }
        Ok(())
    }
}

impl Drop for Files<'_> {
    fn drop(&mut self) {
        let mut targets = lock(&self.targets);
        // Whoever started the program must learn of a signal, even when it came
        // too late or an error came first: a shell ends its loop only then.
        stop_at_a_signal(&mut targets);
        remove(&mut targets);
    }
}

fn lock(targets: &Mutex<VecDeque<Target>>) -> MutexGuard<'_, VecDeque<Target>> {
    targets.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Remove the files that have no name yet.
fn remove(targets: &mut VecDeque<Target>) {
    for target in targets.drain(..) {
        // The error that brought this about is the one to report.
        let _ = fs::remove_file(target.temporary.unwrap_or(target.path));
    }
}

/// When a signal has come, remove the files that have no name yet and end the
/// program as the signal does. `targets` are locked to the end, so that no other
/// thread makes a file or gives one its name.
fn stop_at_a_signal(targets: &mut VecDeque<Target>) {
    let Some(signal) = signals::caught() else {
        return;
    };
    remove(targets);
    // Standard error may be a pipe without a reader.
    let (said, wait) = mpsc::channel();
    let words = thread::Builder::new().spawn(move || {
        say(&format!("{signal} came"));
        let _ = said.send(());
    });
    if words.is_ok() {
        let _ = wait.recv_timeout(LAST_WORDS);
    }
    signals::end()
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

/// Open what `path` leads to when it is written to as it stands: a device, a pipe
/// or a standard stream, and not a file, which is replaced. `existing` is what
/// the path leads to now.
fn open_directly(path: &Path, existing: Option<&fs::Metadata>) -> Result<Option<File>, String> {
    if !device(path) {
        match existing {
            // The name leads to a file that this program was started with, such
            // as /dev/stdout, so replacing the name would not reach it.
            Some(metadata) if metadata.is_file() => return Ok(standard_stream(metadata)),
            Some(_) => {}
            None => return Ok(None),
        }
    }
    let file = OpenOptions::new().write(true).open(path);
    file.map(Some).map_err(|error| cannot_write(path, error))
}

/// Make a file for what `path` is to hold, never one that exists. It has that
/// name at once when there are no `temporary_names`, the numbers of temporary
/// files that have not been tried. Otherwise it replaces `existing` later.
fn create(
    path: &Path,
    existing: Option<&fs::Metadata>,
    temporary_names: Option<&mut Range<u32>>,
    set_mode: impl FnOnce(&File, &fs::Metadata) -> std::io::Result<()>,
) -> Result<(File, Target), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    let Some(temporary_names) = temporary_names else {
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
        };
        return Ok((file, target));
    };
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
        if let Some(metadata) = existing
            && let Err(error) = set_mode(&file, metadata)
        {
            // The first error is the one to report.
            let _ = fs::remove_file(temporary);
            return Err(cannot_write(path, error));
        }
        let target = Target {
            path: path.to_owned(),
            temporary: Some(temporary),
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

#[cfg(all(test, unix))]
#[test]
fn a_replacement_is_private_before_it_takes_the_old_mode() {
    use std::os::unix::fs::PermissionsExt;
    let folder = std::env::temp_dir().join(format!("emuella-mode-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let path = folder.join("out");
    fs::write(&path, b"original").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
    let existing = fs::metadata(&path).unwrap();
    let mode = |file: &File| file.metadata().unwrap().permissions().mode() & 0o777;
    let mut names = 0..2;
    let (file, target) = create(&path, Some(&existing), Some(&mut names), |file, old| {
        assert_eq!(mode(file), 0o600);
        assert_eq!(file.metadata()?.len(), 0);
        keep_mode(file, old)
    })
    .unwrap();
    assert_eq!(mode(&file), 0o664);
    drop(file);
    fs::remove_file(target.temporary.unwrap()).unwrap();

    let failure = create(&path, Some(&existing), Some(&mut names), |file, _| {
        assert_eq!(mode(file), 0o600);
        Err(ErrorKind::PermissionDenied.into())
    });
    assert!(failure.is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    fs::remove_file(path).unwrap();
    fs::remove_dir(folder).unwrap(); // No temporary file survived the failure.
}
