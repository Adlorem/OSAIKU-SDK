//! Load a native library from this process's signed .APP. Library code is RX
//! and remains valid through process exit. Store Loader outside the thread stack.
use crate::private_data as wire;

#[derive(Clone, Copy)]
pub struct Library {
    entry: usize,
    pub mapped_bytes: u64,
}
impl Library {
    /// Cast only to the exact ABI exported by the package's own library.
    pub fn entry(self) -> *const () {
        self.entry as *const ()
    }
}
pub struct Loader {
    request: wire::Request,
    reply: wire::Reply,
}
impl Loader {
    pub const NEW: Self = Self {
        request: wire::Request::EMPTY,
        reply: wire::Reply::EMPTY,
    };
    pub fn open_with(
        &mut self,
        name: &str,
        send: impl FnOnce(&wire::Request, &mut wire::Reply) -> isize,
    ) -> Result<Option<Library>, isize> {
        if name.is_empty() || name.len() > 55 {
            return Err(crate::abi::SYSCALL_ERR_INVALID_BUFFER);
        }
        self.request.name.fill(0);
        self.request.name[..name.len()].copy_from_slice(name.as_bytes());
        self.request.sequence = 1;
        self.request.operation = wire::OPEN_LIBRARY;
        self.request.length = 16;
        if !self.request.canonical() {
            return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
        }
        self.reply = wire::Reply::EMPTY;
        let code = send(&self.request, &mut self.reply);
        if code == 254 || code == crate::abi::SYSCALL_ERR_BUSY {
            return Ok(None);
        }
        if code != 0 {
            return Err(code);
        }
        if !self.reply.valid_for(&self.request) {
            return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
        }
        match self.reply.status {
            crate::packages::status::BUSY => return Ok(None),
            crate::packages::status::OK if self.reply.length == 16 => {}
            crate::packages::status::STALE => return Err(crate::abi::SYSCALL_ERR_STALE_ENDPOINT),
            crate::packages::status::DENIED => {
                return Err(crate::abi::SYSCALL_ERR_PERMISSION_DENIED)
            }
            crate::packages::status::UNAVAILABLE => {
                return Err(crate::abi::SYSCALL_ERR_NOT_SUPPORTED)
            }
            _ => return Err(crate::abi::SYSCALL_ERR_INVALID_STATE),
        }
        let entry = u64::from_le_bytes(self.reply.bytes[..8].try_into().unwrap());
        let mapped = u64::from_le_bytes(self.reply.bytes[8..16].try_into().unwrap());
        if !(1 << 39..1 << 47).contains(&entry)
            || mapped == 0
            || mapped > osaiku_package::native_library::MAX_BYTES
            || mapped % 4096 != 0
        {
            return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
        }
        Ok(Some(Library {
            entry: entry as usize,
            mapped_bytes: mapped,
        }))
    }
    /// An admitted but pending load must be retried by this process with the same name.
    #[cfg(all(target_os = "none", target_arch = "x86_64"))]
    pub fn open(&mut self, name: &str) -> Result<Option<Library>, isize> {
        self.open_with(name, |r, out| unsafe {
            crate::raw::syscall(
                wire::SYSCALL,
                [r as *const _ as u64, out as *mut _ as u64, 0, 0, 0],
            ) as isize
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_the_exact_component_and_validate_the_executable_reply() {
        let mut loader = Loader::NEW;
        assert!(loader
            .open_with("wave.so", |r, _| {
                assert_eq!(r.operation, wire::OPEN_LIBRARY);
                assert_eq!(r.name(), b"wave.so");
                254
            })
            .unwrap()
            .is_none());
        let reply = |r: &wire::Request, out: &mut wire::Reply, address: u64| {
            out.sequence = r.sequence;
            out.status = crate::packages::status::OK;
            out.length = 16;
            out.bytes[..8].copy_from_slice(&address.to_le_bytes());
            out.bytes[8..16].copy_from_slice(&4096u64.to_le_bytes());
            0
        };
        let address = (1 << 39) + 128;
        let library = loader
            .open_with("wave.so", |r, out| reply(r, out, address))
            .unwrap()
            .unwrap();
        assert_eq!(library.entry() as u64, address);
        assert_eq!(library.mapped_bytes, 4096);
        assert!(loader
            .open_with("wave.so", |r, out| reply(r, out, 0))
            .is_err());
        assert!(loader
            .open_with("../other", |_, _| panic!("path passed to kernel"))
            .is_err());
    }
}
