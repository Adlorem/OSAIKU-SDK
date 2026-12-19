//! Isolated, asynchronous device-local copies. Request GPU_RENDER in the
//! application manifest and pass the desired device ID to CopyQueue::open.
//! A successful copy submission returns a fence. Poll it on later turns
//! before reading the destination. Explicitly close the queue when done.
//! All offsets and lengths are in bytes. No device addresses cross this API.
//!
//! Persistent queues let the broker keep an idle channel for the next copy.
//! Buffers stay pinned independently of channel lifetime. Channel reuse is
//! optional and may end at any time. A host read, write, allocation or free
//! can trigger channel teardown and return `Error::Busy`. Retry that operation
//! on a later event-loop turn after the broker has had time to drain.
use osaiku_gpu_protocol::copy::{op, status, Reply, Request, BYTES, HEADER};
pub use osaiku_gpu_protocol::copy::{DEPTH, MAX_BUFFERS, MAX_BUFFER_BYTES, MAX_BYTES};
use zeroize::Zeroize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Buffer {
    queue: u64,
    id: u64,
    size: u32,
}

impl Buffer {
    pub fn size(self) -> u32 {
        self.size
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fence {
    queue: u64,
    id: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceStatus {
    Queued,
    Running,
    /// The broker verified the copy and the adapter's isolation. Standard
    /// queues also wait for teardown. A persistent queue can report this
    /// state with the verified channel idle and ready for another copy.
    Complete,
    Failed,
    Lost,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Busy,
    Invalid,
    Stale,
    NoSpace,
    Unavailable,
    Failed,
    Lost,
    PermissionDenied,
    Protocol,
    Transport(isize),
}

/// A synchronous exchange of one private, copied packet. The queue's GPU
/// operation can outlive the exchange. No caller buffer is retained by it.
pub trait Transport {
    fn exchange(&mut self, bytes: &mut [u8; BYTES]) -> isize;
}

impl<F: FnMut(&mut [u8; BYTES]) -> isize> Transport for F {
    fn exchange(&mut self, bytes: &mut [u8; BYTES]) -> isize {
        self(bytes)
    }
}

pub struct Native;

#[cfg(all(target_os = "none", target_arch = "x86_64"))]
impl Transport for Native {
    fn exchange(&mut self, bytes: &mut [u8; BYTES]) -> isize {
        // SAFETY: this is a synchronous, in-place exchange. The exclusive
        // backing array remains writable through the entire user trap.
        unsafe {
            crate::raw::syscall(
                osaiku_gpu_protocol::channel::SYSCALL,
                [
                    osaiku_gpu_protocol::copy::SELECTOR,
                    bytes.as_mut_ptr() as u64,
                    BYTES as u64,
                    0,
                    0,
                ],
            ) as isize
        }
    }
}

/// A queue belongs to the calling process incarnation and one explicit device.
/// Keep it alive until outstanding fences have reached a terminal state.
#[must_use]
pub struct CopyQueue<T = Native> {
    transport: T,
    device: u64,
    queue: u64,
}

#[cfg(all(target_os = "none", target_arch = "x86_64"))]
impl CopyQueue<Native> {
    /// The user selects a single adapter in Device Manager. Never fall
    /// back to the display GPU or guess an adapter from its PCI address.
    pub fn open_approved() -> Result<Self, Error> {
        Self::open_approved_with(Native)
    }

    pub fn open(device: u64) -> Result<Self, Error> {
        Self::open_with(device, Native)
    }

    /// Allow reuse after `Complete` on the adapter approved in Device Manager.
    pub fn open_approved_persistent() -> Result<Self, Error> {
        Self::open_approved_persistent_with(Native)
    }

    /// Allow reuse after `Complete` only on the specified device.
    pub fn open_persistent(device: u64) -> Result<Self, Error> {
        Self::open_persistent_with(device, Native)
    }
}

impl<T: Transport> CopyQueue<T> {
    pub fn open_approved_with(transport: T) -> Result<Self, Error> {
        Self::connect(op::OPEN_APPROVED, 0, transport)
    }

    pub fn open_with(device: u64, transport: T) -> Result<Self, Error> {
        Self::connect(op::OPEN, device, transport)
    }

    pub fn open_approved_persistent_with(transport: T) -> Result<Self, Error> {
        Self::connect(op::OPEN_APPROVED_PERSISTENT, 0, transport)
    }

    pub fn open_persistent_with(device: u64, transport: T) -> Result<Self, Error> {
        Self::connect(op::OPEN_PERSISTENT, device, transport)
    }

    fn connect(op: u32, device: u64, transport: T) -> Result<Self, Error> {
        let mut client = Self {
            transport,
            device,
            queue: 0,
        };
        let request = Request {
            op,
            device,
            ..Request::default()
        };
        let reply = client.exchange(request, &[], &mut [])?;
        client.device = reply.device;
        client.queue = reply.queue;
        Ok(client)
    }

    pub fn device(&self) -> u64 {
        self.device
    }

    fn request(&self, op: u32) -> Result<Request, Error> {
        if self.queue == 0 {
            return Err(Error::Stale);
        }
        Ok(Request {
            op,
            queue: self.queue,
            ..Request::default()
        })
    }

    // Only copy back the output after validating all fields of the reply.
    // Always return transport errors directly. Blind retries could submit twice.
    fn exchange(
        &mut self,
        request: Request,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<Reply, Error> {
        use crate::abi::*;
        let mut bytes = [0; BYTES];
        let result = (|| {
            request.encode(&mut bytes, input).ok_or(Error::Invalid)?;
            match self.transport.exchange(&mut bytes) {
                SYSCALL_OK => (),
                SYSCALL_ERR_PERMISSION_DENIED => return Err(Error::PermissionDenied),
                SYSCALL_ERR_BUSY => return Err(Error::Busy),
                SYSCALL_ERR_STALE_ENDPOINT => return Err(Error::Stale),
                SYSCALL_ERR_NOT_SUPPORTED => return Err(Error::Unavailable),
                code if code < 0 => return Err(Error::Transport(code)),
                _ => return Err(Error::Protocol),
            }
            let reply = Reply::decode(&bytes, &request).ok_or(Error::Protocol)?;
            if reply.queue == 0 {
                return Err(match reply.status {
                    status::BUSY => Error::Busy,
                    status::INVALID => Error::Invalid,
                    status::STALE => Error::Stale,
                    status::NO_SPACE => Error::NoSpace,
                    status::UNAVAILABLE => Error::Unavailable,
                    status::FAILED => Error::Failed,
                    status::LOST => Error::Lost,
                    _ => Error::Protocol,
                });
            }
            if reply.length as usize != output.len() {
                return Err(Error::Protocol);
            }
            output.copy_from_slice(&bytes[HEADER..HEADER + output.len()]);
            Ok(reply)
        })();
        bytes.zeroize();
        result
    }

    fn check(&self, buffer: Buffer, offset: u32, length: u32) -> Result<(), Error> {
        if self.queue == 0 || self.queue != buffer.queue {
            return Err(Error::Stale);
        }
        if length == 0
            || !offset
                .checked_add(length)
                .is_some_and(|end| end <= buffer.size)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    // A host operation carries data in a single mailbox. Never split the
    // request internally, since a refusal must not hide a partial transfer.
    fn host_length(&self, buffer: Buffer, offset: u32, bytes: usize) -> Result<u32, Error> {
        let length = u32::try_from(bytes).map_err(|_| Error::Invalid)?;
        self.check(buffer, offset, length)?;
        if bytes > MAX_BYTES {
            return Err(Error::Invalid);
        }
        Ok(length)
    }

    /// Allocate up to [`MAX_BUFFER_BYTES`] on the GPU. Older brokers may
    /// reject allocations larger than [`MAX_BYTES`].
    pub fn alloc(&mut self, length: u32) -> Result<Buffer, Error> {
        let request = Request {
            length,
            ..self.request(op::ALLOC)?
        };
        let reply = self.exchange(request, &[], &mut [])?;
        Ok(Buffer {
            queue: self.queue,
            id: reply.buffer,
            size: length,
        })
    }

    /// Write 1 through [`MAX_BYTES`] host bytes in one call. To upload a
    /// larger object, advance the offset only after each successful write.
    pub fn write(&mut self, buffer: Buffer, offset: u32, data: &[u8]) -> Result<(), Error> {
        let length = self.host_length(buffer, offset, data.len())?;
        let request = Request {
            buffer: buffer.id,
            offset,
            length,
            ..self.request(op::WRITE)?
        };
        self.exchange(request, data, &mut [])?;
        Ok(())
    }

    /// Read 1 through [`MAX_BYTES`] bytes from any valid offset. The output
    /// remains untouched if the operation fails or is still busy.
    pub fn read(&mut self, buffer: Buffer, offset: u32, output: &mut [u8]) -> Result<(), Error> {
        let length = self.host_length(buffer, offset, output.len())?;
        let request = Request {
            buffer: buffer.id,
            offset,
            length,
            ..self.request(op::READ)?
        };
        self.exchange(request, &[], output)?;
        Ok(())
    }

    /// Submit up to [`MAX_BUFFER_BYTES`] between distinct buffers in this
    /// queue. One fence covers all hardware fragments. Only a Complete
    /// fence confirms completion of the entire range.
    pub fn copy(
        &mut self,
        src: Buffer,
        src_offset: u32,
        dst: Buffer,
        dst_offset: u32,
        length: u32,
    ) -> Result<Fence, Error> {
        self.submit(op::COPY, src, src_offset, dst, dst_offset, length)
    }

    /// Request hardware timing for one device-local copy. Use an empty
    /// standard queue. The broker rejects persistent queues and returns
    /// [`Error::Busy`] on contention. There is no automatic resubmission.
    /// Keep the fence and call [`Self::poll_timed`] before submitting
    /// another timed copy on this queue.
    pub fn copy_timed(
        &mut self,
        src: Buffer,
        src_offset: u32,
        dst: Buffer,
        dst_offset: u32,
        length: u32,
    ) -> Result<Fence, Error> {
        self.submit(op::COPY_TIMED, src, src_offset, dst, dst_offset, length)
    }

    fn submit(
        &mut self,
        kind: u32,
        src: Buffer,
        src_offset: u32,
        dst: Buffer,
        dst_offset: u32,
        length: u32,
    ) -> Result<Fence, Error> {
        self.check(src, src_offset, length)?;
        self.check(dst, dst_offset, length)?;
        let request = Request {
            buffer: src.id,
            other: dst.id,
            offset: src_offset,
            other_offset: dst_offset,
            length,
            ..self.request(kind)?
        };
        let reply = self.exchange(request, &[], &mut [])?;
        Ok(Fence {
            queue: self.queue,
            id: reply.fence,
        })
    }

    pub fn poll(&mut self, fence: Fence) -> Result<FenceStatus, Error> {
        self.poll_inner(op::POLL, fence).map(|(state, _)| state)
    }

    /// Only the latest accepted [`Self::copy_timed`] retains a measurement.
    /// An older or ordinary fence returns [`Error::Stale`]. A completed
    /// copy with no reliable elapsed time returns `(Complete, None)`.
    /// Only a completed copy can return `Some(nanoseconds)`.
    pub fn poll_timed(&mut self, fence: Fence) -> Result<(FenceStatus, Option<u64>), Error> {
        self.poll_inner(op::POLL_TIMED, fence)
    }

    fn poll_inner(&mut self, kind: u32, fence: Fence) -> Result<(FenceStatus, Option<u64>), Error> {
        if self.queue != fence.queue {
            return Err(Error::Stale);
        }
        let request = Request {
            fence: fence.id,
            ..self.request(kind)?
        };
        let reply = self.exchange(request, &[], &mut [])?;
        let state = match reply.status {
            status::QUEUED => FenceStatus::Queued,
            status::RUNNING => FenceStatus::Running,
            status::COMPLETE => FenceStatus::Complete,
            status::FAILED => FenceStatus::Failed,
            status::LOST => FenceStatus::Lost,
            _ => return Err(Error::Protocol),
        };
        Ok((state, (reply.elapsed_ns != 0).then_some(reply.elapsed_ns)))
    }

    pub fn free(&mut self, buffer: Buffer) -> Result<(), Error> {
        if buffer.queue != self.queue {
            return Err(Error::Stale);
        }
        let request = Request {
            buffer: buffer.id,
            ..self.request(op::FREE)?
        };
        self.exchange(request, &[], &mut [])?;
        Ok(())
    }

    /// Revoke this queue and cancel pending work. The broker still drains
    /// any active hardware lease before dispatching another client.
    pub fn close(&mut self) -> Result<(), Error> {
        if self.queue != 0 {
            self.exchange(self.request(op::CLOSE)?, &[], &mut [])?;
            self.queue = 0;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistent_open_is_explicit_and_never_retries_another_mode() {
        assert_eq!(
            CopyQueue::open_persistent_with(0, |_: &mut [u8; BYTES]| -> isize { panic!() }).err(),
            Some(Error::Invalid)
        );
        for (kind, device) in [(op::OPEN_PERSISTENT, 42), (op::OPEN_APPROVED_PERSISTENT, 0)] {
            let mut attempts = 0;
            let transport = |bytes: &mut [u8; BYTES]| {
                attempts += 1;
                let request = Request::decode(bytes).unwrap();
                assert_eq!((request.op, request.device), (kind, device));
                Reply {
                    status: status::UNAVAILABLE,
                    ..Reply::default()
                }
                .encode(bytes);
                0
            };
            let result = if device == 0 {
                CopyQueue::open_approved_persistent_with(transport)
            } else {
                CopyQueue::open_persistent_with(device, transport)
            };
            assert_eq!(result.err(), Some(Error::Unavailable));
            assert_eq!(attempts, 1);
        }
    }

    #[test]
    fn persistent_queue_accepts_another_copy_after_completion_and_retries_busy_reads() {
        for (kind, device) in [(op::OPEN_PERSISTENT, 42), (op::OPEN_APPROVED_PERSISTENT, 0)] {
            let mut buffer = 0;
            let mut fence = 0;
            let mut draining = true;
            let transport = |bytes: &mut [u8; BYTES]| {
                let r = Request::decode(bytes).unwrap();
                let mut reply = Reply {
                    queue: 9,
                    ..Reply::default()
                };
                match r.op {
                    op if op == kind => {
                        assert_eq!(r.device, device);
                        reply.device = 42;
                    }
                    op::ALLOC => {
                        buffer += 1;
                        reply.buffer = buffer;
                    }
                    op::COPY => {
                        fence += 1;
                        reply.fence = fence;
                    }
                    op::POLL => {
                        reply.status = status::COMPLETE;
                        reply.fence = r.fence;
                    }
                    op::READ if draining => {
                        draining = false;
                        reply = Reply {
                            status: status::BUSY,
                            ..Reply::default()
                        };
                    }
                    op::READ => {
                        reply.length = r.length;
                        bytes[HEADER] = 7;
                    }
                    op::CLOSE => (),
                    _ => panic!(),
                }
                reply.encode(bytes);
                0
            };
            let mut q = if device == 0 {
                CopyQueue::open_approved_persistent_with(transport)
            } else {
                CopyQueue::open_persistent_with(device, transport)
            }
            .unwrap();
            assert_eq!(q.device(), 42);
            let (a, b) = (q.alloc(1).unwrap(), q.alloc(1).unwrap());
            let first = q.copy(a, 0, b, 0, 1).unwrap();
            assert_eq!(q.poll(first), Ok(FenceStatus::Complete));
            let second = q.copy(a, 0, b, 0, 1).unwrap();
            assert_ne!(first, second);
            assert_eq!(q.poll(second), Ok(FenceStatus::Complete));
            let mut out = [3];
            assert_eq!(q.read(b, 0, &mut out), Err(Error::Busy));
            assert_eq!(out, [3]);
            q.read(b, 0, &mut out).unwrap();
            assert_eq!(out, [7]);
            q.close().unwrap();
            assert_eq!(q.poll(first), Err(Error::Stale));
        }
    }

    #[test]
    fn copied_mailbox_keeps_fences_and_buffers_queue_local() {
        let mut serial = 0;
        let mut polls = [
            status::QUEUED,
            status::RUNNING,
            status::COMPLETE,
            status::COMPLETE,
            status::FAILED,
            status::LOST,
        ]
        .into_iter();
        let mut data = [0; 4];
        let mut q = CopyQueue::open_with(42, |bytes: &mut [u8; BYTES]| {
            let req = Request::decode(bytes).unwrap();
            let mut reply = Reply {
                queue: 7,
                ..Reply::default()
            };
            match req.op {
                op::OPEN => reply.device = req.device,
                op::ALLOC => {
                    serial += 1;
                    reply.buffer = serial;
                }
                op::WRITE => {
                    assert_eq!((req.buffer, req.offset, req.length), (1, 3, 4));
                    data.copy_from_slice(&bytes[HEADER..HEADER + 4]);
                }
                op::COPY => {
                    assert_eq!(
                        (
                            req.buffer,
                            req.other,
                            req.offset,
                            req.other_offset,
                            req.length
                        ),
                        (1, 2, 3, 2, 4)
                    );
                    reply.fence = 80;
                }
                op::POLL => {
                    reply.fence = req.fence;
                    reply.status = polls.next().unwrap();
                }
                op::READ => {
                    assert_eq!((req.buffer, req.offset, req.length), (2, 2, 4));
                    reply.length = 4;
                    bytes[HEADER..HEADER + 4].copy_from_slice(&data);
                }
                op::FREE | op::CLOSE => (),
                _ => panic!(),
            }
            reply.encode(bytes);
            0
        })
        .unwrap();
        let (a, b) = (q.alloc(7).unwrap(), q.alloc(6).unwrap());
        assert_eq!(a.size(), 7);
        assert_eq!(q.device(), 42);
        assert_eq!(q.write(a, 4, &[4, 3, 2, 1]), Err(Error::Invalid));
        q.write(a, 3, &[4, 3, 2, 1]).unwrap();
        assert_eq!(q.copy(a, 0, a, 0, 1), Err(Error::Invalid));
        assert_eq!(q.copy(a, 0, b, u32::MAX, 1), Err(Error::Invalid));
        assert_eq!(q.free(Buffer { queue: 8, ..a }), Err(Error::Stale));
        let f = q.copy(a, 3, b, 2, 4).unwrap();
        assert_eq!(q.poll(Fence { queue: 8, ..f }), Err(Error::Stale));
        for expected in [
            FenceStatus::Queued,
            FenceStatus::Running,
            FenceStatus::Complete,
            FenceStatus::Complete,
            FenceStatus::Failed,
            FenceStatus::Lost,
        ] {
            assert_eq!(q.poll(f), Ok(expected));
        }
        let mut out = [0; 4];
        q.read(b, 2, &mut out).unwrap();
        assert_eq!(out, [4, 3, 2, 1]);
        q.free(a).unwrap();
        q.free(b).unwrap();
        q.close().unwrap();
        assert_eq!(q.poll(f), Err(Error::Stale));
        assert_eq!(q.alloc(4096), Err(Error::Stale));
    }

    #[test]
    fn large_gpu_copy_uses_one_request_and_host_access_uses_explicit_windows() {
        let size = MAX_BUFFER_BYTES as u32;
        let mut serial = 0;
        let mut copies = 0;
        let mut uploads = 0;
        let mut reads = 0;
        let mut q = CopyQueue::open_approved_with(|packet: &mut [u8; BYTES]| {
            let req = Request::decode(packet).unwrap();
            let mut reply = Reply {
                queue: 9,
                ..Reply::default()
            };
            match req.op {
                op::OPEN_APPROVED => reply.device = 5,
                op::ALLOC => {
                    assert_eq!(req.length, size);
                    serial += 1;
                    reply.buffer = serial;
                }
                op::WRITE => {
                    assert_eq!(req.buffer, 1);
                    assert_eq!(req.offset, uploads * 4096);
                    assert_eq!(req.length, 4096);
                    assert!(packet[HEADER..HEADER + MAX_BYTES]
                        .iter()
                        .all(|&b| b == uploads as u8));
                    uploads += 1;
                }
                op::COPY => {
                    assert_eq!((req.buffer, req.other), (1, 2));
                    assert_eq!(req.length, size);
                    assert!(packet[HEADER..].iter().all(|&b| b == 0));
                    copies += 1;
                    reply.fence = 80;
                }
                op::POLL => {
                    reply.fence = req.fence;
                    reply.status = status::COMPLETE;
                }
                op::READ => {
                    assert_eq!(req.buffer, 2);
                    assert_eq!(req.offset, reads * 4096);
                    assert_eq!(req.length, 4096);
                    packet[HEADER..HEADER + MAX_BYTES].fill(reads as u8);
                    reads += 1;
                    reply.length = req.length;
                }
                op::FREE | op::CLOSE => (),
                _ => panic!(),
            }
            reply.encode(packet);
            0
        })
        .unwrap();
        for len in [0, size + 1, u32::MAX] {
            assert_eq!(q.alloc(len), Err(Error::Invalid));
        }
        let (src, dst) = (q.alloc(size).unwrap(), q.alloc(size).unwrap());
        assert_eq!(src.size(), 65536);
        let mut data = [73; MAX_BYTES + 1];
        assert_eq!(q.write(src, 0, &data), Err(Error::Invalid));
        assert_eq!(q.read(dst, 0, &mut data), Err(Error::Invalid));
        assert_eq!(q.read(dst, size - 1, &mut data[..2]), Err(Error::Invalid));
        assert!(data.iter().all(|&b| b == 73));
        for n in 0..16 {
            q.write(src, n * 4096, &[n as u8; MAX_BYTES]).unwrap();
        }
        assert_eq!(q.copy(src, 0, dst, 1, size), Err(Error::Invalid));
        assert_eq!(q.copy(src, 1, dst, 0, size), Err(Error::Invalid));
        let fence = q.copy(src, 0, dst, 0, size).unwrap();
        assert_eq!(q.poll(fence), Ok(FenceStatus::Complete));
        for n in 0..16 {
            q.read(dst, n * 4096, &mut data[..MAX_BYTES]).unwrap();
            assert!(data[..MAX_BYTES].iter().all(|&b| b == n as u8));
            assert_eq!(data[MAX_BYTES], 73);
        }
        q.free(src).unwrap();
        q.free(dst).unwrap();
        q.close().unwrap();
        assert_eq!((serial, uploads, copies, reads), (2, 16, 1, 16));
    }

    #[test]
    fn timed_copy_preserves_elapsed_ns_and_never_resubmits_or_guesses() {
        let mut submits = 0;
        let mut serial = 0;
        let ns = u64::from(u32::MAX) + 77;
        let mut poll_results = [
            (status::RUNNING, 0),
            (status::RUNNING, 12), // malformed response
            (status::COMPLETE, ns),
            (status::COMPLETE, 0), // unavailable for the next copy
        ]
        .into_iter();
        let mut q = CopyQueue::open_approved_with(|packet: &mut [u8; BYTES]| {
            let req = Request::decode(packet).unwrap();
            let mut reply = Reply {
                queue: 7,
                ..Reply::default()
            };
            match req.op {
                op::OPEN_APPROVED => reply.device = 5,
                op::ALLOC => {
                    serial += 1;
                    reply.buffer = serial;
                }
                op::COPY_TIMED => {
                    assert_eq!((req.buffer, req.other), (1, 2));
                    assert_eq!((req.offset, req.other_offset, req.length), (3, 5, 65531));
                    submits += 1;
                    if submits == 1 {
                        reply = Reply {
                            status: status::BUSY,
                            ..Reply::default()
                        };
                    } else {
                        reply.fence = submits;
                    }
                }
                op::POLL_TIMED if req.fence == submits => {
                    (reply.status, reply.elapsed_ns) = poll_results.next().unwrap();
                    reply.fence = req.fence;
                }
                op::POLL_TIMED => {
                    reply = Reply {
                        status: status::STALE,
                        ..Reply::default()
                    }
                }
                op::CLOSE => (),
                _ => panic!(),
            }
            reply.encode(packet);
            0
        })
        .unwrap();
        let (src, dst) = (q.alloc(65536).unwrap(), q.alloc(65536).unwrap());
        assert_eq!(q.copy_timed(src, 3, dst, 6, 65531), Err(Error::Invalid));
        assert_eq!(q.copy_timed(src, 3, dst, 5, 65531), Err(Error::Busy));
        let first = q.copy_timed(src, 3, dst, 5, 65531).unwrap();
        assert_eq!(q.poll_timed(first), Ok((FenceStatus::Running, None)));
        assert_eq!(q.poll_timed(first), Err(Error::Protocol));
        assert_eq!(q.poll_timed(first), Ok((FenceStatus::Complete, Some(ns))));
        let next = q.copy_timed(src, 3, dst, 5, 65531).unwrap();
        assert_eq!(q.poll_timed(first), Err(Error::Stale));
        assert_eq!(q.poll_timed(next), Ok((FenceStatus::Complete, None)));
        q.close().unwrap();
        assert_eq!(q.poll_timed(next), Err(Error::Stale));
        assert_eq!(submits, 3);
    }

    #[test]
    fn wrong_replies_and_failed_traps_never_modify_caller_storage() {
        let mut count = 0;
        let mut q = CopyQueue::open_with(8, |bytes: &mut [u8; BYTES]| {
            let req = Request::decode(bytes).unwrap();
            count += 1;
            let response = match req.op {
                op::OPEN => Reply {
                    device: 8,
                    queue: 20,
                    ..Reply::default()
                },
                op::ALLOC => Reply {
                    queue: 20,
                    buffer: 3,
                    ..Reply::default()
                },
                op::READ if count == 3 => Reply {
                    queue: 21,
                    length: 4,
                    ..Reply::default()
                },
                op::READ if count == 4 => Reply {
                    status: status::BUSY,
                    ..Reply::default()
                },
                op::READ => return crate::abi::SYSCALL_ERR_PERMISSION_DENIED,
                _ => panic!(),
            };
            bytes.fill(0x55);
            response.encode(bytes);
            0
        })
        .unwrap();
        let a = q.alloc(4).unwrap();
        let mut out = [0x33; 4];
        for e in [Error::Protocol, Error::Busy, Error::PermissionDenied] {
            assert_eq!(q.read(a, 0, &mut out), Err(e));
            assert_eq!(out, [0x33; 4]);
        }
    }
}
