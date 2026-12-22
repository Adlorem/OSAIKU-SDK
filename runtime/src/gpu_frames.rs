//! Finished pictures of a secondary GPU. Request GPU_RENDER in the
//! application manifest. The driver of that adapter starts with the system, and
//! one application at a time gets its pictures. [`crate::gpu_cards`] says which
//! adapter that is and why it may have none.
//!
//! What it draws is the scene that the application sends with
//! [`crate::gpu_3d::Card`], or a picture of the driver itself if the driver or
//! the system takes no scene. [`Frames::wish`] names the size that the window
//! needs, and some drivers follow it. The host asks for
//! the next picture only after this application took the last one, so calling
//! [`Frames::take`] sets the pace. Each picture is a copy: nothing of the
//! device is mapped and no pixel changes later.
//!
//! A window that the GPU of the desktop draws needs no copy: after
//! [`Frames::keep`] that GPU reads the picture where the other one has left it.
//! With [`Frames::layer`] the window is not even drawn again: the desktop puts
//! each new picture into its layer.
use osaiku_gpu_protocol::frames::{op, status, Reply, Request, BYTES};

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
    /// How many pictures the desktop has shown in the layer of this window.
    /// Zero without a layer.
    pub shown: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Next {
    Frame(Frame),
    /// Nothing new yet. The pixels were not changed.
    Wait,
    /// The GPU of the desktop cannot read these pictures, so take them.
    Copy,
    /// Pictures exist, but with another size than the buffer.
    Size {
        device: u64,
        width: u32,
        height: u32,
    },
}

/// What the card did with a request of a scene.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sent {
    /// Taken, with the number of the scene for `begin`.
    Taken(u64),
    /// The card has not read the packet before. Send this one again later.
    Wait,
    /// The driver of this card draws its own pictures. Take them.
    Plain,
    /// The card has refused a packet of this scene. Begin another one.
    Refused,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The adapter does not draw now: it starts, it is switched off, or it has
    /// failed.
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
    wish: Option<(u32, u32)>,
    /// The host does not know wishes.
    plain: bool,
}
impl<T: Transport> Frames<T> {
    pub const fn new(transport: T) -> Self {
        Self {
            transport,
            open: false,
            wish: None,
            plain: false,
        }
    }

    /// Ask for pictures of this size from now on. A driver may have only one
    /// size, so the answers of [`Frames::take`] still decide: after
    /// `Next::Size` use a buffer of that size. A picture that was drawn for an
    /// earlier wish never arrives.
    pub fn wish(&mut self, width: u32, height: u32) {
        self.wish = (width != 0 && height != 0).then_some((width, height));
    }

    /// Take the newest picture, as rows without gaps of opaque ARGB pixels
    /// with blue in the lowest byte. Call it again later after `Wait`. An
    /// empty buffer only asks for the size.
    pub fn take(&mut self, pixels: &mut [u32]) -> Result<Next, Error> {
        let bytes = size_of_val(pixels);
        let reply = self.send(op::TAKE, pixels)?;
        self.next(reply, |size| size == bytes)
    }

    /// Keep the newest picture where it is, for [`crate::gpu_painter::picture`]
    /// in the next frames of this window. The one before it is given back. A
    /// kept picture does not change until the next call of `keep`, `take` or
    /// `close`.
    pub fn keep(&mut self) -> Result<Next, Error> {
        self.in_place(op::KEEP)
    }

    /// The window has a layer for the pictures, from
    /// [`crate::gpu_painter::layer`]. While they `run`, the desktop shows each
    /// new one there, without another frame of the window and without another
    /// call. Otherwise the last one stays, and a new one is drawn only for
    /// another [`Frames::wish`].
    ///
    /// `Next::Frame` describes the newest finished picture and counts what the
    /// desktop has shown. Draw the window with the layer after the first one.
    /// Call this again only to change something or to read the count.
    pub fn layer(&mut self, run: bool) -> Result<Next, Error> {
        self.in_place(if run { op::FLOW } else { op::STILL })
    }

    /// Draw an own scene on the card from now on, with packets of
    /// [`Frames::scene`]. The card forgets the resources of an earlier one.
    /// [`crate::gpu_3d::Card`] does all of this.
    pub fn begin(&mut self) -> Result<Sent, Error> {
        self.scene_request(op::BEGIN, &mut [])
    }
    /// Check a scene after its last submission, also while the window stands
    /// still. A refusal may arrive after the host queued the packet. A driver
    /// that has restarted has no scene. Older hosts answer `Sent::Plain`.
    pub fn scene_status(&mut self) -> Result<Sent, Error> {
        self.scene_request(op::CHECK, &mut [])
    }
    /// One packet of the scene, as words without gaps. `Sent::Wait` means that
    /// the card has not read the one before, and nothing of this one was read.
    pub fn scene(&mut self, packet: &mut [u32]) -> Result<Sent, Error> {
        if packet.is_empty() || size_of_val(packet) > osaiku_gpu_protocol::frames::PACKET_BYTES {
            return Err(Error::Protocol);
        }
        self.scene_request(op::SCENE, packet)
    }
    fn scene_request(&mut self, op: u32, packet: &mut [u32]) -> Result<Sent, Error> {
        let reply = match self.send(op, packet) {
            Ok(reply) => reply,
            // An older host does not know the request.
            Err(Error::Transport(crate::abi::SYSCALL_ERR_INVALID_BUFFER)) => {
                return Ok(Sent::Plain)
            }
            Err(error) => return Err(error),
        };
        let sent = match reply.status {
            status::READY => Sent::Taken(reply.number),
            status::WAIT => Sent::Wait,
            status::PLAIN => Sent::Plain,
            status::REFUSED => Sent::Refused,
            status::UNAVAILABLE => {
                self.open = false;
                return Err(Error::Unavailable);
            }
            status::BUSY => return Err(Error::Busy),
            _ => return Err(Error::Protocol),
        };
        self.open = true;
        Ok(sent)
    }

    fn in_place(&mut self, op: u32) -> Result<Next, Error> {
        match self.send(op, &mut []) {
            Ok(reply) if reply.status == status::COPY => Ok(Next::Copy),
            Ok(reply) => self.next(reply, |_| true),
            // An older host takes this request for a broken one.
            Err(Error::Transport(crate::abi::SYSCALL_ERR_INVALID_BUFFER)) => Ok(Next::Copy),
            Err(error) => Err(error),
        }
    }

    fn next(&mut self, reply: Reply, fits: impl Fn(usize) -> bool) -> Result<Next, Error> {
        let next = match reply.status {
            status::READY if reply.size().is_some_and(fits) => Next::Frame(Frame {
                device: reply.device,
                width: reply.width,
                height: reply.height,
                number: reply.number,
                draw_us: reply.draw_us,
                copy_ns: reply.copy_ns,
                signal_us: (reply.signal_us != 0).then_some(reply.signal_us),
                shown: reply.shown,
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
        let size = self
            .wish
            .filter(|_| !matches!(op, op::CLOSE | op::CHECK) && !(op == op::TAKE && self.plain));
        let mut record = Request { op, size }.encode();
        let mut code = self.transport.exchange(&mut record, pixels);
        if code == SYSCALL_ERR_INVALID_BUFFER && size.is_some() && op == op::TAKE {
            // An older host takes a request with a wish for a broken one.
            let plain = Request { op, size: None };
            record = plain.encode();
            code = self.transport.exchange(&mut record, pixels);
            self.plain = code == SYSCALL_OK;
        }
        match code {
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
            shown: 0,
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
                    shown: 0,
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
    fn a_wish_is_repeated_and_an_older_host_is_asked_without_it() {
        for old in [false, true] {
            let (mut asked, mut count) = ([(0, None); 5], 0);
            let mut frames = Frames::new(|record: &mut [u8; BYTES], _: &mut [u32]| {
                let request = Request::decode(record).unwrap();
                asked[count] = (request.op, request.size);
                count += 1;
                if old && request.size.is_some() {
                    return crate::abi::SYSCALL_ERR_INVALID_BUFFER;
                }
                let (width, height) = request.size.unwrap_or((576, 320));
                *record = Reply {
                    status: if request.op == op::CLOSE {
                        status::CLOSED
                    } else {
                        status::SIZE
                    },
                    device: 9,
                    width,
                    height,
                    ..Reply::default()
                }
                .encode();
                0
            });
            let size = |width, height| {
                Ok(Next::Size {
                    device: 9,
                    width,
                    height,
                })
            };
            assert_eq!(frames.take(&mut []), size(576, 320));
            frames.wish(1320, 517);
            let expected = if old { size(576, 320) } else { size(1320, 517) };
            assert_eq!(frames.take(&mut []), expected);
            assert_eq!(frames.take(&mut []), expected);
            frames.close().unwrap();
            let wish = (op::TAKE, Some((1320, 517)));
            let plain = (op::TAKE, None);
            let end = (op::CLOSE, None);
            if old {
                // Once is enough to know it.
                assert_eq!(asked[..count], [plain, wish, plain, plain, end]);
            } else {
                assert_eq!(asked[..count], [plain, wish, wish, end]);
            }
        }
    }

    #[test]
    fn a_kept_picture_has_a_number_and_no_pixels() {
        let answer = |status| Reply {
            status,
            device: 9,
            width: 1896,
            height: 791,
            number: 0x1_0000_0002,
            ..Reply::default()
        };
        let next = |code: isize, status: u32| {
            let mut frames = Frames::new(move |record: &mut [u8; BYTES], pixels: &mut [u32]| {
                assert!(pixels.is_empty());
                assert_eq!(
                    Request::decode(record),
                    Some(Request {
                        op: op::KEEP,
                        size: Some((1896, 791)),
                    })
                );
                *record = answer(status).encode();
                code
            });
            frames.wish(1896, 791);
            frames.keep()
        };
        let Ok(Next::Frame(frame)) = next(0, status::READY) else {
            panic!();
        };
        assert_eq!((frame.width, frame.height), (1896, 791));
        let draw = crate::gpu_painter::picture(frame.number, [8, 60, 1896, 791]);
        assert_eq!((draw.params[1], draw.params[2]), (2, 1));
        assert_eq!(next(0, status::WAIT), Ok(Next::Wait));
        assert_eq!(next(0, status::COPY), Ok(Next::Copy));
        assert_eq!(next(0, status::BUSY), Err(Error::Busy));
        assert_eq!(next(0, status::UNAVAILABLE), Err(Error::Unavailable));
        // A host that does not know the request. It is not repeated.
        let unknown = crate::abi::SYSCALL_ERR_INVALID_BUFFER;
        assert_eq!(next(unknown, status::READY), Ok(Next::Copy));
        assert_eq!(next(-77, status::READY), Err(Error::Transport(-77)));
    }

    #[test]
    fn a_layer_runs_or_rests_and_counts_what_was_shown() {
        for (run, op) in [(true, op::FLOW), (false, op::STILL)] {
            let ask = |code: isize, status: u32| {
                let mut frames =
                    Frames::new(move |record: &mut [u8; BYTES], pixels: &mut [u32]| {
                        assert!(pixels.is_empty());
                        let size = Some((1896, 791));
                        assert_eq!(Request::decode(record), Some(Request { op, size }));
                        *record = Reply {
                            status,
                            device: 9,
                            width: 1896,
                            height: 791,
                            number: 12,
                            shown: 10,
                            ..Reply::default()
                        }
                        .encode();
                        code
                    });
                frames.wish(1896, 791);
                frames.layer(run)
            };
            let Ok(Next::Frame(frame)) = ask(0, status::READY) else {
                panic!();
            };
            assert_eq!((frame.number, frame.shown), (12, 10));
            assert_eq!(ask(0, status::WAIT), Ok(Next::Wait));
            assert_eq!(ask(0, status::COPY), Ok(Next::Copy));
            assert_eq!(ask(0, status::UNAVAILABLE), Err(Error::Unavailable));
            let unknown = crate::abi::SYSCALL_ERR_INVALID_BUFFER;
            assert_eq!(ask(unknown, status::READY), Ok(Next::Copy));
        }
        let layer = crate::gpu_painter::layer([8, 60, 1896, 791]);
        assert_eq!(layer.params, [255, 0, 0, 1, 0, 0, 0, 0]);
        assert_eq!((layer.rect, layer.clip), ([8, 60, 1896, 791], layer.rect));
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
