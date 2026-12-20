//! The graphics cards of the computer. Request GPU_RENDER in the application
//! manifest. The answer says what can draw now. It opens no card: drawing on the
//! one of the desktop needs [`crate::gpu_painter`], and pictures of another one
//! come from [`crate::gpu_frames`].
use osaiku_gpu_protocol::cards::{request, BYTES};
pub use osaiku_gpu_protocol::cards::{Card, Cards, Kind, State};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The system looks at its cards and drivers now. Ask again in a moment.
    Busy,
    /// The system knows no such question, or it does not answer this
    /// application. A system before 2026121641 cannot say which one it is.
    Unavailable,
    Protocol,
}

/// One synchronous exchange of a record.
pub trait Transport {
    fn exchange(&mut self, record: &mut [u8; BYTES]) -> isize;
}
impl<F: FnMut(&mut [u8; BYTES]) -> isize> Transport for F {
    fn exchange(&mut self, record: &mut [u8; BYTES]) -> isize {
        self(record)
    }
}

pub struct Native;
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
impl Transport for Native {
    fn exchange(&mut self, record: &mut [u8; BYTES]) -> isize {
        // SAFETY: the buffer is exclusive and stays writable through the trap.
        unsafe {
            crate::raw::syscall(
                osaiku_gpu_protocol::channel::SYSCALL,
                [
                    osaiku_gpu_protocol::cards::SELECTOR,
                    record.as_mut_ptr() as u64,
                    BYTES as u64,
                    0,
                    0,
                ],
            ) as isize
        }
    }
}

/// All cards at this moment. Asking is cheap, but once in two seconds is enough.
pub fn list(transport: &mut impl Transport) -> Result<Cards, Error> {
    let mut record = request();
    match transport.exchange(&mut record) {
        crate::abi::SYSCALL_OK => Cards::decode(&record).ok_or(Error::Protocol),
        crate::abi::SYSCALL_ERR_BUSY => Err(Error::Busy),
        _ => Err(Error::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_answer_of_the_system_has_its_meaning() {
        use crate::abi::*;
        let cards = Cards::new([Card::new(7, Kind::Dedicated, State::Off, false, "")]);
        let mut good = |record: &mut [u8; BYTES]| {
            assert!(osaiku_gpu_protocol::cards::requested(record));
            *record = cards.encode();
            SYSCALL_OK
        };
        assert_eq!(list(&mut good), Ok(cards));
        for (code, error) in [
            (SYSCALL_OK, Error::Protocol),
            (SYSCALL_ERR_BUSY, Error::Busy),
            (SYSCALL_ERR_PERMISSION_DENIED, Error::Unavailable),
            (SYSCALL_ERR_NOT_SUPPORTED, Error::Unavailable),
        ] {
            assert_eq!(list(&mut |_: &mut [u8; BYTES]| code), Err(error));
        }
    }
}
