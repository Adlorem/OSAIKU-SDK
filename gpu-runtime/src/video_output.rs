//! A CPU-only NV12 exchange. The backend retains the writable mapping.
use osaiku_driver_protocol::shared::{self, op, Handle, Request, PAGE, READ};

fn exchange(request: Request) -> Result<Request, isize> {
    #[cfg(all(target_os = "none", target_arch = "x86_64"))]
    {
        crate::upload::Transport::exchange(&mut crate::native::Native, request)
    }
    #[cfg(not(all(target_os = "none", target_arch = "x86_64")))]
    {
        let _ = request;
        Err(-8)
    }
}
fn valid(r: &Request, pages: u64) -> bool {
    r.handle.id != 0
        && r.handle.generation != 0
        && r.token != 0
        && r.pages == pages
        && (1..=(1920u64 * 1088 * 3 / 2).div_ceil(PAGE)).contains(&pages)
        && r.address >= shared::WINDOW_START
        && r.address % PAGE == 0
        && r.address
            .checked_add(pages * PAGE)
            .is_some_and(|end| end <= shared::WINDOW_END)
}
pub struct Writer(Request);
impl Writer {
    pub fn new(peer: u64, bytes: usize) -> Result<Self, isize> {
        let pages = (bytes as u64).div_ceil(PAGE);
        let m = Request {
            peer,
            pages,
            ..Request::new(op::VIDEO_OUTPUT)
        };
        let r = exchange(m)?;
        if !valid(&r, pages)
            || r != (Request {
                handle: r.handle,
                address: r.address,
                token: r.token,
                ..m
            })
        {
            return Err(-5);
        }
        Ok(Self(r))
    }
    pub fn descriptor(&self) -> [u32; 6] {
        let h = self.0.handle;
        [
            h.id as u32,
            (h.id >> 32) as u32,
            h.generation as u32,
            (h.generation >> 32) as u32,
            self.0.pages as u32,
            0,
        ]
    }
    pub fn bytes_mut(&mut self, bytes: usize) -> Result<&mut [u8], isize> {
        if bytes > (self.0.pages * PAGE) as usize {
            return Err(-1);
        }
        // CPU-only producer alias, allocated and checked by the kernel for this backend.
        Ok(unsafe { core::slice::from_raw_parts_mut(self.0.address as *mut u8, bytes) })
    }
    pub fn close(&self) -> Result<(), isize> {
        let m = Request {
            handle: self.0.handle,
            ..Request::new(op::REVOKE)
        };
        let r = exchange(m)?;
        if r.quarantined != 0
            || r.returned.checked_add(r.live) != Some(self.0.pages)
            || r != (Request {
                returned: r.returned,
                live: r.live,
                ..m
            })
        {
            return Err(-5);
        }
        Ok(())
    }
}
/// C-compatible storage belongs to an individual Gecko decoder.
#[repr(C)]
#[derive(Default)]
pub struct Reader {
    id: u64,
    generation: u64,
    pages: u64,
    address: u64,
    token: u64,
}
impl Reader {
    pub fn map(&mut self, words: [u32; 6]) -> Result<(), isize> {
        if self.token != 0 || words[5] != 0 {
            return Err(-1);
        }
        let h = Handle {
            id: u64::from(words[0]) | (u64::from(words[1]) << 32),
            generation: u64::from(words[2]) | (u64::from(words[3]) << 32),
        };
        let m = Request {
            handle: h,
            pages: words[4].into(),
            rights: READ,
            ..Request::new(op::MAP)
        };
        let r = exchange(m)?;
        if !valid(&r, m.pages)
            || r != (Request {
                address: r.address,
                token: r.token,
                ..m
            })
        {
            return Err(-5);
        }
        *self = Self {
            id: h.id,
            generation: h.generation,
            pages: r.pages,
            address: r.address,
            token: r.token,
        };
        Ok(())
    }
    pub fn address(&self, len: usize) -> Option<*const u8> {
        (self.token != 0 && len != 0 && len <= (self.pages * PAGE) as usize)
            .then_some(self.address as *const u8)
    }
    pub fn close(&mut self) -> Result<(), isize> {
        if self.token == 0 {
            return Ok(());
        }
        let m = Request {
            handle: Handle {
                id: self.id,
                generation: self.generation,
            },
            token: self.token,
            ..Request::new(op::UNMAP)
        };
        if exchange(m)? != m {
            return Err(-5);
        }
        *self = Self::default();
        Ok(())
    }
}
