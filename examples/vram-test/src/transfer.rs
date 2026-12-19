use osaiku_runtime::gpu_copy::{
    Buffer, CopyQueue, Error, Fence, FenceStatus, Transport, MAX_BUFFER_BYTES, MAX_BYTES,
};

pub const SIZE: usize = 64 * 1024;
pub const WINDOW: usize = 4096;
const SAMPLES: usize = 3;
pub const COUNT: usize = 1 + SAMPLES;
pub const TOTAL: u32 = (SIZE * COUNT) as u32;
pub const MEASURED_KIB: u64 = (SIZE * SAMPLES / 1024) as u64;
const TIMEOUT_MS: u64 = 300_000;
const NS_PER_MS: u64 = 1_000_000;
const _: () = assert!(SIZE <= MAX_BUFFER_BYTES && WINDOW <= MAX_BYTES && SIZE % WINDOW == 0);

fn pattern(round: usize, index: usize) -> u8 {
    // All four passes differ at every offset, including every chunk boundary.
    // The high byte of the index distinguishes all 256 blocks of 256 bytes.
    let block = (index >> 8) as u8;
    (index as u8)
        .wrapping_mul(73)
        .rotate_left(u32::from(block & 7))
        ^ block.wrapping_mul(29)
        ^ (round as u8).wrapping_mul(97)
        ^ 0xa5
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failure {
    /// The broker never issued a queue handle. No transfer was submitted.
    Open(Error),
    Gpu(Error),
    Memory(isize),
    Scratch,
    Timeout,
    Clock,
    Mismatch(usize),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Gpu(error)
    }
}

/// Both sums cover only the three measured copies. A missing or invalid
/// interval invalidates the corresponding total, never just that sample.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Measurement {
    pub ce_ns: Option<u64>,
    pub host_ms: Option<u64>,
}

impl Measurement {
    const EMPTY: Self = Self {
        ce_ns: Some(0),
        host_ms: Some(0),
    };

    fn record(&mut self, ms: u64, ns: Option<u64>) {
        self.host_ms = self
            .host_ms
            .and_then(|total| total.checked_add(ms))
            .filter(|_| ms != 0);
        // Host time is quantized to milliseconds. The CE interval must fit
        // inside this specific request, allowing one tick of rounding.
        self.ce_ns = self.ce_ns.and_then(|total| {
            let time = ns?;
            let limit = ms.checked_add(1)?.checked_mul(NS_PER_MS)?;
            if self.host_ms.is_none() || time == 0 || time > limit {
                return None;
            }
            total.checked_add(time)
        });
    }

    pub fn ce_kib_s(self) -> Option<u64> {
        MEASURED_KIB
            .checked_mul(1_000_000_000)?
            .checked_div(self.ce_ns?)
    }

    pub fn host_kib_s(self) -> Option<u64> {
        MEASURED_KIB.checked_mul(1000)?.checked_div(self.host_ms?)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Alloc,
    Destination(Buffer),
    Upload(Buffer, Buffer, usize),
    Submit(Buffer, Buffer),
    Wait(Buffer, Buffer, Fence, u64),
    Read(Buffer, Buffer, usize),
    Free(Buffer, Buffer),
    FreeLast(Buffer),
    Close,
    Finished,
    Stopped,
}

pub struct Run<T> {
    queue: CopyQueue<T>,
    start: u64,
    last: u64,
    times: Measurement,
    pub phase: Phase,
    pub done: usize,
}

impl<T: Transport> Run<T> {
    pub fn open(transport: T, start: u64) -> Result<Self, Failure> {
        let queue = CopyQueue::open_approved_with(transport).map_err(Failure::Open)?;
        Ok(Self::new(queue, start))
    }

    pub fn new(queue: CopyQueue<T>, start: u64) -> Self {
        Self {
            queue,
            start,
            last: start,
            times: Measurement::EMPTY,
            phase: Phase::Alloc,
            done: 0,
        }
    }

    pub fn stop(&mut self) -> Result<(), Error> {
        if self.phase != Phase::Finished {
            self.phase = Phase::Stopped;
        }
        self.queue.close()
    }

    pub fn copied(&self) -> u32 {
        (self.done * SIZE) as u32
    }

    /// Keep measurements private until every byte has been checked and the
    /// queue has closed successfully.
    pub fn results(&self) -> Option<Measurement> {
        (self.phase == Phase::Finished).then_some(self.times)
    }

    fn observe(&mut self, now: u64) -> Result<(), Failure> {
        if now < self.last {
            return Err(Failure::Clock);
        }
        if now - self.start >= TIMEOUT_MS {
            return Err(Failure::Timeout);
        }
        self.last = now;
        Ok(())
    }

    // One operation per turn. Only an explicit Busy refusal leaves the
    // current request available to retry. An accepted copy moves to Wait.
    pub fn poll(&mut self, now: u64, bytes: &mut [u8]) -> Result<bool, Failure> {
        if self.phase == Phase::Finished {
            return Ok(true);
        }
        let result = self.observe(now).and_then(|_| {
            let data = bytes.get_mut(..WINDOW).ok_or(Failure::Scratch)?;
            self.advance(now, data)
        });
        match result {
            Err(Failure::Gpu(Error::Busy)) => Ok(false),
            Err(error) => {
                self.phase = Phase::Stopped;
                Err(error)
            }
            Ok(done) => Ok(done),
        }
    }

    fn advance(&mut self, now: u64, bytes: &mut [u8]) -> Result<bool, Failure> {
        use Phase::*;
        self.phase = match self.phase {
            Alloc => Destination(self.queue.alloc(SIZE as u32)?),
            Destination(a) => Upload(a, self.queue.alloc(SIZE as u32)?, 0),
            Upload(a, b, offset) => {
                for (i, byte) in bytes.iter_mut().enumerate() {
                    *byte = pattern(self.done, offset + i);
                }
                self.queue.write(a, offset as u32, bytes)?;
                if offset + WINDOW == SIZE {
                    Submit(a, b)
                } else {
                    Upload(a, b, offset + WINDOW)
                }
            }
            Submit(a, b) => {
                let fence = if self.done == 0 {
                    self.queue.copy(a, 0, b, 0, SIZE as u32)?
                } else {
                    self.queue.copy_timed(a, 0, b, 0, SIZE as u32)?
                };
                Wait(a, b, fence, now)
            }
            Wait(a, b, fence, submitted) => {
                let (state, ns) = if self.done == 0 {
                    (self.queue.poll(fence)?, None)
                } else {
                    self.queue.poll_timed(fence)?
                };
                match state {
                    FenceStatus::Queued | FenceStatus::Running => return Ok(false),
                    FenceStatus::Failed => return Err(Error::Failed.into()),
                    FenceStatus::Lost => return Err(Error::Lost.into()),
                    FenceStatus::Complete => {
                        if self.done != 0 {
                            // Include the complete poll syscall in the native interval.
                            // The deterministic host model supplies its clock via poll().
                            #[cfg(target_os = "none")]
                            let now = osaiku_runtime::monotonic_ms().map_err(|_| Failure::Clock)?;
                            self.observe(now)?;
                            self.times.record(now - submitted, ns);
                        }
                        Read(a, b, 0)
                    }
                }
            }
            Read(a, b, offset) => {
                self.queue.read(b, offset as u32, bytes)?;
                if let Some(i) = bytes
                    .iter()
                    .enumerate()
                    .position(|(i, &v)| v != pattern(self.done, offset + i))
                {
                    return Err(Failure::Mismatch(offset + i));
                }
                if offset + WINDOW < SIZE {
                    Read(a, b, offset + WINDOW)
                } else {
                    self.done += 1;
                    if self.done == COUNT {
                        Free(a, b)
                    } else {
                        Upload(a, b, 0)
                    }
                }
            }
            Free(a, b) => {
                self.queue.free(a)?;
                FreeLast(b)
            }
            FreeLast(b) => {
                self.queue.free(b)?;
                Close
            }
            Close => {
                self.queue.close()?;
                self.phase = Finished;
                return Ok(true);
            }
            Finished => return Ok(true),
            Stopped => return Err(Failure::Gpu(Error::Stale)),
        };
        Ok(false)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
