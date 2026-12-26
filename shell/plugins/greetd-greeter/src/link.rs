//! The socket to greetd, on two workers so that the plugin thread never waits on it.
//!
//! The reader connects, hands the writer a clone of the stream, and then blocks reading replies. The writer blocks on a channel of
//! requests and writes each frame. What either sees is queued as an [`Event`] and the shell is woken; the plugin thread takes the
//! queue in its next turn ([`Link::take`]). A request sent before the connection is made waits in the writer and goes out in order
//! once the stream arrives.
//!
//! Dropping a [`Link`] stops both: the reader's socket is shut down under its `read`, and the writer is sent a quit.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use bingux_shell_host::{LateWaker, Stop, Worker};

use crate::greetd::{Reply, Request, read_reply};

/// What the socket tells the plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A reply from greetd.
    Reply(Reply),
    /// The socket could not be made, broke, or ended: the text says how. greetd is not there for the greeter any more.
    Lost(String),
}

/// What the writer is told.
enum Out {
    Stream(UnixStream),
    Request(Request),
    Quit,
}

/// The connection to greetd, as the plugin thread sees it.
pub struct Link {
    out: Option<Sender<Out>>,
    queue: Arc<Mutex<Vec<Event>>>,
    _workers: Vec<Worker>,
}

fn push(queue: &Mutex<Vec<Event>>, waker: &LateWaker, event: Event) {
    queue
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(event);
    waker.wake();
}

impl Link {
    /// A link that connects to `socket` and starts the two workers; with no socket there is nothing to connect to and
    /// every request is dropped (the greeter says that sign-in is not available).
    pub fn open(socket: Option<PathBuf>, waker: LateWaker) -> Self {
        let queue = Arc::new(Mutex::new(Vec::new()));
        let Some(socket) = socket else {
            return Self {
                out: None,
                queue,
                _workers: Vec::new(),
            };
        };
        let (tx, rx) = mpsc::channel();
        let mut workers = Vec::new();
        let held: Arc<Mutex<Option<UnixStream>>> = Arc::new(Mutex::new(None));

        let (reader_queue, reader_waker, reader_tx, reader_held) = (
            Arc::clone(&queue),
            waker.clone(),
            tx.clone(),
            Arc::clone(&held),
        );
        let shutting = Arc::clone(&held);
        let reader = Worker::spawn(
            "greetd-read",
            // A read that waits ends when the socket is shut down under it.
            move || {
                if let Some(stream) = shutting
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take()
                {
                    let _ = stream.shutdown(std::net::Shutdown::Both);
                }
            },
            move |stop| {
                read_loop(
                    &socket,
                    &reader_queue,
                    &reader_waker,
                    &reader_tx,
                    &reader_held,
                    stop,
                )
            },
        );

        let (writer_queue, writer_waker) = (Arc::clone(&queue), waker);
        let quit = tx.clone();
        let writer = Worker::spawn(
            "greetd-write",
            move || {
                let _ = quit.send(Out::Quit);
            },
            move |_| write_loop(&rx, &writer_queue, &writer_waker),
        );
        for spawned in [reader, writer] {
            match spawned {
                Ok(worker) => workers.push(worker),
                Err(error) => push(
                    &queue,
                    &LateWaker::new(),
                    Event::Lost(format!("a thread for greetd could not start: {error}")),
                ),
            }
        }
        Self {
            out: Some(tx),
            queue,
            _workers: workers,
        }
    }

    /// Whether a socket was asked for at all.
    pub fn configured(&self) -> bool {
        self.out.is_some()
    }

    /// Queues `request` for the writer. It goes out as soon as the connection is there.
    pub fn send(&self, request: Request) {
        if let Some(out) = &self.out {
            let _ = out.send(Out::Request(request));
        }
    }

    /// The events since the last call, in order.
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.queue.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn read_loop(
    socket: &PathBuf,
    queue: &Mutex<Vec<Event>>,
    waker: &LateWaker,
    writer: &Sender<Out>,
    held: &Mutex<Option<UnixStream>>,
    stop: &Stop,
) {
    let mut stream = match UnixStream::connect(socket) {
        Ok(stream) => stream,
        Err(error) => {
            if !stop.is_set() {
                push(
                    queue,
                    waker,
                    Event::Lost(format!(
                        "greetd is not reachable at {}: {error}",
                        socket.display()
                    )),
                );
            }
            return;
        }
    };
    let (Ok(for_writer), Ok(for_shutdown)) = (stream.try_clone(), stream.try_clone()) else {
        push(
            queue,
            waker,
            Event::Lost("the socket could not be shared".to_owned()),
        );
        return;
    };
    *held.lock().unwrap_or_else(PoisonError::into_inner) = Some(for_shutdown);
    if stop.is_set() {
        return;
    }
    let _ = writer.send(Out::Stream(for_writer));
    loop {
        match read_reply(&mut stream) {
            Ok(Some(reply)) => push(queue, waker, Event::Reply(reply)),
            Ok(None) => {
                if !stop.is_set() {
                    push(
                        queue,
                        waker,
                        Event::Lost("greetd closed the connection".to_owned()),
                    );
                }
                return;
            }
            Err(error) => {
                if !stop.is_set() {
                    push(
                        queue,
                        waker,
                        Event::Lost(format!("greetd's connection failed: {error}")),
                    );
                }
                return;
            }
        }
    }
}

fn write_loop(rx: &Receiver<Out>, queue: &Mutex<Vec<Event>>, waker: &LateWaker) {
    let mut stream: Option<UnixStream> = None;
    let mut backlog: Vec<Request> = Vec::new();
    let write = |stream: &mut UnixStream, request: &Request| -> bool {
        stream.write_all(&request.encode()).is_ok() && stream.flush().is_ok()
    };
    while let Ok(told) = rx.recv() {
        match told {
            Out::Quit => return,
            Out::Stream(mut connected) => {
                for request in backlog.drain(..) {
                    if !write(&mut connected, &request) {
                        push(
                            queue,
                            waker,
                            Event::Lost("greetd did not take a request".to_owned()),
                        );
                        return;
                    }
                }
                stream = Some(connected);
            }
            Out::Request(request) => match stream.as_mut() {
                Some(connected) => {
                    if !write(connected, &request) {
                        push(
                            queue,
                            waker,
                            Event::Lost("greetd did not take a request".to_owned()),
                        );
                        return;
                    }
                }
                None => backlog.push(request),
            },
        }
    }
}
