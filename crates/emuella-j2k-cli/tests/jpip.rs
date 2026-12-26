//! `serve` and `fetch` against each other on the loopback interface, and what
//! either refuses.

#[allow(dead_code)]
mod common;
#[path = "../../emuella-jpip-http/tests/common/listener.rs"]
mod listener;

use common::{fail, folder, grey_profile, names, program, succeed};
use emuella_jpip::{BinKey, DataMessage, EndReason, encode_end, encode_message};
use listener::Listener;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(unix)]
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[allow(dead_code)]
mod capi {
    use emuella_j2k_core as emuella_j2k;
    include!("../../emuella-j2k-capi/tests/native/jpx_fixtures.rs");
}

/// A `serve` that this test started. It is stopped when it is dropped.
struct Served {
    program: Child,
    input: Option<ChildStdin>,
    errors: BufReader<ChildStderr>,
    /// What it said until it listened, or until it ended.
    told: Vec<String>,
}

impl Served {
    fn start(folder: &Path, line: &str) -> Self {
        Self::start_with(folder, line, Stdio::piped())
    }

    fn start_with(folder: &Path, line: &str, input: Stdio) -> Self {
        let mut program = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
            .arg("serve")
            .args(line.split_whitespace())
            .current_dir(folder)
            .stdin(input)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut errors = BufReader::new(program.stderr.take().unwrap());
        let mut told = Vec::new();
        loop {
            let mut line = String::new();
            assert_ne!(errors.read_line(&mut line).unwrap(), 0, "{told:?}");
            told.push(line.trim_end().to_owned());
            if line.contains(" listening on ") {
                break;
            }
        }
        Self {
            input: program.stdin.take(),
            program,
            errors,
            told,
        }
    }

    /// The URLs of the images, in the order in which they are offered.
    fn urls(&self) -> Vec<String> {
        let words = self.told.iter().flat_map(|line| line.split(' '));
        let urls = words.filter(|word| word.starts_with("http://"));
        urls.map(str::to_owned).collect()
    }

    /// The only image.
    fn url(&self) -> String {
        let [url] = <[String; 1]>::try_from(self.urls()).unwrap();
        url
    }

    fn address(&self) -> SocketAddr {
        let url = &self.urls()[0];
        url.split('/').nth(2).unwrap().parse().unwrap()
    }

    /// Wait for the end, and return how it ended and its last words.
    fn end(mut self) -> (ExitStatus, String) {
        let deadline = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = self.program.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "the server goes on");
            thread::sleep(Duration::from_millis(5));
        };
        let mut rest = String::new();
        self.errors.read_to_string(&mut rest).unwrap();
        (status, rest)
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        // It has ended already unless the test failed or is done with it.
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}

#[cfg(unix)]
fn signal(name: &str, program: &Child) {
    let id = program.id().to_string();
    let sent = Command::new("kill").args(["-s", name, &id]).status();
    assert!(sent.unwrap().success());
}

const WIDTH: usize = 90;
const HEIGHT: usize = 70;

/// A colour picture in which every place, size and component differs.
fn picture(folder: &Path, name: &str, width: usize, height: usize) {
    let mut file = format!("P6\n{width} {height}\n255\n").into_bytes();
    for y in 0..height {
        for x in 0..width {
            file.extend([x * 3 + y, y * 5 + (x ^ y), x * y / 9 + x].map(|value| value as u8));
        }
    }
    fs::write(folder.join(name), file).unwrap();
}

/// `image.jp2` in tiles, precincts and layers, away from the origin of its grid.
fn image(folder: &Path) {
    picture(folder, "in.ppm", WIDTH, HEIGHT);
    let line = "encode in.ppm image.jp2 --origin 5,9 --tile-origin 1,2 --tile-size 47x41 \
                --levels 3 --code-block 8x8 --precincts 16x16 --passes 3,8,all";
    succeed(folder, line);
}

/// Fetch without a refusal, and return what was told on the way.
fn fetch(folder: &Path, line: &str) -> String {
    let output = program(folder, &format!("fetch {line}"));
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{line}: {errors}");
    assert!(output.stdout.is_empty(), "{line}");
    errors
}

/// The bytes that came, by the last line that tells it.
fn received(errors: &str) -> u64 {
    let line = errors.lines().rfind(|line| line.contains(" received "));
    line.unwrap().split(' ').nth(2).unwrap().parse().unwrap()
}

/// Every file of a folder.
fn contents(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let read = |name: String| {
        let bytes = fs::read(folder.join(&name)).unwrap();
        (name, bytes)
    };
    names(folder).into_iter().map(read).collect()
}

#[test]
fn a_fetched_window_is_the_picture_that_decode_gives_of_the_file() {
    let folder = folder("jpip-windows");
    image(&folder);
    let server = Served::start(&folder, "image.jp2");
    let url = server.url();
    let whole = fs::read(folder.join("image.jp2")).unwrap();
    let mut most = 0;
    for (number, options) in [
        "x.ppm",
        "x.png --reduce 2",
        "x.ppm --region 30,20,25,17",
        "x.ppm --region 41,31,1,1",
        "x.ppm --region 3,1,51,60 --reduce 1",
        "x.ppm --region 61,33,29,37 --reduce 3",
        "x.ppm --layers 1",
        "x.ppm --layers 2 --region 0,0,20,20",
        "x.pgm --components 1",
        "x.pgx --components 2,0 --region 7,40,30,30 --reduce 1",
        "x.pgx --components all",
    ]
    .into_iter()
    .enumerate()
    {
        let decoded = folder.join(format!("decoded-{number}"));
        fs::create_dir(&decoded).unwrap();
        succeed(&decoded, &format!("decode ../image.jp2 {options}"));
        for stream in ["jpp", "jpt"] {
            let fetched = folder.join(format!("fetched-{number}-{stream}"));
            fs::create_dir(&fetched).unwrap();
            let line = format!("{url} --stream {stream} --save ../saved.jp2 --force {options}");
            let errors = fetch(&fetched, &line);
            assert_eq!(contents(&fetched), contents(&decoded), "{line}\n{errors}");
            assert!(!errors.contains("another window"), "{errors}");
            if number == 0 {
                most = received(&errors);
                assert!(errors.contains("all data of the image"), "{errors}");
                let saved = fs::read(folder.join("saved.jp2")).unwrap();
                assert!(saved == whole, "{stream}");
            } else if stream == "jpp" && !options.contains("--components") {
                // Its component transform needs all three.
                assert!(received(&errors) < most, "{line}\n{errors}");
            }
            // The file has what the picture needs.
            let again = folder.join(format!("again-{number}-{stream}"));
            fs::create_dir(&again).unwrap();
            succeed(&again, &format!("decode ../saved.jp2 {options}"));
            assert_eq!(contents(&again), contents(&decoded), "{line}");
        }
    }
    // The whole again, in small steps, without a picture.
    let errors = fetch(&folder, &format!("{url} --save steps.jp2 --step 1024"));
    assert!(errors.matches(" received ").count() > 5, "{errors}");
    succeed(&folder, "decode steps.jp2 steps.ppm");
    assert_eq!(
        fs::read(folder.join("steps.ppm")).unwrap(),
        contents(&folder.join("decoded-0"))[0].1
    );
    assert_eq!(fs::read(folder.join("image.jp2")).unwrap(), whole);
}

/// Samples of components with fewer of them than the grid has places.
#[test]
fn components_of_other_sizes_are_fetched_where_the_region_has_them() {
    let folder = folder("jpip-subsampled");
    let plane = |width: usize, height: usize, seed: usize| {
        let mut file = format!("PG ML +8 {width} {height}\n").into_bytes();
        file.extend((0..width * height).map(|at| (at * seed + at / width * 5) as u8));
        file
    };
    fs::write(folder.join("y.pgx"), plane(64, 50, 3)).unwrap();
    fs::write(folder.join("cb.pgx"), plane(32, 25, 7)).unwrap();
    fs::write(folder.join("cr.pgx"), plane(32, 25, 11)).unwrap();
    let line = "encode --color sycc --separation 1x1,2x2,2x2 --levels 2 \
                --code-block 8x8 --precincts 8x8 y.pgx cb.pgx cr.pgx image.jp2";
    succeed(&folder, line);
    let server = Served::start(&folder, "image.jp2");
    let url = server.url();
    for (number, options) in [
        "--components all",
        "--components all --region 21,13,20,15",
        "--components 0,2 --region 32,16,1,1",
        "--components 1,2 --region 9,8,13,30 --reduce 1",
        "--components 2 --region 5,6,7,8 --reduce 2",
    ]
    .into_iter()
    .enumerate()
    {
        let decoded = folder.join(format!("decoded-{number}"));
        let fetched = folder.join(format!("fetched-{number}"));
        fs::create_dir(&decoded).unwrap();
        fs::create_dir(&fetched).unwrap();
        succeed(&decoded, &format!("decode ../image.jp2 x.pgx {options}"));
        fetch(&fetched, &format!("{url} x.pgx {options}"));
        assert_eq!(contents(&fetched), contents(&decoded), "{options}");
    }
}

/// The server has one codestream of a file, so it offers a JPX file only when
/// that is all that the file is.
#[test]
fn a_jpx_file_is_offered_when_it_is_a_jp2_file_too() {
    let folder = folder("jpip-jpx");
    let shelf = folder.join("shelf");
    fs::create_dir(&shelf).unwrap();
    for fixture in capi::jpx_fixtures(&grey_profile()) {
        let name = format!("{}.jpx", fixture.name);
        fs::write(shelf.join(name), &fixture.bytes).unwrap();
    }
    let server = Served::start(&folder, "shelf");
    let (mut offered, all) = (0, names(&shelf));
    for name in &all {
        let left_out = |line: &&String| line.contains(" left out ") && line.contains(name.as_str());
        let url = format!("http://{}/{name}", server.address());
        if server.told.iter().any(|line| left_out(&line)) {
            assert!(!server.urls().contains(&url), "{name}");
            fail(&folder, &format!("fetch {url} --save no.jpx"));
            continue;
        }
        offered += 1;
        assert!(server.urls().contains(&url), "{name}");
        fetch(&folder, &format!("{url} {name}.png"));
        succeed(&folder, &format!("decode shelf/{name} same.png --force"));
        let read = |name: &str| fs::read(folder.join(name)).unwrap();
        assert_eq!(read(&format!("{name}.png")), read("same.png"), "{name}");
    }
    assert!(offered > 0 && offered < all.len(), "{offered} of {all:?}");
    assert!(!folder.join("no.jpx").exists());
}

/// A movie that lists the brand of a JP2 file and has an image as one, at its
/// end. The mark of its media stays as it is, and so do its frames.
fn movie_with_image(movie: &[u8], image: &[u8]) -> Vec<u8> {
    let found = |file: &[u8], kind: &[u8]| file.windows(4).position(|four| four == kind).unwrap();
    let brands = found(movie, b"ftyp") - 4;
    let end = brands + usize::from(movie[brands + 3]);
    let mut file = [&movie[..end], b"jp2 ", &movie[end..]].concat();
    file[brands + 3] += 4;
    // Every chunk begins four bytes later.
    let table = found(&file, b"stco") + 8;
    let entries = u32::from_be_bytes(file[table..table + 4].try_into().unwrap());
    for one in 1..=entries as usize {
        let at = &mut file[table + 4 * one..][..4];
        let place = u32::from_be_bytes((&*at).try_into().unwrap()) + 4;
        at.copy_from_slice(&place.to_be_bytes());
    }
    file.extend(&image[found(image, b"jp2h") - 4..]);
    file
}

/// JPX and Motion JPEG 2000 files are named as what they are, unless they are
/// JP2 files too. What is fetched is then what `decode` gives without an option
/// for the other kind.
#[test]
fn layers_and_movies_are_not_served_but_an_image_beside_them_is() {
    let folder = folder("jpip-kinds");
    image(&folder);
    picture(&folder, "other.ppm", WIDTH, HEIGHT);
    let shelf = folder.join("shelf");
    fs::create_dir(&shelf).unwrap();
    for line in [
        "in.ppm shelf/one.jpx",
        "in.ppm other.ppm shelf/two.jpx --baseline",
        "in.ppm other.ppm shelf/film.mj2 --frame-rate 25",
        "in.ppm shelf/still.mjp2 --frame-rate 25",
    ] {
        succeed(&folder, &format!("encode {line}"));
    }
    // The name of a file does not tell what it is.
    fs::copy(shelf.join("film.mj2"), shelf.join("named.jp2")).unwrap();
    let read = |name: &str| fs::read(folder.join(name)).unwrap();
    let both = movie_with_image(&read("shelf/film.mj2"), &read("image.jp2"));
    fs::write(shelf.join("both.mj2"), both).unwrap();
    succeed(&folder, "info --mj2 shelf/both.mj2");
    succeed(&folder, "decode shelf/both.mj2 f.ppm --track 1 --frame 1");
    assert_eq!(read("f.ppm"), read("in.ppm"));

    let server = Served::start(&folder, "shelf");
    assert_eq!(server.urls().len(), 1, "{:?}", server.told);
    for (name, kind) in [
        ("one.jpx", "a JPX file"),
        ("two.jpx", "a JPX file"),
        ("film.mj2", "a Motion JPEG 2000 file"),
        ("still.mjp2", "a Motion JPEG 2000 file"),
        ("named.jp2", "a Motion JPEG 2000 file"),
    ] {
        let message = format!("{name}\": it is {kind} and not a JP2 file too");
        let told = |line: &String| line.contains(" left out ") && line.contains(&message);
        assert!(server.told.iter().any(told), "{name}: {:?}", server.told);
        let errors = fail(&folder, &format!("serve shelf/{name}"));
        assert!(errors.contains(&message), "{errors}");
    }

    let url = server.url();
    let errors = fetch(&folder, &format!("{url} b.png --save r.mj2"));
    succeed(&folder, "decode shelf/both.mj2 same.png");
    assert_eq!(read("b.png"), read("same.png"));
    // The movie is left out of the file, since its places would be wrong.
    assert!(errors.contains(", and lacks "), "{errors}");
    assert!(!read("r.mj2").windows(4).any(|four| four == b"moov"));
    fail(&folder, "info --mj2 r.mj2");
    succeed(&folder, "decode r.mj2 r.png");
    assert_eq!(read("r.png"), read("same.png"));
}

/// The channels of a picture are those that `decode` gives.
#[test]
fn fetched_channels_are_those_of_decode() {
    let folder = folder("jpip-channels");
    image(&folder);
    succeed(&folder, "decode image.jp2 in.pgx --components all");
    for line in [
        "in_0.pgx in_1.pgx alpha.jp2 --color grayscale --channels 0=color:1,1=opacity",
        "in_0.pgx in_1.pgx in_2.pgx turned.jp2 --color srgb \
         --channels 0=color:3,1=color:1,2=color:2",
        "in_0.pgx in_1.pgx in_2.pgx spare.jp2 --color grayscale \
         --channels 0=color:1,1=opacity,2=unspecified",
    ] {
        succeed(&folder, &format!("encode {line}"));
    }
    let server = Served::start(&folder, "alpha.jp2 turned.jp2 spare.jp2");
    let base = format!("http://{}", server.address());
    let mut written = 0;
    for name in ["alpha.jp2", "turned.jp2", "spare.jp2"] {
        for picture in ["png", "pgx", "ppm", "png --components all"] {
            let line = |input: &str, stem: &str| format!("{input} {stem}.{picture} --force");
            let decoded = program(&folder, &format!("decode {}", line(name, "d")));
            let fetched = format!("fetch {}", line(&format!("{base}/{name}"), "f"));
            let fetched = program(&folder, &fetched);
            assert_eq!(
                fetched.status.code(),
                decoded.status.code(),
                "{name} {picture}"
            );
            for file in names(&folder) {
                if let Some(rest) = file.strip_prefix("d.").or(file.strip_prefix("d_")) {
                    let same = format!("f{}{rest}", &file[1..2]);
                    let read = |name: &str| fs::read(folder.join(name)).unwrap();
                    assert_eq!(read(&same), read(&file), "{name} {picture}");
                    fs::remove_file(folder.join(same)).unwrap();
                    fs::remove_file(folder.join(&file)).unwrap();
                    written += 1;
                }
            }
            assert!(!names(&folder).iter().any(|name| name.starts_with("f.")));
        }
    }
    assert!(written > 6, "{written}");
}

/// Another server may offer a JPX file that is no JP2 file. It has no picture
/// here, but can be saved.
#[test]
fn a_jpx_file_of_another_server_is_saved_and_not_shown() {
    let folder = folder("jpip-other-server");
    image(&folder);
    succeed(&folder, "encode in.ppm one.jpx");
    let file = fs::read(folder.join("one.jpx")).unwrap();
    let place = |mark: [u8; 2]| file.windows(2).position(|two| two == mark).unwrap();
    let headers = file[place([0xff, 0x4f])..place([0xff, 0x90])].to_vec();
    let mut body = Vec::new();
    // Metadata-bin 0 has every box as it is, and the other has the main header.
    for (class, bytes) in [(8, &file), (6, &headers)] {
        let message = DataMessage {
            key: BinKey { class, id: 0 },
            offset: 0,
            final_bin: true,
            auxiliary: None,
            bytes,
        };
        body.extend(encode_message(message).unwrap());
    }
    body.extend(encode_end(EndReason::WindowDone.code()));
    let server = Listener::start(move |_, mut client| {
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: image/jpp-stream\r\nJPIP-tid: a\r\n\
             Content-Length: {}\r\n\r\n",
            body.len()
        );
        // The program has ended when its connection closes.
        while let Ok(1..) = client.read(&mut [0; 4096]) {
            if client
                .write_all(&[head.as_bytes(), &body].concat())
                .is_err()
            {
                break;
            }
        }
    });
    let url = format!("http://{}/a.jpx", server.address);
    let errors = fail(&folder, &format!("fetch {url} x.png --save x.jpx"));
    assert!(errors.contains("--save without a PICTURE"), "{errors}");
    assert!(!names(&folder).iter().any(|name| name.starts_with('x')));
    fetch(&folder, &format!("{url} --save x.jpx"));
    assert_eq!(fs::read(folder.join("x.jpx")).unwrap(), file);
}

/// An empty cache and a server that claims discovery is complete. No image
/// data should be requested to guess the missing size, even with room for it.
#[test]
fn fetch_refuses_discovery_without_the_main_header() {
    let folder = folder("jpip-no-header");
    let reply = b"HTTP/1.1 200 OK\r\nContent-Type: image/jpp-stream\r\nJPIP-tid: a\r\n\
                  Connection: close\r\nContent-Length: 3\r\n\r\n\x00\x02\x00";
    for budget in ["", "--max-bytes 0"] {
        let (sent, requests) = std::sync::mpsc::channel();
        let server = Listener::start(move |_, mut client| {
            let mut lines = BufReader::new(&client).lines();
            sent.send(lines.next().unwrap().unwrap()).unwrap();
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            client.write_all(reply).unwrap();
        });
        let url = format!("http://{}/image.jpc", server.address);
        let line = format!("fetch {url} a.pgm --save a.jpc --step 1024 --max-time 5 {budget}");
        let errors = fail(&folder, &line);
        drop(server);
        let requests: Vec<_> = requests.into_iter().collect();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].contains("len=1024"));
        assert!(!requests[0].contains("fsiz="));
        assert!(
            errors.contains("the server did not send the size"),
            "{errors}"
        );
        assert_eq!(received(&errors), reply.len() as u64);
        assert!(names(&folder).is_empty());
    }
}

#[test]
fn a_part_that_is_saved_says_what_it_lacks() {
    let folder = folder("jpip-parts");
    image(&folder);
    let server = Served::start(&folder, "image.jp2");
    let url = server.url();
    let errors = fetch(&folder, &format!("{url} --save r.jp2 --region 0,0,9,9"));
    let told = errors.lines().last().unwrap();
    assert!(told.contains(r#"wrote "r.jp2", which has "#), "{errors}");
    assert!(told.contains(" of "), "{errors}");
    assert!(told.ends_with(" packets"), "{errors}");
    // As much as fits, and a picture of it.
    let line = format!("{url} --save m.jp2 m.ppm --max-bytes 9000 --step 4000");
    let errors = fetch(&folder, &line);
    assert!(errors.contains("stopped at --max-bytes"), "{errors}");
    assert!((2000..10_000).contains(&received(&errors)), "{errors}");
    succeed(&folder, "decode m.jp2 same.ppm");
    let read = |name: &str| fs::read(folder.join(name)).unwrap();
    assert_eq!(read("m.ppm"), read("same.ppm"));
    assert_eq!(read("m.ppm").len(), read("in.ppm").len());
    assert_ne!(read("m.ppm"), read("in.ppm"));
    // Without a component transform, one component comes alone.
    let line = "encode in.ppm apart.jp2 --component-transform off --levels 2";
    succeed(&folder, line);
    let server_apart = Served::start(&folder, "apart.jp2");
    let apart = server_apart.url();
    let most = received(&fetch(&folder, &format!("{} a.ppm", apart)));
    let one = received(&fetch(&folder, &format!("{} 1.pgm --components 1", apart)));
    assert!(one * 3 < most * 2, "{one} of {most}");
    succeed(&folder, "decode apart.jp2 2.pgm --components 1");
    assert_eq!(read("1.pgm"), read("2.pgm"));
    // The headers come in any case.
    let errors = fetch(&folder, &format!("{url} n.ppm --max-bytes 0"));
    assert!(errors.contains("stopped at --max-bytes"), "{errors}");
    assert_eq!(read("n.ppm").len(), read("in.ppm").len());
}

#[test]
fn a_directory_gives_its_images_by_their_names_alone() {
    let folder = folder("jpip-directory");
    image(&folder);
    let shelf = folder.join("shelf");
    fs::create_dir(&shelf).unwrap();
    fs::create_dir(shelf.join("inner.jp2")).unwrap();
    let copy = |name: &str| fs::copy(folder.join("image.jp2"), shelf.join(name)).unwrap();
    copy("b.JP2");
    // Windows has no question mark in a name.
    let (mark, encoded) = if cfg!(windows) {
        ("", "")
    } else {
        ("?", "%3F")
    };
    copy(&format!("a 1%+\u{e9}#{mark}.jp2"));
    copy(".hidden.jp2");
    copy("notes.txt");
    fs::write(shelf.join("damaged.jp2"), "none").unwrap();
    let linked = usize::from(cfg!(unix));
    #[cfg(unix)]
    std::os::unix::fs::symlink("../image.jp2", shelf.join("link.jp2")).unwrap();
    let server = Served::start(&folder, "shelf");
    let urls = server.urls();
    let at = server.address();
    assert_eq!(
        urls,
        [
            format!("http://{at}/a%201%25%2B%C3%A9%23{encoded}.jp2"),
            format!("http://{at}/b.JP2"),
        ]
    );
    let left_out = |name: &str| {
        let told = server.told.iter();
        told.filter(|line| line.contains(" left out ") && line.contains(name))
            .count()
    };
    assert_eq!(left_out(""), 1 + linked, "{:?}", server.told);
    assert_eq!(left_out("damaged.jp2"), 1);
    assert_eq!(left_out("link.jp2"), linked);
    for (number, url) in urls.iter().enumerate() {
        fetch(&folder, &format!("{url} --save {number}.jp2"));
        fetch(&folder, &format!("{url} {number}.ppm"));
        succeed(&folder, &format!("decode {number}.jp2 {number}-saved.ppm"));
        let read = |name: String| fs::read(folder.join(name)).unwrap();
        assert_eq!(read(format!("{number}.ppm")), read("in.ppm".to_owned()));
        assert_eq!(
            read(format!("{number}.ppm")),
            read(format!("{number}-saved.ppm"))
        );
    }
    // Nothing else has a name, whatever a request says of paths.
    let before = names(&folder);
    let full = folder.join("image.jp2");
    let full = full.to_str().unwrap().replace('\\', "/");
    let full = format!("/{}", full.trim_start_matches('/'));
    for path in [
        "/",
        "/image.jp2",
        "/../image.jp2",
        "/%2e%2e/image.jp2",
        "/..%2Fimage.jp2",
        "/shelf/b.JP2",
        "/./b.JP2",
        "/b.jp2",
        "/b.JP2/",
        "/.hidden.jp2",
        "/notes.txt",
        "/damaged.jp2",
        "/link.jp2",
        "/inner.jp2",
        &full,
        &format!("/{full}"),
    ] {
        let errors = fail(&folder, &format!("fetch http://{at}{path} --save no.jp2"));
        assert!(errors.contains("answered 404"), "{path}: {errors}");
    }
    assert_eq!(names(&folder), before);
}

#[test]
fn serve_ends_with_its_input() {
    let folder = folder("jpip-input");
    image(&folder);
    let mut server = Served::start(&folder, "image.jp2");
    assert!(server.address().ip().is_loopback());
    // A line is no end, and neither is a client that stays.
    server.input.as_mut().unwrap().write_all(b"\n").unwrap();
    fetch(&folder, &format!("{} --save one.jp2", server.url()));
    let _stays = TcpStream::connect(server.address()).unwrap();
    assert!(server.program.try_wait().unwrap().is_none());
    server.input = None;
    let at = server.address();
    let (status, last) = server.end();
    assert!(status.success(), "{last}");
    assert!(last.contains("standard input ended"), "{last}");
    assert!(TcpStream::connect(at).is_err());
}

/// Someone else who has the same input can make it one that does not wait.
#[cfg(unix)]
#[test]
fn serve_goes_on_while_its_input_has_nothing() {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    let folder = folder("jpip-no-wait");
    image(&folder);
    let (mine, input) = UnixStream::pair().unwrap();
    input.set_nonblocking(true).unwrap();
    let mut server = Served::start_with(&folder, "image.jp2", OwnedFd::from(input).into());
    thread::sleep(Duration::from_millis(500));
    assert!(server.program.try_wait().unwrap().is_none());
    fetch(&folder, &format!("{} --save x.jp2", server.url()));
    drop(mine);
    let (status, last) = server.end();
    assert!(status.success(), "{last}");
    assert!(last.contains("standard input ended"), "{last}");
}

#[cfg(unix)]
#[test]
fn serve_ends_at_a_signal() {
    let folder = folder("jpip-signals");
    image(&folder);
    for name in ["INT", "TERM", "HUP", "QUIT"] {
        for options in ["", "--ignore-input"] {
            let mut server = Served::start(&folder, &format!("image.jp2 {options}"));
            if !options.is_empty() {
                server.input = None;
                thread::sleep(Duration::from_millis(300));
            }
            fetch(&folder, &format!("{} --save x.jp2 --force", server.url()));
            assert!(server.program.try_wait().unwrap().is_none(), "{name}");
            signal(name, &server.program);
            let at = server.address();
            let (status, last) = server.end();
            assert_eq!(status.code(), Some(0), "{name}: {last}");
            assert!(last.contains(&format!("as SIG{name} came")), "{last}");
            assert!(TcpStream::connect(at).is_err());
        }
    }
}

#[test]
fn serve_refuses_what_it_cannot_offer() {
    let folder = folder("jpip-serve-refusals");
    image(&folder);
    fs::create_dir(folder.join("empty")).unwrap();
    fs::create_dir(folder.join("shelf")).unwrap();
    fs::copy(folder.join("image.jp2"), folder.join("shelf/image.jp2")).unwrap();
    fs::write(folder.join("damaged.jp2"), "none").unwrap();
    for (line, message) in [
        ("", "serve takes the files or directories to offer"),
        ("--port 0", "serve takes the files or directories to offer"),
        ("image.jp2 --hidden", "serve has no option \"--hidden\""),
        ("image.jp2 --port 65536", "--port: \"65536\" is not"),
        ("image.jp2 --port", "--port needs a value"),
        ("image.jp2 --port 1 --port 2", "--port is given twice"),
        (
            "image.jp2 --address localhost",
            "\"localhost\" is not an IP",
        ),
        ("image.jp2 --address 127.0.0.1:80", "is not an IP address"),
        ("image.jp2 --host a.test:80", "it goes without a port"),
        ("image.jp2 --host=", "is not a host name"),
        ("image.jp2 --max-connections 0", "must be at least 1"),
        ("image.jp2 --max-sessions 0", "must be at least 1"),
        ("image.jp2 --max-index-bytes 0", "must be at least 1"),
        (
            "image.jp2 --ignore-input=no",
            "--ignore-input takes no value",
        ),
        ("absent.jp2", "cannot serve \"absent.jp2\""),
        ("in.ppm", "cannot serve \"in.ppm\""),
        ("image.jp2 damaged.jp2", "cannot serve \"damaged.jp2\""),
        ("empty", "there is no image to serve"),
        ("image.jp2 image.jp2", "another file with the name"),
        ("image.jp2 shelf", "another file with the name"),
    ] {
        let errors = fail(&folder, &format!("serve {line}"));
        assert!(errors.contains(message), "{line}: {errors}");
    }
    // A port that is taken.
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let errors = fail(&folder, &format!("serve image.jp2 --port {port}"));
    let message = format!("cannot listen on 127.0.0.1:{port}");
    assert!(errors.contains(&message), "{errors}");
    #[cfg(unix)]
    {
        // A pipe is refused before it is opened, which would wait.
        let made = Command::new("mkfifo").arg(folder.join("pipe.jp2")).status();
        assert!(made.unwrap().success());
        let errors = fail(&folder, "serve pipe.jp2");
        assert!(errors.contains("it is not a file"), "{errors}");
    }
    assert!(succeed(&folder, "serve --help").starts_with("usage: "));
}

#[test]
fn a_file_that_is_written_to_is_not_served_as_two_images() {
    let folder = folder("jpip-changes");
    image(&folder);
    let server = Served::start(&folder, "image.jp2");
    let url = server.url();
    fetch(&folder, &format!("{url} --save before.jp2"));
    let path = folder.join("image.jp2");
    let mut bytes = fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle..].reverse();
    fs::write(&path, bytes).unwrap();
    // A clock that is coarse may not show the change.
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(later).unwrap();
    let before = names(&folder);
    let errors = fail(&folder, &format!("fetch {url} x.ppm --save x.jp2"));
    assert!(errors.contains("cannot fetch"), "{errors}");
    assert_eq!(names(&folder), before);
}

#[test]
fn fetch_refuses_before_it_asks_a_server() {
    let folder = folder("jpip-fetch-refusals");
    fs::write(folder.join("old.png"), "old").unwrap();
    fs::create_dir(folder.join("sub")).unwrap();
    // Nothing answers here, so a request would have another message.
    let url = "http://127.0.0.1:1/a.jp2";
    let before = names(&folder);
    for (line, message) in [
        ("", "fetch takes a URL and a PICTURE"),
        ("U a.png b.png", "fetch takes a URL and a PICTURE"),
        ("U", "fetch needs a PICTURE, --save or both"),
        ("U a.png --tile 0,0", "fetch has no option \"--tile\""),
        ("U a.png --layer 0", "\"--layer\": it gets the one image"),
        (
            "U a.png --codestream 0",
            "\"--codestream\": it gets the one",
        ),
        ("U a.png --frame all", "\"--frame\": it gets the one image"),
        ("U a.png --track 1", "\"--track\": it gets the one image"),
        ("U a.gif", "choose a --format"),
        ("U a.png --format gif", "\"gif\" is not pnm, pgx or png"),
        ("U a.png --region 1,2,3", "--region takes 4 numbers"),
        ("U a.png --reduce -1", "--reduce: \"-1\" is not"),
        ("U a.png --layers 1 --layers 2", "--layers is given twice"),
        ("U a.png --components x", "--components: \"x\" is not"),
        ("U a.png --icc-intent no", "\"no\" is not perceptual"),
        ("U a.png --stream jpip", "\"jpip\" is not jpp or jpt"),
        ("U a.png --step 1023", "--step takes 1024 to 134217728"),
        ("U a.png --step 134217729", "--step takes 1024 to"),
        ("U a.png --max-bytes many", "--max-bytes: \"many\" is not"),
        ("U a.png --max-time 0", "--max-time must be at least 1"),
        ("U a.png --max-time 1.5", "--max-time: \"1.5\" is not"),
        ("U a.png --max-cache-bytes -5", "--max-cache-bytes: \"-5\""),
        ("U --save", "--save needs a value"),
        ("U --save a.jp2 --format png", "--format needs a PICTURE"),
        (
            "U --save a.jp2 --icc-intent relative",
            "--icc-intent needs a PICTURE",
        ),
        (
            "U a.png --black-point-compensation",
            "--black-point-compensation needs --icc-intent",
        ),
        ("U old.png", "old.png exists; --force replaces it"),
        ("U a.png --save old.png", "old.png exists"),
        ("U a.png --save a.png", "cannot be the picture and the file"),
        (
            "U a.png --save sub/../a.png --force",
            "cannot be the picture and the file",
        ),
        ("U absent/a.png", "its directory does not exist"),
        ("https://127.0.0.1/a a.png", "URL"),
        ("127.0.0.1/a a.png", "URL"),
        ("http://127.0.0.1/a?fsiz=1,1 a.png", "URL"),
        ("U a.png", "cannot fetch: "),
    ] {
        let errors = fail(&folder, &format!("fetch {}", line.replace('U', url)));
        assert!(errors.contains(message), "{line}: {errors}");
        assert_eq!(names(&folder), before, "{line}");
    }
    if cfg!(windows) {
        for names in ["a.png --save A.PNG", "\u{e9}.png --save \u{c9}.png"] {
            let errors = fail(&folder, &format!("fetch {url} {names}"));
            assert!(errors.contains("cannot be the picture"), "{errors}");
        }
    }
    assert_eq!(fs::read(folder.join("old.png")).unwrap(), b"old");
    assert!(succeed(&folder, "fetch --help").starts_with("usage: "));
}

#[test]
fn fetch_refuses_a_window_that_the_image_has_not() {
    let folder = folder("jpip-window-refusals");
    image(&folder);
    let server = Served::start(&folder, "image.jp2");
    let url = server.url();
    fs::write(folder.join("taken_2.pgx"), "old").unwrap();
    let before = names(&folder);
    for (options, requests) in [
        ("x.png --region 90,0,1,1", 1),
        ("--save x.jp2 --region 80,0,11,1", 1),
        ("--save x.jp2 --region 0,0,0,5", 1),
        ("x.png --reduce 4", 1),
        ("--save x.jp2 --reduce 4", 1),
        ("--save x.jp2 --reduce 255", 1),
        ("--save x.jp2 --layers 0", 1),
        ("x.png --components 3", 1),
        ("--save x.jp2 --components 3", 1),
        ("x.png --max-output-samples 100", 1),
        ("x.png --max-cache-bytes 100", 0),
        ("x.png --max-cache-bytes 3000", 1),
        ("x.pgm", 1),
        ("x.pgm --components 0,1,2", 1),
        ("x.ppm --components 2 --reduce 3 --region 60,60,30,10", 1),
        ("x.png --components 0,1", 1),
        ("x.pgx --save x_1.pgx", 1),
        ("taken.pgx --reduce 1", 1),
    ] {
        let errors = fail(&folder, &format!("fetch {url} {options}"));
        let answered = errors.matches(" received ").count();
        assert_eq!(answered, requests, "{options}: {errors}");
        assert_eq!(names(&folder), before, "{options}");
    }
    let errors = fail(
        &folder,
        &format!("fetch {url} x.png --max-cache-bytes 3000"),
    );
    assert!(errors.contains("--max-cache-bytes allows more"), "{errors}");
}

/// Stands between a client and a server, and passes on only so many bytes of
/// what the server sends, on all connections together.
fn cutter(server: SocketAddr, mut left: usize) -> Listener {
    // The client has one connection at a time.
    Listener::start(move |_, mut client| {
        let mut server = TcpStream::connect(server).unwrap();
        let (mut requests, mut onward) = (client.try_clone().unwrap(), server.try_clone().unwrap());
        let passing = thread::spawn(move || {
            let _ = std::io::copy(&mut requests, &mut onward);
            let _ = onward.shutdown(Shutdown::Both);
        });
        let mut buffer = [0; 512];
        while left > 0 {
            let most = left.min(buffer.len());
            let Ok(count @ 1..) = server.read(&mut buffer[..most]) else {
                break;
            };
            left -= count;
            if client.write_all(&buffer[..count]).is_err() {
                break;
            }
        }
        let _ = client.shutdown(Shutdown::Both);
        let _ = server.shutdown(Shutdown::Both);
        passing.join().unwrap();
    })
}

#[test]
fn a_fetch_that_breaks_off_writes_nothing() {
    let folder = folder("jpip-broken");
    image(&folder);
    fs::write(folder.join("old.ppm"), "old").unwrap();
    let server = Served::start(&folder, "image.jp2");
    let whole = received(&fetch(&folder, &format!("{} --save w.jp2", server.url())));
    let whole = usize::try_from(whole).unwrap();
    let before = contents(&folder);
    for bytes in [0, 1, 200, 500, whole / 3, whole * 9 / 10] {
        let cutter = cutter(server.address(), bytes);
        let url = format!("http://{}/image.jp2", cutter.address);
        for line in ["new.ppm --save new.jp2", "old.ppm --save w.jp2 --force"] {
            let errors = fail(&folder, &format!("fetch {url} {line}"));
            assert!(errors.contains("cannot fetch"), "{bytes}: {errors}");
            assert_eq!(contents(&folder), before, "{bytes}");
        }
    }
    // Something that is no JPIP server.
    let other = Listener::start(|_, mut client| {
        let _ = client.read(&mut [0; 4096]).unwrap();
        let page = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 4\r\n\r\npage";
        client.write_all(page.as_bytes()).unwrap();
    });
    let url = format!("http://{}/image.jp2", other.address);
    let errors = fail(&folder, &format!("fetch {url} new.ppm"));
    assert!(errors.contains("cannot fetch"), "{errors}");
    assert_eq!(contents(&folder), before);
}

/// When one of the two files cannot be written, neither is.
#[cfg(target_os = "linux")]
#[test]
fn a_fetch_that_cannot_write_one_file_writes_neither() {
    let folder = folder("jpip-full");
    image(&folder);
    fs::write(folder.join("old.ppm"), "old").unwrap();
    let server = Served::start(&folder, "image.jp2");
    let before = contents(&folder);
    for line in [
        "new.ppm --save /dev/full --force",
        "old.ppm --save /dev/full --force",
        "/dev/full --save new.jp2 --force --format pnm",
    ] {
        let errors = fail(&folder, &format!("fetch {} {line}", server.url()));
        assert!(errors.contains("cannot write /dev/full"), "{errors}");
        assert_eq!(contents(&folder), before, "{line}");
    }
}

/// A signal in the middle of the writing leaves no file.
#[cfg(unix)]
#[test]
fn a_fetch_that_is_interrupted_writes_nothing() {
    let folder = folder("jpip-interrupted");
    // More than a pipe holds.
    picture(&folder, "in.ppm", 400, 300);
    succeed(&folder, "encode in.ppm image.jp2 --rate 0.1");
    let pipe = folder.join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let server = Served::start(&folder, "image.jp2");
    let before = names(&folder);
    let line = format!(
        "fetch {} pipe --format pnm --save new.jp2 --force",
        server.url()
    );
    let program = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
        .args(line.split_whitespace())
        .current_dir(&folder)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The pipe opens when the program opens it too, and fills before the program
    // gets to the other file.
    let (opened, picture) = mpsc::channel();
    thread::spawn(move || opened.send(fs::File::open(&pipe).unwrap()));
    let mut picture = picture.recv_timeout(Duration::from_secs(60)).unwrap();
    signal("INT", &program);
    let mut bytes = Vec::new();
    picture.read_to_end(&mut bytes).unwrap();
    let output = program.wait_with_output().unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.signal(), Some(2), "{errors}");
    assert!(errors.contains("SIGINT came"), "{errors}");
    assert_eq!(names(&folder), before);
}

/// One time limit, or an impatient user, can bring two signals.
#[cfg(unix)]
#[test]
fn a_fetch_that_is_interrupted_twice_writes_nothing() {
    let folder = folder("jpip-interrupted-twice");
    // A picture that takes a while to compress.
    picture(&folder, "in.ppm", 1500, 1200);
    succeed(&folder, "encode in.ppm image.jp2 --rate 0.1 --levels 2");
    fs::write(folder.join("old.png"), "old").unwrap();
    let server = Served::start(&folder, "image.jp2");
    let before = contents(&folder);
    for line in ["new.png --save new.jp2", "old.png --save new.jp2 --force"] {
        let line = format!("fetch {} {line}", server.url());
        let mut program = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
            .args(line.split_whitespace())
            .current_dir(&folder)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The picture is under way as soon as there is another file.
        let deadline = Instant::now() + Duration::from_secs(120);
        while names(&folder).len() == before.len() {
            assert!(program.try_wait().unwrap().is_none(), "{line}");
            assert!(Instant::now() < deadline, "{line}");
            thread::sleep(Duration::from_millis(1));
        }
        signal("TERM", &program);
        signal("TERM", &program);
        let output = program.wait_with_output().unwrap();
        let errors = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.signal(), Some(15), "{errors}");
        assert!(errors.contains("SIGTERM came"), "{errors}");
        assert_eq!(contents(&folder), before, "{line}");
    }
}

/// The system stores a file after all of it is written, which takes a while. A
/// signal then may come too late, but leaves no file that is cut off.
#[cfg(unix)]
#[test]
fn a_fetch_that_is_interrupted_while_it_stores_leaves_nothing_cut_off() {
    let folder = folder("jpip-interrupted-storing");
    picture(&folder, "in.ppm", 1500, 1200);
    succeed(&folder, "encode in.ppm image.jp2 --rate 0.1 --levels 2");
    fs::write(folder.join("old.ppm"), "old").unwrap();
    let server = Served::start(&folder, "image.jp2");
    let line = |rest: &str| format!("fetch {} {rest}", server.url());
    fetch(&folder, &line("same.ppm --save same.jp2")[6..]);
    let same = ["ppm", "jp2"].map(|end| fs::read(folder.join(format!("same.{end}"))).unwrap());
    let before = contents(&folder);
    for (output, rest) in [("new.ppm", ""), ("old.ppm", " --force")] {
        let line = line(&format!("{output} --save new.jp2{rest}"));
        let mut program = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
            .args(line.split_whitespace())
            .current_dir(&folder)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // It is being stored when it has its full length.
        let whole = || {
            fs::read_dir(&folder).unwrap().any(|entry| {
                let entry = entry.unwrap();
                let known = before.iter().any(|(name, _)| **name == *entry.file_name());
                !known
                    && entry
                        .metadata()
                        .is_ok_and(|file| file.len() == same[0].len() as u64)
            })
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        while !whole() && program.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "{line}");
        }
        if program.try_wait().unwrap().is_none() {
            signal("TERM", &program);
        }
        let output_of = program.wait_with_output().unwrap();
        let errors = String::from_utf8(output_of.stderr).unwrap();
        if output_of.status.success() {
            for (name, same) in [(output, &same[0]), ("new.jp2", &same[1])] {
                assert_eq!(&fs::read(folder.join(name)).unwrap(), same, "{line}");
                fs::remove_file(folder.join(name)).unwrap();
            }
            fs::write(folder.join("old.ppm"), "old").unwrap();
        } else {
            assert_eq!(output_of.status.signal(), Some(15), "{errors}");
            assert!(errors.contains("SIGTERM came"), "{errors}");
        }
        assert_eq!(contents(&folder), before, "{line}");
    }
}

/// A time limit must end a fetch that a pipe holds up, and what it has written
/// by then goes.
#[cfg(unix)]
#[test]
fn a_fetch_that_waits_for_a_reader_ends_at_a_signal() {
    let folder = folder("jpip-no-reader");
    image(&folder);
    let made = Command::new("mkfifo").arg(folder.join("pipe")).status();
    assert!(made.unwrap().success());
    let server = Served::start(&folder, "image.jp2");
    let before = names(&folder);
    let line = format!("fetch {} new.png --save pipe --force", server.url());
    let mut program = Command::new(env!("CARGO_BIN_EXE_emuella-j2k"))
        .args(line.split_whitespace())
        .current_dir(&folder)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while names(&folder).len() == before.len() {
        assert!(program.try_wait().unwrap().is_none());
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
    // It has some time to get to the pipe.
    thread::sleep(Duration::from_millis(500));
    signal("TERM", &program);
    let deadline = Instant::now() + Duration::from_secs(60);
    while program.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            program.kill().unwrap();
            panic!("it still waits");
        }
        thread::sleep(Duration::from_millis(5));
    }
    let output = program.wait_with_output().unwrap();
    let errors = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.signal(), Some(15), "{errors}");
    assert!(errors.contains("SIGTERM came"), "{errors}");
    assert_eq!(names(&folder), before);
}

/// A server that always has a little more does not hold a fetch for good.
#[test]
fn a_server_that_sends_a_byte_at_a_time_is_given_up() {
    let folder = folder("jpip-drops");
    let answers = Arc::new(AtomicU64::new(0));
    let ours = Arc::clone(&answers);
    let server = Listener::start(move |_, mut client| {
        let mut request = [0; 4096];
        // The program has ended when its connection closes.
        while let Ok(1..) = client.read(&mut request) {
            let message = DataMessage {
                key: BinKey { class: 6, id: 0 },
                offset: ours.load(Ordering::SeqCst),
                final_bin: false,
                auxiliary: None,
                bytes: &[0],
            };
            let message = encode_message(message).unwrap();
            let body = [&message[..], &encode_end(EndReason::ByteLimit.code())].concat();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/jpp-stream\r\nJPIP-tid: a\r\n\
                 Content-Length: {}\r\n\r\n",
                body.len()
            );
            if client
                .write_all(&[head.as_bytes(), &body].concat())
                .is_err()
            {
                break;
            }
            ours.fetch_add(1, Ordering::SeqCst);
        }
    });
    let url = format!("http://{}/a.jp2", server.address);
    let errors = fail(&folder, &format!("fetch {url} x.png"));
    assert!(errors.contains("too little at a time"), "{errors}");
    drop(server);
    assert_eq!(answers.load(Ordering::SeqCst), 1000);
    assert!(names(&folder).is_empty());
}

/// Each request is answered in time, and all of them together are not.
#[test]
fn a_fetch_ends_when_its_time_is_over() {
    let folder = folder("jpip-time");
    let server = Listener::start(|_, mut client| {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: image/jpp-stream\r\nJPIP-tid: a\r\n\
                    Transfer-Encoding: chunked\r\n\r\n";
        let _ = client.write_all(head.as_bytes());
        let message = encode_message(DataMessage {
            key: BinKey { class: 6, id: 0 },
            offset: 0,
            final_bin: true,
            auxiliary: None,
            bytes: &[0; 5000],
        });
        // The program has ended when its connection closes.
        for byte in message.unwrap() {
            if client.write_all(&[b'1', 13, 10, byte, 13, 10]).is_err() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    });
    let url = format!("http://{}/a.jp2", server.address);
    let start = Instant::now();
    let errors = fail(&folder, &format!("fetch {url} x.png --max-time 1"));
    assert!(errors.contains("--max-time is over"), "{errors}");
    let took = start.elapsed();
    assert!((Duration::from_secs(1)..Duration::from_secs(20)).contains(&took));
    drop(server);
    assert!(names(&folder).is_empty());
}
