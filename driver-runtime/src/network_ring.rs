//! Mapped ring access. Never forms Rust references to mutable peer payloads.
use crate::{network::*, protocol::Error};
use core::sync::atomic::{fence, AtomicU32, Ordering};

/// Pointers remain pinned by the caller's channel mapping. Index and waiting
/// flags each occupy their own 64-byte line on their sole writer's page.
pub struct Ring {
    entries: *mut AtomicU32,
    own: *mut AtomicU32,
    peer: *const AtomicU32,
    waiting: *mut AtomicU32,
    peer_waiting: *const AtomicU32,
    cursor: Cursor,
    producer: bool,
}
impl Ring {
    pub fn matches(&self, capacity: u32, producer: bool) -> bool {
        self.cursor.matches(capacity, producer)
    }
    /// # Safety
    /// All mappings cover `capacity * 32` bytes plus four separate cache lines,
    /// remain live throughout use, and have rights per NET-00b.1 §3.2. Entries
    /// and own index are writable only for a producer; own consumer index and
    /// waiting are writable for a consumer. No two local Ring values may write
    /// the same index. Revoke must stop access before unmapping these pointers.
    pub unsafe fn mapped(
        entries: *mut u8,
        own: *mut u32,
        peer: *const u32,
        waiting: *mut u32,
        peer_waiting: *const u32,
        capacity: u32,
        producer: bool,
    ) -> Result<Self, Error> {
        if entries.is_null()
            || entries as usize & 4095 != 0
            || [
                own as usize,
                peer as usize,
                waiting as usize,
                peer_waiting as usize,
            ]
            .iter()
            .any(|p| *p == 0 || *p & 63 != 0)
        {
            return Err(Error::Range);
        }
        Ok(Self {
            entries: entries.cast(),
            own: own.cast(),
            peer: peer.cast(),
            waiting: waiting.cast(),
            peer_waiting: peer_waiting.cast(),
            cursor: Cursor::new(capacity, producer)?,
            producer,
        })
    }
    pub fn available(&mut self) -> Result<u32, Error> {
        let peer = u32::from_le(unsafe { (*self.peer).load(Ordering::Acquire) });
        self.cursor.available(peer)
    }
    /// Returns whether the peer requested a wake. Caller coalesces these hints
    /// into one notify per batch, including after an early batch error.
    pub fn push(&mut self, e: Entry) -> Result<bool, Error> {
        if !self.producer {
            return Err(Error::Permission);
        }
        if self.available()? == 0 {
            return Err(Error::Backpressure);
        }
        let next = self.stage(e);
        Ok(self.publish(next))
    }
    // The peer cannot consume these entries until publish releases the cursor.
    fn stage(&mut self, e: Entry) -> u32 {
        let bytes = e.encode();
        let slot = self.cursor.index() * 8;
        for i in 0..8 {
            unsafe {
                (*self.entries.add(slot + i)).store(
                    u32::from_ne_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()),
                    Ordering::Relaxed,
                );
            }
        }
        self.cursor.advance()
    }
    fn publish(&self, next: u32) -> bool {
        unsafe {
            (*self.own).store(next.to_le(), Ordering::Release);
        }
        fence(Ordering::SeqCst);
        unsafe { (*self.peer_waiting).load(Ordering::Relaxed) != 0 }
    }
    /// Publish a bounded FIFO prefix of private credits. One release and
    /// wait-flag check cover the entire prefix, also on a later ledger error.
    pub(crate) fn publish_returns<const N: usize>(
        &mut self,
        pending: &mut Returns<N>,
        owner: &mut Ownership<N>,
        wake: &mut bool,
    ) -> Result<(), Error> {
        if !self.producer {
            return Err(Error::Permission);
        }
        if pending.front().is_none() {
            return Ok(());
        }
        let capacity = self.available()?;
        let mut last = None;
        let result = (|| {
            for _ in 0..capacity {
                let Some(entry) = pending.front() else {
                    break;
                };
                owner.returned(entry)?;
                pending.published()?;
                last = Some(self.stage(entry));
            }
            Ok(())
        })();
        if let Some(next) = last {
            *wake |= self.publish(next);
        }
        result
    }
    /// Copy the entire untrusted entry before validation. Atomic word reads
    /// remain defined if a malicious peer rewrites a published entry.
    pub fn pop(&mut self) -> Result<([u8; ENTRY_BYTES], bool), Error> {
        if self.producer {
            return Err(Error::Permission);
        }
        if self.available()? == 0 {
            return Err(Error::NotReady);
        }
        let bytes = self.read_entry();
        let next = self.cursor.advance();
        Ok((bytes, self.publish(next)))
    }

    /// Consume the bounded prefix visible at entry. Publish once, including
    /// the descriptor that caused a callback error, as for individual pops.
    pub(crate) fn drain(
        &mut self,
        wake: &mut bool,
        mut consume: impl FnMut([u8; ENTRY_BYTES]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.drain_while(wake, |bytes| consume(bytes).map(|()| true))
    }

    /// A stopped device leaves the head on the ring. A rejected descriptor
    /// is consumed as for pop. Publish the processed prefix with one wake.
    pub(crate) fn drain_while(
        &mut self,
        wake: &mut bool,
        mut consume: impl FnMut([u8; ENTRY_BYTES]) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        if self.producer {
            return Err(Error::Permission);
        }
        let mut last = None;
        for _ in 0..self.available()? {
            match consume(self.read_entry()) {
                Ok(true) => last = Some(self.cursor.advance()),
                Ok(false) => break,
                Err(error) => {
                    let next = self.cursor.advance();
                    *wake |= self.publish(next);
                    return Err(error);
                }
            }
        }
        if let Some(next) = last {
            *wake |= self.publish(next);
        }
        Ok(())
    }

    fn read_entry(&self) -> [u8; ENTRY_BYTES] {
        let mut bytes = [0; ENTRY_BYTES];
        let slot = self.cursor.index() * 8;
        for i in 0..8 {
            let word = unsafe { (*self.entries.add(slot + i)).load(Ordering::Relaxed) };
            bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_ne_bytes());
        }
        bytes
    }
    /// true means the caller can enter wait_event with its PREVIOUS last_seen.
    /// Call disarm after every wait return, including stale/deadline errors.
    pub fn arm(&mut self) -> Result<bool, Error> {
        unsafe {
            (*self.waiting).store(1u32.to_le(), Ordering::Relaxed);
        }
        fence(Ordering::SeqCst);
        match self.available() {
            Ok(0) => Ok(true),
            Ok(_) => {
                self.disarm();
                Ok(false)
            }
            Err(e) => {
                self.disarm();
                Err(e)
            }
        }
    }
    pub fn disarm(&mut self) {
        unsafe {
            (*self.waiting).store(0, Ordering::Relaxed);
        }
    }
}

/// Copy RX into private memory before any protocol parser sees it. A device
/// may continue writing its RX pages; lengths/offsets come only from snapshot.
/// # Safety
/// base maps the pinned RX data RAM, at least geometry.data_bytes() bytes,
/// R+NX. Device registers must never be passed as an RX arena.
pub unsafe fn copy_rx(
    base: *const u8,
    g: Geometry,
    e: Entry,
    out: &mut [u8],
) -> Result<usize, Error> {
    g.validate()?;
    let e = Entry::decode(e.encode(), g, RingKind::RxDone)?;
    if out.len() < e.length as usize {
        return Err(Error::Size);
    }
    let mut source = unsafe { base.add(g.offset(e.slot)? as usize) };
    let mut rest = &mut out[..e.length as usize];
    // Each read stays within the validated frame. Aligned word reads reduce
    // CPU load instructions while preserving a fully private packet snapshot.
    #[cfg(target_arch = "x86_64")]
    if source.cast::<u64>().is_aligned() {
        let (words, tail) = rest.as_chunks_mut::<8>();
        for word in words {
            *word = unsafe { source.cast::<u64>().read_volatile() }.to_ne_bytes();
            source = unsafe { source.add(8) };
        }
        rest = tail;
    }
    for b in rest {
        *b = unsafe { source.read_volatile() };
        source = unsafe { source.add(1) };
    }
    Ok(e.length as usize)
}

#[cfg(test)]
#[path = "../tests/unit/network_ring.rs"]
mod tests;
