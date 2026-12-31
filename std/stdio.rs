//! Nothing to read, and what is written to the error output, a panic above all,
//! goes to the log of the system.
use crate::io::{self, BorrowedCursor};
use crate::sys::osaiku;

pub struct Stdin;
pub struct Stdout;
pub struct Stderr;

impl Stdin {
    pub const fn new() -> Stdin {
        Stdin
    }
}
impl io::Read for Stdin {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Ok(0)
    }
    fn read_buf(&mut self, _: BorrowedCursor<'_>) -> io::Result<()> {
        Ok(())
    }
}
impl Stdout {
    pub const fn new() -> Stdout {
        Stdout
    }
}
impl io::Write for Stdout {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Stderr {
    pub const fn new() -> Stderr {
        Stderr
    }
}
impl io::Write for Stderr {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        osaiku::log(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub const STDIN_BUF_SIZE: usize = 0;
pub fn is_ebadf(_: &io::Error) -> bool {
    true
}
pub fn panic_output() -> Option<impl io::Write> {
    Some(io::LineWriter::with_capacity(512, Stderr))
}
