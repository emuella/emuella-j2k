"""The Python binding's JPIP client and server.

They run against each other, against the command-line program, whose path is in
`EMUELLA_PYTHON_PROGRAM`, and against servers that break the rules. A decode of
what came must give what a decode of the whole image does. Every port is one of
the system's choice on the loopback interface.
"""

import _thread
import concurrent.futures
import contextlib
import gc
import os
import pathlib
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest

import numpy

import emuella_j2k as j2k

PROGRAM = os.environ.get("EMUELLA_PYTHON_PROGRAM")
FIXTURES = os.environ.get("EMUELLA_PYTHON_FIXTURES")
WIDTH, HEIGHT = 230, 170
ROWS, COLUMNS = numpy.mgrid[0:HEIGHT, 0:WIDTH]
PICTURE = numpy.stack(
    [(COLUMNS * 3 + ROWS) % 256, (COLUMNS + ROWS * 2) % 251, (COLUMNS * ROWS // 7) % 256], axis=2
).astype(numpy.uint8)
# A transform joins the components of the file, and not those of the codestream.
IMAGES = {
    "tiles.j2c": j2k.Encoder(
        tile_size=(64, 64), layers=("bytes", [20_000, None])
    ).encode(PICTURE),
    "a file.jp2": j2k.Encoder(component_transform=True).encode_file(
        PICTURE, j2k.FileOptions("srgb")
    ),
}
WINDOWS = (
    {},
    {"region": (37, 41, 100, 90)},
    {"region": (229, 169, 1, 1)},
    {"reduce": 2},
    {"components": [1]},
    {"max_quality_layers": 1},
    {"region": (63, 5, 66, 90), "reduce": 1, "components": [2, 0], "max_quality_layers": 1},
)
# Codestreams with the precinct lengths of Part 2, which the encoder does not
# write, and windows of theirs.
MEASURED = ("offset-and-deadzone.j2k", "precinct-lengths.j2k")
MEASURED_WINDOWS = (
    {},
    {"region": (5, 7, 21, 15)},
    {"region": (18, 13, 3, 4), "reduce": 1},
    {"components": [1], "max_quality_layers": 1},
)
# What an answer without data ends with. The number is the reason, and that of a
# whole window here.
END = b"\0\2\0"
# No wait here has a reason to be longer, unless the machine is very busy.
SOON = 20


def response(body=END, headers="", status="200 OK"):
    head = f"HTTP/1.1 {status}\r\nContent-Type: image/jpp-stream\r\n{headers}"
    return f"{head}Content-Length: {len(body)}\r\n\r\n".encode() + body


def number(value):
    """Seven bits in a byte, and in each but the last that there are more."""
    encoded = bytes([value & 127])
    while value := value >> 7:
        encoded = bytes([value & 127 | 128]) + encoded
    return encoded


def main_header(offset, data):
    """A message with bytes of the codestream's main header."""
    return b"\x40\6" + number(offset) + number(len(data)) + data


class Answers:
    """A server that gives every request to `answer`, with the connection."""

    def __init__(self, answer):
        self.answer = answer
        self.requests = []
        self.over = threading.Event()
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.listener.settimeout(0.05)
        port = self.listener.getsockname()[1]
        self.url = f"http://127.0.0.1:{port}/image"
        self.threads = [threading.Thread(target=self.listen)]
        self.threads[0].start()

    def listen(self):
        while not self.over.is_set():
            try:
                connection, _ = self.listener.accept()
            except TimeoutError:
                continue
            thread = threading.Thread(target=self.talk, args=(connection,))
            self.threads.append(thread)
            thread.start()

    def talk(self, connection):
        connection.settimeout(0.05)
        with connection:
            request = b""
            while not self.over.is_set():
                try:
                    more = connection.recv(65536)
                except TimeoutError:
                    continue
                except OSError:
                    return
                if not more:
                    return
                request += more
                if request.endswith(b"\r\n\r\n"):
                    self.requests.append(request)
                    with contextlib.suppress(OSError):
                        self.answer(connection, request)
                    return

    def __enter__(self):
        return self

    def __exit__(self, *exception):
        self.over.set()
        for thread in self.threads:
            thread.join()
        self.listener.close()


def always(answer):
    return Answers(lambda connection, _: connection.sendall(answer))


@contextlib.contextmanager
def silence():
    """A server that takes requests and never answers. Its event tells of one."""
    asked = threading.Event()
    with Answers(lambda *_: (asked.set(), server.over.wait())) as server:
        server.asked = asked
        yield server


class JpipTest(unittest.TestCase):
    def assertSameImage(self, found, wanted):
        self.assertEqual((found.width, found.height), (wanted.width, wanted.height))
        self.assertEqual(found.components, wanted.components)
        self.assertEqual(len(found.planes), len(wanted.planes))
        for one, other in zip(found.planes, wanted.planes):
            numpy.testing.assert_array_equal(one, other)

    @contextlib.contextmanager
    def assertSoon(self, seconds=SOON):
        start = time.monotonic()
        yield
        self.assertLess(time.monotonic() - start, seconds)

    def folder(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        return pathlib.Path(folder.name)


class Traffic(JpipTest):
    """Count requests and response bytes independently of the client."""

    def setUp(self):
        self.image = j2k.Encoder().encode(numpy.arange(4096, dtype=numpy.uint8).reshape(64, 64))
        # One response per connection makes its size unambiguous.
        stack = contextlib.ExitStack()
        self.addCleanup(stack.close)
        server = stack.enter_context(j2k.JpipServer({"image": self.image}, requests=1))
        self.sizes = []
        self.cut = None

        def forward(connection, request):
            if len(self.sizes) == self.cut:
                # Lose a connection in the middle of the HTTP status line.
                answer = b"HTTP/1.1 20"
            else:
                with socket.create_connection(server.address, timeout=SOON) as peer:
                    peer.sendall(request)
                    with peer.makefile("rb") as stream:
                        answer = stream.read()
            self.sizes.append(len(answer))
            connection.sendall(answer)

        self.proxy = stack.enter_context(Answers(forward))

    def header_budget(self):
        """One byte more than the measured response to a header request."""
        with j2k.JpipClient(self.proxy.url) as client:
            headers = client.fetch_headers()
            self.assertEqual((headers["requests"], headers["bytes"]), (1, self.sizes[0]))
        budget = self.sizes[0] + 1
        self.sizes.clear()
        self.proxy.requests.clear()
        return budget

    def test_one_byte_left_after_the_headers(self):
        budget = self.header_budget()
        for cut in (None, 1):
            self.sizes.clear()
            self.proxy.requests.clear()
            self.cut = cut
            with self.subTest(cut=cut), j2k.JpipClient(self.proxy.url, pause=0) as client:
                part = client.fetch(max_bytes=budget)
                self.assertFalse(part["complete"])
                self.assertEqual(part["end"], "byte_limit")
                self.assertEqual(len(self.proxy.requests), 2 if cut is None else 3)
                self.assertRegex(self.proxy.requests[1], rb"[?&]len=1[& ]")
                self.assertEqual(part["bytes"], sum(self.sizes))
                self.assertEqual(part["requests"], len(self.proxy.requests))
                rest = client.fetch()
                self.assertTrue(rest["complete"])
                self.assertEqual(part["requests"] + rest["requests"], len(self.proxy.requests))
                self.assertEqual(part["bytes"] + rest["bytes"], sum(self.sizes))
                self.assertEqual(client.bytes_received, sum(self.sizes))
                self.assertSameImage(client.decode(), j2k.Decoder(self.image).decode())

    def test_a_stall_without_prior_progress_is_still_an_error(self):
        with j2k.JpipClient(self.proxy.url) as client:
            with self.assertRaises(j2k.JpipStalledError):
                client.fetch(max_bytes=1)
            self.assertEqual(len(self.proxy.requests), 1)
            self.assertEqual(client.bytes_received, self.sizes[0])
            report = client.fetch()
            self.assertEqual(report["requests"], len(self.proxy.requests) - 1)
            self.assertEqual(report["bytes"], sum(self.sizes[1:]))
            self.assertTrue(report["complete"])

    def test_concurrent_calls_count_each_request_once(self):
        self.cut = 0
        with j2k.JpipClient(self.proxy.url, pause=0) as client:
            with concurrent.futures.ThreadPoolExecutor(3) as pool:
                calls = [pool.submit(client.fetch) for _ in range(3)]
                reports = [call.result(timeout=SOON) for call in calls]
            self.assertTrue(all(report["complete"] for report in reports))
            self.assertEqual(sum(report["requests"] for report in reports), len(self.proxy.requests))
            self.assertEqual(sum(report["bytes"] for report in reports), sum(self.sizes))
            self.assertEqual(client.bytes_received, sum(self.sizes))

    def test_close_releases_the_image_and_keeps_the_history(self):
        with j2k.JpipClient(self.proxy.url) as client:
            report = client.fetch()
            self.assertGreater(client.bytes_held, 0)
        client.close()
        self.assertEqual(client.bytes_held, 0)
        self.assertEqual(client.bytes_received, report["bytes"])
        self.assertEqual(client.image_size, (64, 64))
        with self.assertRaises(j2k.InvalidArgumentError):
            client.fetch()

    @unittest.skipUnless(PROGRAM, "EMUELLA_PYTHON_PROGRAM does not name the program")
    def test_the_program_reports_the_last_request_too(self):
        budget = self.header_budget()
        run = subprocess.run(
            [PROGRAM, "fetch", self.proxy.url, "--max-bytes", str(budget),
             "--save", str(self.folder() / "partial.j2c")],
            check=True, capture_output=True, text=True, timeout=SOON,
        )
        # The last request closes the channel after the fetch.
        self.assertEqual(len(self.proxy.requests), 3)
        self.assertIn(b"cclose=", self.proxy.requests[-1])
        self.assertIn(f"received {sum(self.sizes[:-1])} bytes by request 2", run.stderr)


class Windows(JpipTest):
    """What comes over the network decodes as the image itself does."""

    @classmethod
    def setUpClass(cls):
        cls.server = j2k.JpipServer(IMAGES)
        cls.addClassCleanup(cls.server.stop)

    def test_every_window_decodes_as_the_image_does(self):
        for name, image in IMAGES.items():
            local = j2k.Decoder(image)
            for stream in ("jpp", "jpt"):
                for window in WINDOWS:
                    with self.subTest(name=name, stream=stream, window=window):
                        with j2k.JpipClient(self.server.url(name), stream=stream) as client:
                            report = client.fetch(**window)
                            self.assertTrue(report["complete"])
                            self.assertIn(report["end"], ("window_done", "image_done"))
                            self.assertTrue(report["window"]["as_asked"])
                            self.assertEqual(client.image_size, (WIDTH, HEIGHT))
                            # What was received is what is told, and is no more
                            # than was asked for.
                            self.assertEqual(report["bytes"], client.bytes_received)
                            self.assertLess(client.bytes_held, client.bytes_received)
                            if window == WINDOWS[2] and name == "tiles.j2c":
                                self.assertLess(client.bytes_held, len(image) // 4)
                            wanted = local.decode(**window)
                            self.assertSameImage(client.decode(**window), wanted)
                            # The bytes are an image for every decoder.
                            opened = j2k.Decoder(client.image())
                            self.assertSameImage(opened.decode(**window), wanted)

    @unittest.skipUnless(FIXTURES, "EMUELLA_PYTHON_FIXTURES is not set")
    def test_precinct_lengths_are_of_the_file_alone(self):
        for name in MEASURED:
            image = pathlib.Path(FIXTURES, name).read_bytes()
            local = j2k.Decoder(image)
            with j2k.JpipServer({name: image}) as server:
                for stream in ("jpp", "jpt"):
                    for window in MEASURED_WINDOWS:
                        with self.subTest(name=name, stream=stream, window=window):
                            with j2k.JpipClient(server.url(name), stream=stream) as client:
                                self.assertTrue(client.fetch(**window)["complete"])
                                wanted = local.decode(**window)
                                self.assertSameImage(client.decode(**window), wanted)
                                opened = j2k.Decoder(client.image())
                                self.assertSameImage(opened.decode(**window), wanted)

    def test_a_rendered_window_and_the_two_forms_of_the_image(self):
        image = IMAGES["a file.jp2"]
        window = {"region": (10, 20, 60, 50), "reduce": 1}
        with j2k.JpipClient(self.server.url("a file.jp2")) as client:
            client.fetch(**window)
            wanted = j2k.Decoder(image).decode(mode="rendered", **window)
            self.assertSameImage(client.decode(mode="rendered", **window), wanted)
            client.fetch()
            file, codestream = client.image(), client.image(codestream=True)
            self.assertTrue(file.endswith(codestream))
            self.assertEqual(codestream[:2], b"\xff\x4f")
            self.assertEqual(j2k.Decoder(file).info, j2k.Decoder(image).info)
            self.assertSameImage(client.decode(mode="rendered"),
                                 j2k.Decoder(image).decode(mode="rendered"))

    def test_the_report_has_the_window(self):
        with j2k.JpipClient(self.server.url("tiles.j2c")) as client:
            report = client.fetch(
                region=(64, 32, 65, 40), reduce=1, components=[2, 0], max_quality_layers=1
            )
            self.assertEqual(
                report["window"],
                {
                    "frame_size": (115, 85),
                    "offset": (32, 16),
                    "size": (33, 20),
                    "components": [(0, 0), (2, 2)],
                    "max_quality_layers": 1,
                    "as_asked": True,
                },
            )
            before = client.bytes_received
            again = client.fetch(region=(64, 32, 65, 40), reduce=1, max_quality_layers=1,
                                 components=[0, 2])
            # It is all there, and so is not sent again.
            self.assertTrue(again["complete"])
            self.assertLess(again["bytes"], 1500)
            self.assertEqual(client.bytes_received - before, again["bytes"])

    def test_a_fetch_goes_on_where_the_last_one_ended(self):
        image = IMAGES["tiles.j2c"]
        with j2k.JpipClient(self.server.url("tiles.j2c")) as client:
            reports, held = [], []
            while not reports or not reports[-1]["complete"]:
                reports.append(client.fetch(max_bytes=6_000))
                held.append(client.bytes_held)
                self.assertLess(reports[-1]["bytes"], 8_000)
                self.assertLess(len(reports), 100)
                # Each part is a whole picture, only of less quality.
                partial = client.decode()
                self.assertEqual((partial.width, partial.height), (WIDTH, HEIGHT))
            self.assertGreater(len(reports), 2)
            self.assertEqual(held, sorted(held))
            self.assertEqual({report["end"] for report in reports[:-1]}, {"byte_limit"})
            self.assertSameImage(client.decode(), j2k.Decoder(image).decode())
            self.assertEqual(client.bytes_received, sum(report["bytes"] for report in reports))

    def test_few_bytes_are_an_answer_when_something_came(self):
        reports = []
        for most in range(130, 700, 10):
            with j2k.JpipClient(self.server.url("tiles.j2c")) as client:
                reports.append(client.fetch(max_bytes=most))
                self.assertEqual(client.image_size, (WIDTH, HEIGHT))
        self.assertFalse(any(report["complete"] for report in reports))
        # The headers alone, and then something of the window as well.
        self.assertIsNone(reports[0]["window"])
        self.assertIsNotNone(reports[-1]["window"])

    def test_a_step_is_what_one_request_asks_for(self):
        with j2k.JpipClient(self.server.url("tiles.j2c")) as client:
            report = client.fetch(step=2048)
            self.assertTrue(report["complete"])
            self.assertGreater(report["requests"], 8)
            self.assertSameImage(client.decode(), j2k.Decoder(IMAGES["tiles.j2c"]).decode())
            for step in (1023, (128 << 20) + 1):
                with self.assertRaisesRegex(j2k.InvalidArgumentError, "step"):
                    client.fetch(step=step)

    def test_the_headers_come_alone(self):
        with j2k.JpipClient(self.server.url("a file.jp2")) as client:
            self.assertIsNone(client.image_size)
            self.assertEqual((client.bytes_received, client.bytes_held), (0, 0))
            for early in (client.image, client.decode):
                with self.assertRaises(j2k.JpipIncompleteError):
                    early()
            report = client.fetch_headers()
            self.assertTrue(report["complete"])
            self.assertIsNone(report["window"])
            self.assertEqual(client.image_size, (WIDTH, HEIGHT))
            self.assertLess(client.bytes_received, 2000)
            self.assertEqual(j2k.Decoder(client.image()).info["image"]["components"], 3)
            client.forget()
            self.assertIsNone(client.image_size)
            self.assertEqual(client.bytes_held, 0)
            self.assertTrue(client.fetch(reduce=3)["complete"])

    def test_a_window_that_the_image_has_not_is_not_asked_for(self):
        local = j2k.Decoder(IMAGES["a file.jp2"])
        with j2k.JpipClient(self.server.url("a file.jp2")) as client:
            client.fetch_headers()
            before = client.bytes_received
            for window in (
                {"region": (200, 0, 31, 10)},
                {"region": (0, 0, 0, 10)},
                {"reduce": 9},
                {"reduce": 200},
                {"components": [3]},
                {"components": []},
                {"max_quality_layers": 0},
            ):
                with self.subTest(window=window):
                    with self.assertRaises(j2k.J2kError) as wanted:
                        local.decode(**window)
                    with self.assertRaises(type(wanted.exception)) as found:
                        client.fetch(**window)
                    self.assertEqual(str(found.exception), str(wanted.exception))
            self.assertEqual(client.bytes_received, before)


@unittest.skipUnless(PROGRAM, "EMUELLA_PYTHON_PROGRAM does not name the program")
class RustPeers(JpipTest):
    """The command-line program is the crate's client and server without Python."""

    def test_the_program_fetches_from_the_server(self):
        folder = self.folder()
        window = ["--region", "37,41,100,90", "--reduce", "1", "--layers", "1"]
        wanted = {"region": (37, 41, 100, 90), "reduce": 1, "max_quality_layers": 1}
        with j2k.JpipServer(IMAGES) as server:
            for index, (name, image) in enumerate(IMAGES.items()):
                for stream in ("jpp", "jpt"):
                    with self.subTest(name=name, stream=stream):
                        saved = folder / f"{index}-{stream}"
                        subprocess.run(
                            [PROGRAM, "fetch", server.url(name), "--stream", stream,
                             "--save", str(saved), *window],
                            check=True, capture_output=True, timeout=120,
                        )
                        self.assertSameImage(j2k.Decoder(saved.read_bytes()).decode(**wanted),
                                             j2k.Decoder(image).decode(**wanted))

    @unittest.skipUnless(FIXTURES, "EMUELLA_PYTHON_FIXTURES is not set")
    def test_the_program_fetches_what_has_precinct_lengths(self):
        folder = self.folder()
        images = {name: pathlib.Path(FIXTURES, name).read_bytes() for name in MEASURED}
        with j2k.JpipServer(images) as server:
            for name, image in images.items():
                for stream in ("jpp", "jpt"):
                    for window in MEASURED_WINDOWS[:2]:
                        with self.subTest(name=name, stream=stream, window=window):
                            region = window.get("region")
                            options = ["--region", ",".join(map(str, region))] if region else []
                            saved = folder / "saved.j2c"
                            subprocess.run(
                                [PROGRAM, "fetch", server.url(name), "--stream", stream,
                                 "--save", str(saved), "--force", *options],
                                check=True, capture_output=True, timeout=120,
                            )
                            self.assertSameImage(
                                j2k.Decoder(saved.read_bytes()).decode(**window),
                                j2k.Decoder(image).decode(**window),
                            )

    def test_the_client_fetches_from_the_program(self):
        folder = self.folder()
        for name, image in IMAGES.items():
            (folder / name).write_bytes(image)
        program = subprocess.Popen(
            [PROGRAM, "serve", *map(str, map(folder.joinpath, IMAGES))],
            stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
        )
        with program:
            try:
                urls = []
                for line in program.stderr:
                    if " listening on " in line:
                        break
                    urls += [word for word in line.split() if word.startswith("http://")]
                self.assertEqual(len(urls), len(IMAGES))
                for url, image in zip(urls, IMAGES.values()):
                    for window in WINDOWS:
                        with self.subTest(url=url, window=window):
                            with j2k.JpipClient(url) as client:
                                self.assertTrue(client.fetch(**window)["complete"])
                                self.assertSameImage(client.decode(**window),
                                                     j2k.Decoder(image).decode(**window))
            finally:
                # The program ends when its input does.
                program.stdin.close()
                program.stdin = None
                program.stderr.read()
                program.wait(SOON)


class Catalogue(JpipTest):
    """What a server has, and how its images are called."""

    def test_files_and_bytes(self):
        folder = self.folder()
        path = folder / "picture.jp2"
        path.write_bytes(IMAGES["a file.jp2"])
        images = {"path": path, "string": str(path), "bytes": path.read_bytes(),
                  "in/a folder, 100%": path, "\u00fcber": path}
        with j2k.JpipServer(images) as server:
            self.assertEqual(server.names, tuple(images))
            host, port = server.address
            self.assertEqual(host, "127.0.0.1")
            self.assertEqual(server.url("in/a folder, 100%"),
                             f"http://127.0.0.1:{port}/in/a%20folder%2C%20100%25")
            for name in images:
                with self.subTest(name=name), j2k.JpipClient(server.url(name)) as client:
                    client.fetch()
                    self.assertSameImage(client.decode(), j2k.Decoder(path.read_bytes()).decode())
            with self.assertRaisesRegex(j2k.InvalidArgumentError, "no image \"other\""):
                server.url("other")

    def test_a_file_that_changes_is_not_served(self):
        path = self.folder() / "picture.jp2"
        path.write_bytes(IMAGES["a file.jp2"])
        with j2k.JpipServer({"picture": path}) as server:
            with j2k.JpipClient(server.url("picture"), attempts=1) as client:
                client.fetch(reduce=3)
                with path.open("ab") as file:
                    file.write(b"more")
                with self.assertRaises(j2k.JpipError):
                    client.fetch()

    def test_what_is_no_image_is_refused(self):
        folder = self.folder()
        text = folder / "text"
        text.write_bytes(b"not an image")
        image = IMAGES["tiles.j2c"]
        for images, cause in (
            ({"good": image, "bad": folder / "none"}, FileNotFoundError),
            ({"good": image, "bad": folder}, OSError),
            ({"good": image, "bad": text}, j2k.J2kError),
            ({"good": image, "bad": image[:100]}, j2k.J2kError),
            ({"good": image, "bad": b""}, j2k.J2kError),
        ):
            with self.subTest(images=images["bad"]):
                with self.assertRaises(j2k.JpipCatalogueError) as raised:
                    j2k.JpipServer(images)
                self.assertEqual(raised.exception.name, "bad")
                self.assertIsInstance(raised.exception.__cause__, cause)
        for name in ("", "a\nb"):
            with self.subTest(name=name), self.assertRaises(j2k.JpipCatalogueError) as raised:
                j2k.JpipServer({name: image})
            self.assertEqual(raised.exception.name, name)
            self.assertIsNone(raised.exception.__cause__)
        with self.assertRaisesRegex(TypeError, "a path or bytes"):
            j2k.JpipServer({"a": 5})
        with self.assertRaisesRegex(j2k.InvalidArgumentError, "'b'"):
            j2k.JpipServer({"a": image}, ids={"b": "1"})
        with self.assertRaises(j2k.InvalidArgumentError):
            j2k.JpipServer({"a": image}, address="localhost")

    def test_an_address_that_is_taken_is_refused(self):
        with socket.create_server(("127.0.0.1", 0)) as listener:
            with self.assertRaises(j2k.JpipServerError) as raised:
                j2k.JpipServer({"a": IMAGES["tiles.j2c"]}, port=listener.getsockname()[1])
        self.assertIsInstance(raised.exception.__cause__, OSError)

    def test_an_image_that_another_replaced_is_told(self):
        # The same address leads to one server after the other. Each ends the
        # connection after every answer.
        image = IMAGES["tiles.j2c"]
        with j2k.JpipServer({"image": image}, ids={"image": "one"}, requests=1) as first, \
                j2k.JpipServer({"image": image}, ids={"image": "two"}, requests=1) as second:
            behind = [first]

            def forward(connection, request):
                with socket.create_connection(behind[0].address) as server:
                    server.sendall(request)
                    while data := server.recv(65536):
                        connection.sendall(data)

            with Answers(forward) as between, j2k.JpipClient(between.url) as client:
                client.fetch(reduce=2)
                behind[0] = second
                with self.assertRaises(j2k.JpipChangedError):
                    client.fetch()
                self.assertEqual(client.bytes_held, 0)
                self.assertTrue(client.fetch()["complete"])
                self.assertSameImage(client.decode(), j2k.Decoder(image).decode())


class Refusals(JpipTest):
    """Every way in which a fetch fails has its exception."""

    def fetch(self, server, **limits):
        with j2k.JpipClient(server.url, pause=0, **limits) as client:
            return client.fetch()

    def test_a_server_that_refuses(self):
        with j2k.JpipServer(IMAGES) as server:
            host, port = server.address
            with j2k.JpipClient(f"http://{host}:{port}/other") as client:
                with self.assertRaises(j2k.JpipStatusError) as raised:
                    client.fetch()
            self.assertEqual(raised.exception.status, 404)
        with always(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/a\r\n"
                    b"Content-Length: 0\r\n\r\n") as server:
            with self.assertRaises(j2k.JpipStatusError) as raised:
                self.fetch(server)
            self.assertEqual(raised.exception.status, 302)
            self.assertEqual(len(server.requests), 1)

    def test_a_server_that_breaks_the_rules(self):
        for answer, part in (
            (b"220 mail.example.com\r\n\r\n", "http"),
            (b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 1\r\n\r\na", "http"),
            (response(headers="JPIP-tid: a b\r\n"), "header"),
            (response(body=b"\xff" * 40), "message"),
        ):
            with self.subTest(answer=answer), always(answer) as server:
                with self.assertRaises(j2k.JpipProtocolError) as raised:
                    self.fetch(server)
                self.assertEqual(raised.exception.part, part)

    def test_a_server_that_sends_too_much(self):
        with always(b"HTTP/1.1 200 OK\r\n" + b"A: b\r\n" * 9000) as server:
            with self.assertRaises(j2k.JpipLimitError):
                self.fetch(server)
        with always(response(main_header(0, b"\xff" * 5000) + END)) as server:
            with self.assertRaises(j2k.JpipLimitError):
                self.fetch(server, response_bytes=5000)

    def test_a_server_that_sends_too_little(self):
        def answer(connection, _):
            byte = main_header(len(server.requests) - 1, b"\xff")
            connection.sendall(response(byte + b"\0\4\0", "JPIP-tid: a\r\n"))

        with Answers(answer) as server, self.assertSoon(60):
            with self.assertRaisesRegex(j2k.JpipLimitError, "too little"):
                self.fetch(server)
            self.assertLess(len(server.requests), 1100)

    def test_a_server_that_brings_nothing(self):
        for end, name in ((2, "window_done"), (4, "byte_limit"), (200, "reserved")):
            with self.subTest(end=name), always(response(bytes([0, end, 0]))) as server:
                client = j2k.JpipClient(server.url, pause=0)
                for call in (client.fetch, client.fetch_headers):
                    with self.assertRaises(j2k.JpipStalledError) as raised:
                        call()
                    self.assertEqual(raised.exception.end, name)

    def test_a_server_that_is_not_there(self):
        with socket.create_server(("127.0.0.1", 0)) as listener:
            port = listener.getsockname()[1]
        with j2k.JpipClient(f"http://127.0.0.1:{port}/a", pause=0) as client:
            with self.assertRaises(j2k.JpipConnectionError):
                client.fetch()
        with always(b"") as server, self.assertRaises(j2k.JpipConnectionError):
            self.fetch(server, attempts=2)
        self.assertEqual(len(server.requests), 2)

    def test_a_time_that_is_over(self):
        for limits in ({"read_time": 0.2, "attempts": 1}, {"fetch_time": 0.2}):
            with self.subTest(limits=limits), silence() as server, self.assertSoon():
                with self.assertRaises(j2k.JpipTimeoutError):
                    self.fetch(server, **limits)
        with silence() as server, self.assertSoon():
            client = j2k.JpipClient(server.url)
            for call in (client.fetch, client.fetch_headers):
                with self.assertRaises(j2k.JpipTimeoutError):
                    call(timeout=0.2)

    def test_a_cache_that_is_full_can_be_emptied(self):
        with j2k.JpipServer(IMAGES) as server:
            with j2k.JpipClient(server.url("tiles.j2c"), cache_bytes=20_000) as client:
                with self.assertRaises(j2k.JpipCacheFullError):
                    client.fetch()
                self.assertGreater(client.bytes_held, 0)
                self.assertLessEqual(client.bytes_held, 20_000)
                client.decode()
                client.forget()
                self.assertTrue(client.fetch(reduce=3)["complete"])

    def test_arguments_that_make_no_sense(self):
        for url in ("", "https://127.0.0.1/a", "127.0.0.1/a", "http://127.0.0.1:99999/a"):
            with self.subTest(url=url), self.assertRaises(j2k.InvalidArgumentError):
                j2k.JpipClient(url)
        with self.assertRaisesRegex(j2k.InvalidArgumentError, "stream"):
            j2k.JpipClient("http://127.0.0.1/a", stream="jpx")
        client = j2k.JpipClient("http://127.0.0.1:1/a")
        for arguments in ({"max_bytes": 0}, {"timeout": 0}, {"timeout": float("nan")},
                          {"timeout": -1}):
            with self.subTest(arguments=arguments), self.assertRaises(j2k.InvalidArgumentError):
                client.fetch(**arguments)
        client.close()
        client.close()
        for call in (client.fetch, client.fetch_headers, client.image, client.decode,
                     client.forget):
            with self.assertRaisesRegex(j2k.InvalidArgumentError, "closed"):
                call()

    def test_every_exception_has_its_base(self):
        for name in ("Connection", "Protocol", "Status", "Changed", "Limit", "Stalled",
                     "Incomplete", "Catalogue", "Server"):
            self.assertEqual(getattr(j2k, f"Jpip{name}Error").__bases__, (j2k.JpipError,))
        self.assertEqual(j2k.JpipError.__bases__, (j2k.J2kError,))
        self.assertEqual(j2k.JpipTimeoutError.__bases__, (j2k.JpipConnectionError,))
        self.assertEqual(j2k.JpipCacheFullError.__bases__, (j2k.JpipLimitError,))


class Limits(JpipTest):
    def makers(self):
        def server(**limits):
            server = j2k.JpipServer({}, **limits)
            self.addCleanup(server.stop)
            return server

        return lambda **limits: j2k.JpipClient("http://127.0.0.1:1/a", **limits), server

    def test_each_limit_can_be_set(self):
        for make in self.makers():
            before = make().limits
            # Each is another number, so that no two can be confused.
            wanted = {name: index + 11 if isinstance(value, int) else index + 11.25
                      for index, (name, value) in enumerate(before.items())}
            self.assertEqual(make(**wanted).limits, wanted)
            for name, value in wanted.items():
                self.assertEqual(make(**{name: value}).limits, before | {name: value})

    def test_a_limit_that_there_is_not(self):
        for make in self.makers():
            with self.assertRaisesRegex(TypeError, "no limit speed"):
                make(speed=1)
            with self.assertRaises(TypeError):
                make(headers="many")
            with self.assertRaises(OverflowError):
                make(headers=-1)
        with self.assertRaisesRegex(j2k.InvalidArgumentError, "read_time"):
            self.makers()[0](read_time=0)

    def test_a_server_keeps_to_its_limits(self):
        with j2k.JpipServer(IMAGES, connections=1, idle_time=0.2) as server:
            with socket.create_connection(server.address, SOON) as idle, self.assertSoon():
                self.assertEqual(idle.recv(100), b"")


class Endings(JpipTest):
    """Waits that end early, and servers that stop."""

    def assertFree(self, address):
        # Whether nothing listens there. Another program may, but answers no JPIP.
        with j2k.JpipClient("http://{}:{}/tiles.j2c".format(*address), attempts=1) as client:
            with self.assertRaises(j2k.JpipError):
                client.fetch(timeout=SOON)

    def test_a_flag_ends_a_fetch(self):
        with silence() as server, self.assertSoon():
            client = j2k.JpipClient(server.url)
            flag = j2k.CancelFlag()
            canceller = threading.Thread(target=lambda: (server.asked.wait(), flag.cancel()))
            canceller.start()
            with self.assertRaises(j2k.CancelledError):
                client.fetch(cancel=flag)
            canceller.join()
        # One that is set already ends a call before it begins.
        with j2k.JpipServer(IMAGES) as server, j2k.JpipClient(server.url("tiles.j2c")) as client:
            for call in (client.fetch, client.fetch_headers):
                with self.assertRaises(j2k.CancelledError):
                    call(cancel=flag)
            self.assertEqual(client.bytes_received, 0)

    def test_an_interrupt_ends_a_fetch(self):
        # A shell starts its background jobs with the signal ignored.
        previous = signal.signal(signal.SIGINT, signal.default_int_handler)
        self.addCleanup(signal.signal, signal.SIGINT, previous)
        interrupts = [_thread.interrupt_main]
        if os.name == "posix":
            interrupts.append(lambda: os.kill(os.getpid(), signal.SIGINT))
        for interrupt in interrupts:
            with silence() as server, self.assertSoon():
                client = j2k.JpipClient(server.url)
                other = threading.Thread(target=lambda: (server.asked.wait(), interrupt()))
                other.start()
                with self.assertRaises(KeyboardInterrupt):
                    client.fetch()
                other.join()
                # The client is free again, and not in the middle of an answer.
                client.forget()

    def test_other_threads_run_meanwhile(self):
        with silence() as server:
            client = j2k.JpipClient(server.url)
            flag, errors = j2k.CancelFlag(), []

            def fetch():
                try:
                    client.fetch(cancel=flag)
                except j2k.CancelledError as error:
                    errors.append(error)

            fetching = threading.Thread(target=fetch)
            fetching.start()
            self.assertTrue(server.asked.wait(SOON))
            with self.assertSoon():
                self.assertEqual((client.image_size, client.bytes_held), (None, 0))
                # A second fetch waits for the first, and for no longer than told.
                with self.assertRaises(j2k.JpipTimeoutError):
                    client.fetch(timeout=0.2)
                flag.cancel()
                fetching.join()
            self.assertEqual(len(errors), 1)
            client.close()
            self.assertEqual(len(server.requests), 1)
            self.assertEqual((client.bytes_received, client.bytes_held), (0, 0))

    def test_threads_share_servers_and_clients(self):
        with j2k.JpipServer(IMAGES) as server:
            shared = j2k.JpipClient(server.url("tiles.j2c"))
            failures = []

            def work(index):
                try:
                    name = list(IMAGES)[index % 2]
                    window = {"region": (index * 9, index * 7, 80, 60)}
                    wanted = j2k.Decoder(IMAGES[name]).decode(**window)
                    with j2k.JpipClient(server.url(name)) as client:
                        client.fetch(**window)
                        self.assertSameImage(client.decode(**window), wanted)
                    shared.fetch(**window)
                    self.assertSameImage(shared.decode(**window),
                                         j2k.Decoder(IMAGES["tiles.j2c"]).decode(**window))
                except BaseException as error:
                    failures.append(error)

            threads = [threading.Thread(target=work, args=(index,)) for index in range(12)]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join()
            shared.close()
            self.assertEqual(failures, [])

    def test_a_server_stops_with_open_connections(self):
        server = j2k.JpipServer(IMAGES, stop_time=0.5)
        self.assertTrue(server.running)
        client = j2k.JpipClient(server.url("tiles.j2c"), attempts=1)
        client.fetch(reduce=2)
        with socket.create_connection(server.address, SOON) as silent, \
                socket.create_connection(server.address, SOON) as slow:
            slow.sendall(b"GET /tiles.j2c?fsiz=")
            stoppers = [threading.Thread(target=server.stop) for _ in range(3)]
            with self.assertSoon():
                for stopper in stoppers:
                    stopper.start()
                for stopper in stoppers:
                    stopper.join()
            self.assertFalse(server.running)
            for connection in (silent, slow):
                with contextlib.suppress(ConnectionError):
                    while connection.recv(4096):
                        pass
        # What the client holds is there still, and it finds no server.
        client.decode(reduce=2)
        with self.assertRaises(j2k.JpipConnectionError):
            client.fetch()
        client.close()
        server.stop()
        self.assertFree(server.address)

    def test_a_server_stops_at_the_end_of_a_block(self):
        with j2k.JpipServer(IMAGES) as server:
            pass
        self.assertFalse(server.running)
        self.assertFree(server.address)
        with self.assertRaisesRegex(ValueError, "of the block"):
            with j2k.JpipServer(IMAGES) as server:
                raise ValueError("of the block")
        self.assertFalse(server.running)

    def test_a_server_stops_when_nothing_holds_it(self):
        server = j2k.JpipServer(IMAGES)
        address = server.address
        del server
        gc.collect()
        self.assertFree(address)

    def run_script(self, script):
        """Run a script that has a server of one image and a client of it."""
        environment = os.environ | {"PYTHONPATH": os.pathsep.join(filter(None, sys.path))}
        beginning = (
            "import os, sys, threading, time\n"
            "import emuella_j2k as j2k\n"
            "samples = memoryview(bytes(range(256)) * 16).cast('B', shape=[64, 64])\n"
            "image = j2k.Encoder().encode(samples)\n"
            "server = j2k.JpipServer({'image': image})\n"
            "client = j2k.JpipClient(server.url('image'))\n"
        )
        with self.assertSoon(60):
            return subprocess.run([sys.executable, "-c", beginning + script], env=environment,
                                  capture_output=True, text=True, timeout=120)

    def test_the_end_of_the_interpreter_stops_servers(self):
        for script in (
            "client.fetch()\nprint('done')",
            # Nothing but the end finds these.
            "kept = [server]; kept.append(kept)\ndel server\nclient.fetch()\nprint('done')",
            # A thread that Python does not wait for has a client that waits.
            "import socket\nlistener = socket.create_server(('127.0.0.1', 0))\n"
            "other = j2k.JpipClient('http://127.0.0.1:%d/a' % listener.getsockname()[1])\n"
            "threading.Thread(target=other.fetch, daemon=True).start()\n"
            "listener.accept()\nprint('done')",
            "client.fetch()\nprint('done')\nsys.exit(0)",
        ):
            with self.subTest(script=script):
                done = self.run_script(script)
                self.assertEqual((done.returncode, done.stdout, done.stderr), (0, "done\n", ""))

    @unittest.skipUnless(hasattr(os, "fork"), "there is no fork")
    def test_a_fork_leaves_both_to_their_process(self):
        done = self.run_script(
            "import socket\n"
            "client.fetch_headers()\n"
            # Another client is in the middle of a fetch meanwhile.
            "listener = socket.create_server(('127.0.0.1', 0))\n"
            "busy = j2k.JpipClient('http://127.0.0.1:%d/a' % listener.getsockname()[1])\n"
            "threading.Thread(target=busy.fetch, daemon=True).start()\n"
            "listener.accept()\n"
            "child = os.fork()\n"
            "if child == 0:\n"
            "    assert not server.running\n"
            "    server.stop()\n"
            "    for old in (client, busy):\n"
            "        for call in (old.fetch, old.fetch_headers, old.image, old.decode, old.forget):\n"
            "            try:\n"
            "                call()\n"
            "            except j2k.InvalidArgumentError as error:\n"
            "                assert 'process' in str(error)\n"
            "            else:\n"
            "                sys.exit(8)\n"
            "        old.close()\n"
            "    with j2k.JpipClient(client.url) as new:\n"
            "        assert new.fetch()['complete']\n"
            "        assert new.image() == image\n"
            "    del server, client, busy, old, new\n"
            "    sys.exit(7)\n"
            "assert os.waitstatus_to_exitcode(os.waitpid(child, 0)[1]) == 7\n"
            "assert client.fetch()['complete']\n"
            "assert client.image() == image\n"
            "print('done')"
        )
        self.assertEqual((done.returncode, done.stdout), (0, "done\n"), done.stderr)


if __name__ == "__main__":
    unittest.main()
