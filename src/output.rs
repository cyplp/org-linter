//! Output of the command line, which must survive a reader going away.

use std::io::{self, ErrorKind, Write};

/// Writer that silently drops its output once the reader is gone.
///
/// Rust ignores `SIGPIPE`: when the reader of a pipe exits early, as `head`
/// does in `org-linter notes | head`, writes fail with `BrokenPipe` and
/// `println!` panics. The rest of the output has nowhere to go, which is not
/// an error: later writes succeed without doing anything, so the command can
/// finish its work and exit with its usual status. Other errors, such as a
/// full disk, are still returned.
pub struct QuietWhenClosed<W: Write> {
    inner: W,
    is_closed: bool,
}

impl<W: Write> QuietWhenClosed<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            is_closed: false,
        }
    }

    /// Run `operation` on the inner writer, unless the reader is gone, in
    /// which case `value_when_closed` stands for its result.
    fn unless_closed<T>(
        &mut self,
        value_when_closed: T,
        operation: impl FnOnce(&mut W) -> io::Result<T>,
    ) -> io::Result<T> {
        if self.is_closed {
            return Ok(value_when_closed);
        }
        match operation(&mut self.inner) {
            Err(err) if err.kind() == ErrorKind::BrokenPipe => {
                self.is_closed = true;
                Ok(value_when_closed)
            }
            result => result,
        }
    }
}

impl<W: Write> Write for QuietWhenClosed<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.unless_closed(buf.len(), |inner| inner.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.unless_closed((), Write::flush)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writer failing every call with the same error, counting the writes.
    struct FailingWriter {
        error_kind: ErrorKind,
        write_count: usize,
    }

    impl FailingWriter {
        fn new(error_kind: ErrorKind) -> Self {
            Self {
                error_kind,
                write_count: 0,
            }
        }
    }

    impl Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            self.write_count += 1;
            Err(self.error_kind.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(self.error_kind.into())
        }
    }

    #[test]
    fn output_after_a_broken_pipe_is_dropped() {
        let mut out = QuietWhenClosed::new(FailingWriter::new(ErrorKind::BrokenPipe));

        let are_ok = [
            writeln!(out, "first").is_ok(),
            writeln!(out, "second").is_ok(),
            out.flush().is_ok(),
        ];

        // Once the pipe is known to be broken, nothing reaches it anymore.
        assert_eq!((are_ok, out.inner.write_count), ([true, true, true], 1));
    }

    #[test]
    fn other_errors_are_returned() {
        let mut out = QuietWhenClosed::new(FailingWriter::new(ErrorKind::StorageFull));

        let error_kind = writeln!(out, "text").map_err(|err| err.kind());

        assert_eq!(error_kind, Err(ErrorKind::StorageFull));
    }
}
