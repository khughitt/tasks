//! A test observer: a socket the debug build reports named events to, and pauses at
//! barriers on until the test resumes it.

use serde_json::Value;
use std::{
    io::{Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    process::{Child, Output},
    time::{Duration, Instant},
};

// Every stopped child is reaped, including an assertion or observer failure.
pub struct Running(pub Option<Child>);
impl Running {
    pub fn output(mut self) -> Output {
        self.0.take().unwrap().wait_with_output().unwrap()
    }
    pub fn finished(&mut self) -> bool {
        self.0.as_mut().unwrap().try_wait().unwrap().is_some()
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
pub struct Observation {
    pub stream: UnixStream,
    pub value: Value,
}
impl Observation {
    pub fn resume(mut self) {
        if self.value["barrier"] == true {
            self.stream.write_all(b"+").unwrap();
        }
    }
}
pub fn read(mut stream: UnixStream) -> Observation {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut line = Vec::new();
    loop {
        let mut b = [0];
        stream.read_exact(&mut b).unwrap();
        if b[0] == b'\n' {
            break;
        }
        line.push(b[0]);
        assert!(line.len() < 4096);
    }
    Observation {
        value: serde_json::from_slice(&line).unwrap(),
        stream,
    }
}
pub fn event(listener: &UnixListener, child: &mut Running, wanted: &str) -> Observation {
    event_until(listener, child, wanted, Duration::from_secs(30))
}
pub fn event_until(
    listener: &UnixListener,
    child: &mut Running,
    wanted: &str,
    timeout: Duration,
) -> Observation {
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let observation = read(stream);
                if observation.value["event"] == wanted {
                    return observation;
                }
                observation.resume();
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(!child.finished(), "the child exited before {wanted}");
                assert!(
                    Instant::now() < deadline,
                    "the child never reached {wanted}"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("observer accept: {e}"),
        }
    }
}
pub fn drain(listener: &UnixListener, child: Running) -> Output {
    collect(listener, child).0
}
/// Runs the child to its end, resuming every barrier, and returns the events it reported.
pub fn collect(listener: &UnixListener, mut child: Running) -> (Output, Vec<Value>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut events = Vec::new();
    loop {
        // Checked before accepting, so events queued by an exited child are still read.
        let finished = child.finished();
        match listener.accept() {
            Ok((stream, _)) => {
                let observation = read(stream);
                events.push(observation.value.clone());
                observation.resume();
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if finished {
                    return (child.output(), events);
                }
                assert!(Instant::now() < deadline, "the child did not finish");
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("observer accept: {e}"),
        }
    }
}
pub fn finish(listener: &UnixListener, child: Running) -> Output {
    let out = drain(listener, child);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
pub fn listener(path: &Path) -> UnixListener {
    let listener = UnixListener::bind(path).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}
pub fn wait(mut child: Running) -> Output {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !child.finished() {
        assert!(Instant::now() < deadline, "unrelated writer did not finish");
        std::thread::sleep(Duration::from_millis(5));
    }
    let out = child.output();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
