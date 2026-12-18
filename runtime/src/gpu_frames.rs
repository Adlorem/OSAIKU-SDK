//! Finished pictures of a secondary GPU. Request GPU_RENDER in the
//! application manifest. The operator turns the pictures on in Device
//! Manager, for one application at a time and at most until restart.
//!
//! The driver of that adapter decides what it draws and at which size. The
//! host asks it for the next picture only after this application took the
//! last one, so calling [`Frames::take`] sets the pace. Each picture is a
//! copy: nothing of the device is mapped and no pixel changes later.
use osaiku_gpu_protocol::frames::{op, request, status, Reply, BYTES};

/// One picture that was copied to the caller.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Frame {
    /// The system device ID of the adapter that drew it.
    pub device: u64,
    pub width: u32,
    pub height: u32,
    /// Grows with every picture. A gap means that another one was lost.
    pub number: u64,
    /// Drawing, as reported by the driver. It only informs.
    pub draw_us: u32,
    /// The copy to the computer by the clock of the device.
    pub copy_ns: u32,
    /// From the start of that copy to the interrupt, if one arrived.
    pub signal_us: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Next {
    Frame(Frame),
    /// Nothing new yet. The pixels were not changed.
    Wait,
    /// Pictures exist, but with another size than the buffer.
    Size {
        device: u64,
        width: u32,
        height: u32,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The operator has not turned the pictures on, or they have ended.
    Unavailable,
    /// Another application takes the pictures.
    Busy,
    PermissionDenied,
    Protocol,
    Transport(isize),
}

/// One synchronous exchange of a record, and of pixels for a request.
pub trait Transport {
    fn exchange(&mut self, record: &mut [u8; BYTES], pixels: &mut [u32]) -> isize;
}
impl<F: FnMut(&mut [u8; BYTES], &mut [u32]) -> isize> Transport for F {
    fn exchange(&mut self, record: &mut [u8; BYTES], pixels: &mut [u32]) -> isize {
        self(record, pixels)
    }
}

pub struct Native;
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
impl Transport for Native {
    fn exchange(&mut self, record: &mut [u8; BYTES], pixels: &mut [u32]) -> isize {
        // SAFETY: both buffers are exclusive and stay writable through the
        // whole trap. Every bit pattern is a valid pixel.
        unsafe {
            crate::raw::syscall(
                osaiku_gpu_protocol::channel::SYSCALL,
                [
                    osaiku_gpu_protocol::frames::SELECTOR,
                    record.as_mut_ptr() as u64,
                    BYTES as u64,
                    pixels.as_mut_ptr() as u64,
                    size_of_val(pixels) as u64,
                ],
            ) as isize
        }
    }
}

/// The pictures belong to the calling process until it closes them or exits.
pub struct Frames<T = Native> {
    transport: T,
    open: bool,
}
impl<T: Transport> Frames<T> {
    pub const fn new(transport: T) -> Self {
        Self {
            transport,
            open: false,
        }
    }

    /// Take the newest picture, as rows without gaps of opaque ARGB pixels
    /// with blue in the lowest byte. Call it again later after `Wait`. An
    /// empty buffer only asks for the size.
    pub fn take(&mut self, pixels: &mut [u32]) -> Result<Next, Error> {
        let reply = self.send(op::TAKE, pixels)?;
        let next = match reply.status {
            status::READY if reply.size() == Some(size_of_val(pixels)) => Next::Frame(Frame {
                device: reply.device,
                width: reply.width,
                height: reply.height,
                number: reply.number,
                draw_us: reply.draw_us,
                copy_ns: reply.copy_ns,
                signal_us: (reply.signal_us != 0).then_some(reply.signal_us),
            }),
            status::WAIT => Next::Wait,
            status::SIZE => Next::Size {
                device: reply.device,
                width: reply.width,
                height: reply.height,
            },
            status::UNAVAILABLE => {
                self.open = false;
                return Err(Error::Unavailable);
            }
            status::BUSY => return Err(Error::Busy),
            _ => return Err(Error::Protocol),
        };
        self.open = true;
        Ok(next)
    }

    /// Let another application use the pictures.
    pub fn close(&mut self) -> Result<(), Error> {
        if !core::mem::take(&mut self.open) {
            return Ok(());
        }
        match self.send(op::CLOSE, &mut [])?.status {
            status::CLOSED => Ok(()),
            _ => Err(Error::Protocol),
        }
    }

    fn send(&mut self, op: u32, pixels: &mut [u32]) -> Result<Reply, Error> {
        use crate::abi::*;
        let mut record = request(op);
        match self.transport.exchange(&mut record, pixels) {
            SYSCALL_OK => Reply::decode(&record).ok_or(Error::Protocol),
            SYSCALL_ERR_PERMISSION_DENIED => Err(Error::PermissionDenied),
            // A host without this call refuses the mailbox arguments.
            SYSCALL_ERR_NOT_SUPPORTED => Err(Error::Unavailable),
            code if code < 0 => Err(Error::Transport(code)),
            _ => Err(Error::Protocol),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osaiku_gpu_protocol::frames::requested;

    #[test]
    fn a_picture_needs_the_exact_buffer_and_every_refusal_has_a_name() {
        let answer = |status| Reply {
            status,
            device: 9,
            width: 64,
            height: 64,
            number: 3,
            draw_us: 40,
            copy_ns: 50,
            signal_us: 0,
        };
        for (status, length, expected) in [
            (
                status::READY,
                4096,
                Ok(Next::Frame(Frame {
                    device: 9,
                    width: 64,
                    height: 64,
                    number: 3,
                    draw_us: 40,
                    copy_ns: 50,
                    signal_us: None,
                })),
            ),
            (status::READY, 4095, Err(Error::Protocol)),
            (
                status::SIZE,
                0,
                Ok(Next::Size {
                    device: 9,
                    width: 64,
                    height: 64,
                }),
            ),
            (status::WAIT, 4096, Ok(Next::Wait)),
            (status::UNAVAILABLE, 4096, Err(Error::Unavailable)),
            (status::BUSY, 4096, Err(Error::Busy)),
            (status::CLOSED, 4096, Err(Error::Protocol)),
        ] {
            let mut frames = Frames::new(|record: &mut [u8; BYTES], _: &mut [u32]| {
                assert_eq!(requested(record), Some(op::TAKE));
                *record = answer(status).encode();
                0
            });
            assert_eq!(frames.take(&mut [0; 4096][..length]), expected, "{status}");
        }
        let mut denied = Frames::new(|_: &mut [u8; BYTES], _: &mut [u32]| {
            crate::abi::SYSCALL_ERR_PERMISSION_DENIED
        });
        assert_eq!(denied.take(&mut []), Err(Error::PermissionDenied));
    }

    #[test]
    fn only_an_open_client_closes_and_only_once() {
        let mut calls = 0;
        {
            let mut frames = Frames::new(|record: &mut [u8; BYTES], _: &mut [u32]| {
                calls += 1;
                let status = if requested(record) == Some(op::CLOSE) {
                    status::CLOSED
                } else {
                    status::WAIT
                };
                *record = Reply {
                    status,
                    ..Reply::default()
                }
                .encode();
                0
            });
            frames.close().unwrap();
            assert_eq!(frames.take(&mut []), Ok(Next::Wait));
            frames.close().unwrap();
            frames.close().unwrap();
        }
        assert_eq!(calls, 2);
    }
}
