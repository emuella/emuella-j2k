use std::{
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// A listener on the loopback interface with a thread that answers one
/// connection after another, until this is dropped.
///
/// Other programs may connect to its port. Connections that do not begin with a
/// request are passed over, also when they stay open.
pub struct Listener {
    pub address: SocketAddr,
    stopping: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    /// `answer` has the number of the connection among those with a request, from
    /// 0. Nothing of the request has been taken from it.
    pub fn start(mut answer: impl FnMut(usize, TcpStream) + Send + 'static) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let ours = Arc::clone(&stopping);
        let thread = thread::spawn(move || {
            let (mut silent, mut number) = (Vec::new(), 0);
            while !ours.load(Ordering::SeqCst) {
                while let Ok((stream, _)) = listener.accept() {
                    if stream.set_nonblocking(true).is_ok() {
                        silent.push(stream);
                    }
                }
                for stream in std::mem::take(&mut silent) {
                    match begins(&stream) {
                        Some(true) => {
                            stream.set_nonblocking(false).unwrap();
                            answer(number, stream);
                            number += 1;
                        }
                        Some(false) => {}
                        None => silent.push(stream),
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        });
        Self {
            address,
            stopping,
            thread: Some(thread),
        }
    }
}

/// Whether what has come begins a request, or none when that is not known yet.
fn begins(stream: &TcpStream) -> Option<bool> {
    let mut start = [0; 4];
    match stream.peek(&mut start) {
        Ok(4) => Some(matches!(&start, b"GET " | b"POST")),
        Ok(1..) => None,
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => None,
        _ => Some(false),
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let result = self.thread.take().unwrap().join();
        assert!(result.is_ok() || thread::panicking());
    }
}
