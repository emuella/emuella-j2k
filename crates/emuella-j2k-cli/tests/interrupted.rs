//! Commands that are told to stop while they write. `fetch` and `serve` have
//! more tests of that beside their own.

#[allow(dead_code)]
mod common;

use common::{folder, succeed};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Whether anything that should come soon has not.
const LONG: Duration = Duration::from_secs(60);

/// A colour picture that takes a debug build some tenths of a second.
fn picture(folder: &Path, name: &str) {
    let (width, height) = (240, 180);
    let mut file = format!("P6\n{width} {height}\n255\n").into_bytes();
    for y in 0..height {
        for x in 0..width {
            file.extend([x * 3 + y, y * 5 + (x ^ y), x * y / 9 + x].map(|value| value as u8));
        }
    }
    fs::write(folder.join(name), file).unwrap();
}

/// Every file of a folder, and the names of the pipes in it.
fn contents(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let read = |name: String| {
        let path = folder.join(&name);
        let file = fs::metadata(&path).unwrap().is_file();
        let bytes = if file {
            fs::read(path).unwrap()
        } else {
            Vec::new()
        };
        (name, bytes)
    };
    common::names(folder).into_iter().map(read).collect()
}

/// A command that is under way. It is ended when it is dropped.
struct Started(Child);

impl Started {
    fn new(command: &mut Command, folder: &Path) -> Self {
        let command = command.current_dir(folder).stderr(Stdio::piped());
        Self(command.spawn().unwrap())
    }

    /// Wait until the folder has more files than the `count` that it had.
    fn wait_for_a_file(&mut self, folder: &Path, count: usize) {
        let deadline = Instant::now() + LONG;
        while common::names(folder).len() == count {
            assert!(self.0.try_wait().unwrap().is_none(), "it has ended");
            assert!(Instant::now() < deadline, "it makes no file");
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Wait for the end, and return how it ended and what it said.
    fn end(mut self) -> (ExitStatus, String) {
        let deadline = Instant::now() + LONG;
        let status = loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "it goes on");
            thread::sleep(Duration::from_millis(1));
        };
        let mut errors = String::new();
        let mut from = self.0.stderr.take().unwrap();
        from.read_to_string(&mut errors).unwrap();
        (status, errors)
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use common::grey_profile;
    use std::os::unix::process::ExitStatusExt;

    #[allow(dead_code)]
    mod movies {
        use emuella_j2k_core as emuella_j2k;
        include!("../../emuella-j2k-test-support/examples/support/movies.rs");
    }

    const SIGNALS: [(&str, i32); 4] = [("HUP", 1), ("INT", 2), ("QUIT", 3), ("TERM", 15)];

    /// Start a command that leaves no core file when SIGQUIT ends it.
    fn start(folder: &Path, line: &str) -> Started {
        let alone = "ulimit -c 0; exec \"$0\" \"$@\"";
        let mut command = Command::new("sh");
        command.args(["-c", alone, env!("CARGO_BIN_EXE_emuella-j2k")]);
        Started::new(command.args(line.split_whitespace()), folder)
    }

    impl Started {
        fn signal(&self, name: &str) {
            let id = self.0.id().to_string();
            let sent = Command::new("kill").args(["-s", name, &id]).status();
            assert!(sent.unwrap().success());
        }
    }

    fn pipe(folder: &Path, name: &str) {
        let made = Command::new("mkfifo").arg(folder.join(name)).status();
        assert!(made.unwrap().success());
    }

    /// Each of these has written a file when a pipe holds it up for good.
    #[test]
    fn a_command_that_is_held_up_removes_what_it_wrote_and_ends_as_the_signal_does() {
        let folder = folder("interrupted-held");
        picture(&folder, "in.ppm");
        succeed(&folder, "encode in.ppm in.jp2");
        succeed(&folder, "encode in.ppm in.ppm in.mj2 --frame-rate 25");
        succeed(&folder, "encode in.ppm in.ppm in.jpx --time 40");
        for name in ["old.mj2", "set_0.pgx", "movie_0.png", "slides_0.png"] {
            fs::write(folder.join(name), "old").unwrap();
        }
        for name in ["in.pipe", "set_1.pgx", "movie_1.png", "slides_1.png"] {
            pipe(&folder, name);
        }
        let before = contents(&folder);
        for line in [
            "encode in.ppm in.pipe new.mj2 --frame-rate 25",
            "encode in.ppm in.pipe old.mj2 --frame-rate 25 --force",
            "decode in.jp2 set.pgx --force",
            "decode in.mj2 movie.png --track 1 --frame all --force",
            "decode in.jpx slides.png --frame all --force",
        ] {
            for (name, number) in SIGNALS {
                let mut program = start(&folder, line);
                program.wait_for_a_file(&folder, before.len());
                program.signal(name);
                let (status, errors) = program.end();
                assert_eq!(errors, format!("emuella-j2k: SIG{name} came\n"), "{line}");
                assert_eq!(status.signal(), Some(number), "{line}");
                assert_eq!(contents(&folder), before, "{line}, SIG{name}");
            }
        }
    }

    /// A signal at any moment leaves the whole new file, or what was there.
    #[test]
    fn a_command_that_is_interrupted_leaves_a_whole_file_or_none() {
        let folder = folder("interrupted-anywhere");
        picture(&folder, "in.ppm");
        succeed(&folder, "encode in.ppm in.jp2");
        let films = movies::movie_fixtures(&grey_profile());
        let film = films.iter().find(|film| film.name == "film").unwrap();
        fs::write(folder.join("in.mj2"), &film.bytes).unwrap();
        for (line, extension) in [
            ("encode in.ppm", "j2k"),
            ("encode in.ppm", "jpx"),
            ("encode in.ppm --frame-rate 25", "mj2"),
            ("decode in.jp2", "ppm"),
            ("decode in.jp2", "png"),
            ("decode in.mj2 --track 2", "pcm"),
        ] {
            let started = Instant::now();
            succeed(&folder, &format!("{line} same.{extension}"));
            let whole = started.elapsed();
            let same = fs::read(folder.join(format!("same.{extension}"))).unwrap();
            for (output, rest) in [("new", ""), ("old", "--force")] {
                let output = format!("{output}.{extension}");
                let path = folder.join(&output);
                if !rest.is_empty() {
                    fs::write(&path, "old").unwrap();
                }
                let before = contents(&folder);
                // The end, where the writing is, has most of the moments.
                for (moment, (name, number)) in [50, 80, 90, 95, 98, 100, 105, 110]
                    .into_iter()
                    .zip(SIGNALS.into_iter().cycle())
                {
                    let program = start(&folder, &format!("{line} {output} {rest}"));
                    thread::sleep(whole * moment / 100);
                    program.signal(name);
                    let (status, errors) = program.end();
                    if status.success() {
                        assert_eq!(fs::read(&path).unwrap(), same, "{line}");
                        if rest.is_empty() {
                            fs::remove_file(&path).unwrap();
                        } else {
                            fs::write(&path, "old").unwrap();
                        }
                    } else {
                        assert_eq!(status.signal(), Some(number), "{line}: {errors}");
                        // It may have come between the naming and the end.
                        if fs::read(&path).is_ok_and(|bytes| bytes == same) {
                            fs::remove_file(&path).unwrap();
                            if !rest.is_empty() {
                                fs::write(&path, "old").unwrap();
                            }
                        }
                    }
                    assert_eq!(contents(&folder), before, "{line} {rest}, {moment}%");
                }
            }
        }
    }

    /// `nohup` and the background of a script have signals ignored.
    #[test]
    fn a_signal_that_is_ignored_from_the_start_stays_ignored() {
        let folder = folder("interrupted-ignored");
        picture(&folder, "in.ppm");
        pipe(&folder, "in.pipe");
        let before = contents(&folder);
        let line = "trap '' HUP INT; \
                    exec \"$0\" encode in.ppm in.pipe new.mj2 --frame-rate 25";
        let mut command = Command::new("sh");
        command.args(["-c", line, env!("CARGO_BIN_EXE_emuella-j2k")]);
        let mut program = Started::new(&mut command, &folder);
        program.wait_for_a_file(&folder, before.len());
        program.signal("HUP");
        program.signal("INT");
        thread::sleep(Duration::from_millis(300));
        assert!(program.0.try_wait().unwrap().is_none());
        fs::write(
            folder.join("in.pipe"),
            fs::read(folder.join("in.ppm")).unwrap(),
        )
        .unwrap();
        let (status, errors) = program.end();
        assert!(status.success(), "{errors}");
        succeed(&folder, "decode new.mj2 last.ppm --track 1 --frame 1");
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::windows::process::CommandExt;

    const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
    const CTRL_BREAK_EVENT: u32 = 1;
    /// How a program ends that has no handler for it.
    const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AllocConsole() -> i32;
        fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
    }

    /// Start a command in a group of its own, which alone gets its events. They
    /// reach only programs of the same console, so there must be one.
    fn start(folder: &Path, line: &str) -> Started {
        // SAFETY: It has no arguments, and fails when there is a console.
        unsafe { AllocConsole() };
        let mut command = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"));
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        command.stdin(Stdio::piped());
        Started::new(command.args(line.split_whitespace()), folder)
    }

    impl Started {
        /// Ctrl+C is ignored in a new group, and goes the same way.
        fn interrupt(&self) {
            // SAFETY: Both are numbers.
            let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, self.0.id()) };
            assert_ne!(sent, 0, "{}", std::io::Error::last_os_error());
        }
    }

    #[test]
    fn an_interrupted_movie_leaves_no_new_file() {
        let folder = folder("interrupted-movie");
        picture(&folder, "in.ppm");
        fs::write(folder.join("old.mj2"), "old").unwrap();
        let before = contents(&folder);
        // It would take a minute, and writes from the start.
        let frames = "in.ppm ".repeat(1000);
        for rest in ["new.mj2", "old.mj2 --force"] {
            let line = format!("encode --frame-rate 25 {frames} {rest}");
            let mut program = start(&folder, &line);
            program.wait_for_a_file(&folder, before.len());
            program.interrupt();
            let (status, errors) = program.end();
            assert_eq!(errors, "emuella-j2k: CTRL_BREAK_EVENT came\n");
            assert_eq!(status.code(), Some(STATUS_CONTROL_C_EXIT.cast_signed()));
            assert_eq!(contents(&folder), before, "{rest}");
        }
    }

    #[test]
    fn an_interrupted_server_stops_in_good_order() {
        let folder = folder("interrupted-server");
        picture(&folder, "in.ppm");
        succeed(&folder, "encode in.ppm in.jp2");
        let mut program = start(&folder, "serve in.jp2");
        let mut errors = BufReader::new(program.0.stderr.take().unwrap());
        let mut line = String::new();
        while !line.contains("listening on") {
            line.clear();
            assert_ne!(errors.read_line(&mut line).unwrap(), 0);
        }
        program.interrupt();
        let mut last = String::new();
        errors.read_to_string(&mut last).unwrap();
        assert!(last.contains("as CTRL_BREAK_EVENT came"), "{last}");
        assert!(program.0.wait().unwrap().success());
    }
}
