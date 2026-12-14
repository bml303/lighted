//! Writing to a program's input from a thread, so that the event loop
//! never waits for the program to read.
//!
//! A write to a pipe or a pseudo-terminal waits while its buffer is full,
//! which it is for as long as the program at the other end does not read.
//! For the terminal that is a paste of some kilobytes into a build or a
//! server; for a language server, one that hangs or is itself waiting to
//! write. On the event loop, such a write was the window frozen, with no
//! key to end it.

use std::io::Write;
use std::sync::mpsc::{Sender, channel};

/// Start a thread that writes to `writer`, and return where to send what
/// it is to write: written in the order sent, each flushed. Sending fails
/// once writing has (the program gone). The thread ends then, or when the
/// sender is dropped.
pub(crate) fn start(mut writer: impl Write + Send + 'static) -> Sender<Vec<u8>> {
    let (tx, written) = channel::<Vec<u8>>();
    std::thread::spawn(move || {
        for bytes in written {
            if writer
                .write_all(&bytes)
                .and_then(|_| writer.flush())
                .is_err()
            {
                break;
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::{Duration, Instant};

    /// An input whose buffer is full until the program reads.
    struct Full {
        reads: mpsc::Receiver<()>,
        got: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for Full {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.reads.recv().map_err(std::io::Error::other)?;
            self.got.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn writing_to_a_program_that_does_not_read_does_not_wait() {
        let (read, reads) = mpsc::channel();
        let got = Arc::new(Mutex::new(Vec::new()));
        let writer = start(Full {
            reads,
            got: got.clone(),
        });
        // A paste, and the Ctrl+C after it: both return at once (on the
        // event loop, the first waited here for the program to read).
        writer.send(b"a long paste".to_vec()).unwrap();
        writer.send(vec![0x03]).unwrap();
        assert!(got.lock().unwrap().is_empty());
        // Once it reads, it gets them in the order they were sent in.
        read.send(()).unwrap();
        read.send(()).unwrap();
        let waited = Instant::now();
        while got.lock().unwrap().len() < 13 && waited.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(*got.lock().unwrap(), b"a long paste\x03");

        // The program gone: writing fails, and then sending does.
        drop(read);
        let waited = Instant::now();
        while writer.send(vec![b'x']).is_ok() && waited.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(writer.send(vec![b'x']).is_err());
    }
}
