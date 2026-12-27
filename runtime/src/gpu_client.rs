//! CPU-only Painter client. Immutable asset packs use the existing shared
//! allocator. The live viewport bounds how many 1 MiB packs are retained.
use crate::gpu_painter::{self, Command};
use osaiku_gpu_protocol::{
    buffer::{kind, Handle},
    channel::BUSY,
    render,
};
use osaiku_gpu_runtime::{
    channel::{Channel, Transport},
    upload::{self, Sealed, Upload},
};
use sha2::{Digest, Sha256};
pub trait Wait {
    fn now_ms(&self) -> Result<u64, isize>;
    fn wait(&mut self);
}
const PACKS: usize = osaiku_gpu_protocol::resources::MAX_PAINTER_PACKS;
const RECORDS: usize = 512;
// Large mutable images are sent as strips. The sample only decides whether
// attempting deduplication is worthwhile. A cache hit still requires SHA-256.
struct ImageSamples {
    recent: [(usize, usize, u64); 128],
    next: usize,
}
impl ImageSamples {
    fn changed(&mut self, bytes: &[u8]) -> bool {
        if bytes.len() < 16 * 1024 {
            return false;
        }
        let address = bytes.as_ptr() as usize;
        let (pixels, _) = bytes.as_chunks::<4>();
        let mut sample = 0u64;
        for n in 0..16 {
            let pixel = pixels[n * (pixels.len() - 1) / 15];
            sample = sample.rotate_left(7) ^ u64::from(u32::from_le_bytes(pixel));
        }
        if let Some(previous) = self
            .recent
            .iter_mut()
            .find(|r| (r.0, r.1) == (address, bytes.len()))
        {
            return core::mem::replace(&mut previous.2, sample) != sample;
        }
        self.recent[self.next] = (address, bytes.len(), sample);
        self.next = (self.next + 1) % self.recent.len();
        false
    }
}
#[path = "gpu_client_composition.rs"]
mod composition;
struct Pack {
    storage: Sealed,
    handle: Handle,
    used: u64,
}
#[derive(Clone, Copy)]
struct Record {
    hash: [u8; 32],
    bytes: usize,
    pack: usize,
    offset: u64,
}
/// The time between two requests for a renderer after the system refused one.
/// It doubles with every refusal: each request makes the system read and check
/// the whole program again.
const RETRY_MS: u64 = 5_000;
const LONGEST_RETRY_MS: u64 = 60_000;
pub struct Client<C: Transport, U: upload::Transport, W: Wait> {
    transport: Option<C>,
    channel: Option<Channel<C>>,
    upload: Upload<U>,
    wait: W,
    packs: [Option<Pack>; PACKS],
    records: [Option<Record>; RECORDS],
    image_samples: ImageSamples,
    serial: u64,
    stage: [u8; upload::MAX_BYTES],
    failed: bool,
    /// The system started no renderer. Until then none is asked for again.
    refused_until: u64,
    /// The pause after the last refusal, zero before the first one.
    retry_ms: u64,
    /// The last call failed for that reason alone.
    refused: bool,
    wire: [u8; render::MAX_BYTES],
    group: [Command; 32],
    pending: [Option<Record>; 32],
    assets: [(Handle, u64); 32],
    encoded_draws: [render::Draw; render::MAX_DRAWS],
}
impl<C: Transport, U: upload::Transport, W: Wait> Client<C, U, W> {
    pub const fn new(channel: C, upload: U, wait: W) -> Self {
        Self {
            transport: Some(channel),
            channel: None,
            upload: Upload::new(upload),
            wait,
            packs: [const { None }; PACKS],
            records: [None; RECORDS],
            image_samples: ImageSamples {
                recent: [(0, 0, 0); 128],
                next: 0,
            },
            serial: 1,
            stage: [0; upload::MAX_BYTES],
            failed: false,
            refused_until: 0,
            retry_ms: 0,
            refused: false,
            wire: [0; render::MAX_BYTES],
            group: [Command::EMPTY; 32],
            pending: [None; 32],
            assets: [(render::NO_ASSET, 0); 32],
            encoded_draws: gpu_painter::EMPTY_DRAWS,
        }
    }
    pub fn healthy(&self) -> bool {
        !self.failed && self.upload.healthy() && self.channel.as_ref().is_none_or(|c| c.healthy())
    }
    fn pause(&mut self, began: u64) -> Result<(), isize> {
        let now = self.wait.now_ms()?;
        if now < began || now - began >= 30_000 {
            return Err(-5);
        }
        self.wait.wait();
        Ok(())
    }
    fn check_surface(&self, width: u32, height: u32) -> Result<(), isize> {
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Err(-1);
        }
        if !self.healthy() {
            return Err(-5);
        }
        Ok(())
    }
    /// Establish the same session used by BEGIN without submitting a frame.
    /// A decoder can need this before a bitmap window has drawn any GPU layers.
    pub fn prepare_surface(&mut self, width: u32, height: u32) -> Result<(), isize> {
        self.check_surface(width, height)?;
        self.connect(width, height)
    }
    /// Bind this application's decoder even if the window uses shared pixels.
    /// A positive probe alone never authorizes a stream.
    pub fn prepare_vp9(&mut self, width: u32, height: u32) -> Result<bool, isize> {
        use osaiku_gpu_runtime::channel;
        self.check_surface(width, height)?;
        let probe = match self.channel.as_mut() {
            // Once the renderer has accepted work, never interrupt a paint,
            // resize its target from a decoder thread or repeat the probe.
            Some(c) if c.next_scope().sequence != 1 => return c.vp9_stream(),
            Some(c) => {
                if c.identity().renderer != 0 && c.vp9_stream()? {
                    return Ok(true);
                }
                c.vp9_probe()?
            }
            None => {
                let t = self.transport.as_mut().ok_or(-5isize)?;
                if channel::offer(t)?.is_none() {
                    return Ok(false);
                }
                channel::vp9_probe(t)?
            }
        };
        if probe == Vp9Probe::Unconfirmed {
            return Ok(false);
        }
        self.connect(width, height)?;
        if probe == Vp9Probe::Unreported {
            // OPEN binds a renderer. Its first BEGIN creates the graphics
            // context that triggers the driver's VP9 tests. Discard that
            // private target before returning, without drawing or publishing.
            const BEGIN: u32 = 1;
            const DISCARD: u32 = 7;
            for op in [BEGIN, DISCARD] {
                if let Err(e) = self.control(op, true) {
                    // A rejected BEGIN under pressure was already discarded
                    // by the renderer. An uncertain cleanup cannot be reused.
                    if op == DISCARD
                        || !matches!(
                            e,
                            BUSY | osaiku_gpu_protocol::channel::FRAME_DEFERRED
                                | osaiku_gpu_protocol::channel::NO_SPACE
                        )
                    {
                        self.failed = true;
                    }
                    return Err(e);
                }
            }
        }
        self.channel.as_mut().unwrap().vp9_stream()
    }
    fn connect(&mut self, width: u32, height: u32) -> Result<(), isize> {
        if self.channel.is_none() {
            if self.wait.now_ms()? < self.refused_until {
                self.refused = true;
                return Err(-5);
            }
            let id =
                Channel::open_identity(self.transport.as_mut().ok_or(-5isize)?, width, height)?;
            self.channel = Some(Channel::from_identity(self.transport.take().unwrap(), id));
        }
        let began = self.wait.now_ms()?;
        loop {
            let channel = self.channel.as_mut().unwrap();
            match channel.refresh() {
                Ok(true) => {
                    self.retry_ms = 0;
                    break;
                }
                // The processor already draws. It goes on while the system
                // starts the renderer, and a later call finds it.
                Ok(false) if self.retry_ms != 0 => {
                    self.refused = true;
                    return Err(-5);
                }
                Ok(false) => self.pause(began)?,
                Err(e) => {
                    // Nothing was sent over a session without a renderer, so
                    // it leaves nothing uncertain. Lack of memory can pass:
                    // draw with the processor and ask again later.
                    if channel.identity().renderer == 0 && !channel.healthy() {
                        self.transport = self.channel.take().map(Channel::into_transport);
                        self.retry_ms = (self.retry_ms * 2).clamp(RETRY_MS, LONGEST_RETRY_MS);
                        self.refused_until = self.wait.now_ms()?.saturating_add(self.retry_ms);
                        self.refused = true;
                    }
                    return Err(e);
                }
            }
        }
        let i = self.channel.as_ref().unwrap().identity();
        if (i.width, i.height) != (width, height) {
            self.channel.as_mut().unwrap().resize(width, height)?;
        }
        // RESIZE may have succeeded before an eviction returned BUSY.
        let keep = osaiku_gpu_protocol::resources::painter_packs(width, height);
        for slot in keep..PACKS {
            if self.packs[slot].is_some() {
                self.evict(slot)?;
            }
        }
        Ok(())
    }
    fn control(&mut self, op: u32, wait_for_slot: bool) -> Result<[u64; 4], isize> {
        let channel = self.channel.as_ref().ok_or(-5isize)?;
        let identity = channel.identity();
        let size = gpu_painter::encode_control(
            channel.next_scope(),
            identity.width,
            identity.height,
            op,
            &mut self.wire,
        )
        .map_err(|_| -1isize)?;
        self.submit(size, wait_for_slot)
    }
    fn submit(&mut self, length: usize, wait_for_slot: bool) -> Result<[u64; 4], isize> {
        let began = self.wait.now_ms()?;
        loop {
            match self
                .channel
                .as_mut()
                .unwrap()
                .submit(&mut self.wire[..length])
            {
                Ok(_) => break,
                Err(BUSY) if wait_for_slot => self.pause(began)?,
                Err(e) => return Err(e),
            }
        }
        loop {
            match self.channel.as_mut().unwrap().poll_result() {
                Ok(Some(r)) => return Ok(r),
                Ok(None) | Err(BUSY) => self.pause(began)?,
                Err(e) => return Err(e),
            }
        }
    }
    fn evict(&mut self, slot: usize) -> Result<(), isize> {
        if let Some(p) = self.packs[slot].as_ref() {
            self.channel.as_mut().unwrap().release(p.handle)?;
        }
        if let Some(p) = self.packs[slot].take() {
            if let Err((e, storage)) = self.upload.release(p.storage) {
                self.packs[slot] = Some(Pack { storage, ..p });
                return Err(e);
            }
        }
        for r in &mut self.records {
            if r.is_some_and(|r| r.pack == slot) {
                *r = None;
            }
        }
        Ok(())
    }
    /// All raw CPU sources in commands must remain readable for the entire
    /// call. They are copied before seal; no source pointer enters the channel.
    pub unsafe fn dispatch(&mut self, c: &mut Command) -> Result<(), isize> {
        if !self.healthy() {
            return Err(-5);
        }
        self.refused = false;
        let result = unsafe { self.dispatch_inner(c) };
        if !self.refused
            && result.as_ref().is_err_and(|e| {
                !matches!(
                    *e,
                    BUSY | osaiku_gpu_protocol::channel::FRAME_DEFERRED
                        | osaiku_gpu_protocol::channel::NO_SPACE
                )
            })
        {
            self.failed = true;
        }
        result
    }
    unsafe fn dispatch_inner(&mut self, c: &mut Command) -> Result<(), isize> {
        if c.op == 1 {
            if c.rect[0] != 0
                || c.rect[1] != 0
                || !(1..=4096).contains(&c.rect[2])
                || !(1..=4096).contains(&c.rect[3])
            {
                return Err(-1);
            }
            self.connect(c.rect[2] as u32, c.rect[3] as u32)?;
        }
        if self.channel.is_none() {
            return if matches!(c.op, 7 | 8 | 10) {
                c.result = [0; 4];
                Ok(())
            } else {
                Err(-5)
            };
        }
        let identity = self.channel.as_ref().unwrap().identity();
        if matches!(c.op, 1 | 2 | 7 | 8 | 10) {
            if !c.data.is_null()
                || c.len != 0
                || c.color != 0
                || c.clip != [0; 4]
                || c.shape != [0; 4]
                || c.params != [0; 8]
                || (c.op != 1 && c.rect != [0; 4])
                || (c.op == 2 && c.result != [identity.client, 0, 0, 0])
                || (c.op != 2 && c.result != [0; 4])
            {
                return Err(-1);
            }
            c.result = self.control(c.op, false)?;
            if c.op == 8 {
                for n in 0..PACKS {
                    self.evict(n)?;
                }
            }
            return Ok(());
        }
        let commands = if c.op == 9 {
            if c.data.is_null()
                || c.len == 0
                || c.len % core::mem::size_of::<Command>() != 0
                || c.len / core::mem::size_of::<Command>() > 32
            {
                return Err(-1);
            }
            // Local SDK ABI only, never a pointer supplied by another process.
            if c.data as usize % core::mem::align_of::<Command>() != 0 {
                return Err(-1);
            }
            unsafe {
                core::slice::from_raw_parts(
                    c.data.cast::<Command>(),
                    c.len / core::mem::size_of::<Command>(),
                )
            }
        } else {
            core::slice::from_ref(c)
        };
        // Complete shape validation precedes any upload or renderer command.
        let h = Handle {
            owner: identity.client,
            device: identity.device,
            generation: identity.connection,
            serial: 1,
            kind: kind::BUFFER,
            reserved: 0,
        };
        gpu_painter::encode_batch_with_scratch(
            self.channel.as_ref().unwrap().next_scope(),
            identity.width,
            identity.height,
            commands,
            &mut self.wire,
            &mut self.encoded_draws,
            |_| Ok((h, 0)),
        )
        .map_err(|_| -1isize)?;
        let mut count = 0;
        for command in commands {
            if command.op == 6 && command.len > upload::MAX_BYTES {
                let row = command.params[1] as usize * 4;
                if row == 0 || row > upload::MAX_BYTES {
                    return Err(-1);
                }
                let rows = upload::MAX_BYTES / row;
                let mut y = 0;
                while y < command.params[2] as usize {
                    let n = rows.min(command.params[2] as usize - y);
                    let mut tile = *command;
                    tile.rect[1] = tile.rect[1].checked_add(y as i32).ok_or(-1isize)?;
                    tile.rect[3] = n as i32;
                    tile.params[2] = n as u32;
                    tile.data = unsafe { command.data.add(y * row) };
                    tile.len = n * row;
                    self.group[count] = tile;
                    count += 1;
                    y += n;
                    if count == 32 {
                        unsafe { self.draws(count) }?;
                        count = 0;
                    }
                }
            } else {
                self.group[count] = *command;
                count += 1;
                if count == 32 {
                    unsafe { self.draws(count) }?;
                    count = 0;
                }
            }
        }
        if count != 0 {
            unsafe { self.draws(count) }?;
        }
        Ok(())
    }
    unsafe fn draws(&mut self, length: usize) -> Result<(), isize> {
        let identity = self.channel.as_ref().unwrap().identity();
        let pack_limit =
            osaiku_gpu_protocol::resources::painter_packs(identity.width, identity.height);
        // A pack boundary may split a batch. Inspect each source once, even
        // when the same draw has to be retried at the head of the next pack.
        let mut hashes = [None; 32];
        for (c, hash) in self.group[..length].iter().zip(&mut hashes) {
            if matches!(c.op, 4 | 6) {
                let source = unsafe { core::slice::from_raw_parts(c.data, c.len) };
                if c.op != 6 || !self.image_samples.changed(source) {
                    *hash = Some(<[u8; 32]>::from(Sha256::digest(source)));
                }
            }
        }
        let mut start = 0;
        while start < length {
            let mut count = 0;
            let mut total = 0usize;
            let mut used = [false; PACKS];
            self.pending.fill(None);
            let mut selected = None;
            self.assets.fill((render::NO_ASSET, 0));
            for c in &self.group[start..length] {
                if matches!(c.op, 4 | 6) {
                    let source = unsafe { core::slice::from_raw_parts(c.data, c.len) };
                    let hash = hashes[start + count];
                    if let Some(r) = hash.and_then(|hash| {
                        self.records.iter().flatten().find(|r| {
                            r.hash == hash && r.bytes == c.len && Some(r.pack) != selected
                        })
                    }) {
                        used[r.pack] = true;
                        self.assets[count] =
                            (self.packs[r.pack].as_ref().unwrap().handle, r.offset);
                    } else if let Some(r) = hash.and_then(|hash| {
                        self.pending
                            .iter()
                            .flatten()
                            .find(|r| r.hash == hash && r.bytes == c.len)
                    }) {
                        self.assets[count] = (render::NO_ASSET, r.offset);
                    } else {
                        if total + c.len > upload::MAX_BYTES {
                            break;
                        }
                        if selected.is_none() {
                            selected = (0..pack_limit)
                                .filter(|n| !used[*n])
                                .min_by_key(|n| self.packs[*n].as_ref().map_or(0, |p| p.used));
                            if selected.is_none() {
                                break;
                            }
                        }
                        self.stage[total..total + c.len].copy_from_slice(source);
                        self.pending[count] = hash.map(|hash| Record {
                            hash,
                            bytes: c.len,
                            pack: selected.unwrap(),
                            offset: total as u64,
                        });
                        self.assets[count] = (render::NO_ASSET, total as u64);
                        total += c.len;
                    }
                }
                count += 1;
            }
            if count == 0 {
                return Err(-5);
            }
            if let Some(slot) = selected {
                self.evict(slot)?;
                let storage = self.upload.seal(&self.stage[..total])?;
                let handle = match self.channel.as_mut().unwrap().register(
                    storage.id(),
                    storage.generation(),
                    storage.bytes(),
                ) {
                    Ok(handle) => handle,
                    Err(error) => {
                        self.upload.release(storage).map_err(|(e, _)| e)?;
                        return Err(error);
                    }
                };
                self.packs[slot] = Some(Pack {
                    storage,
                    handle,
                    used: self.serial,
                });
                for r in self.pending.iter().copied().flatten() {
                    // Metadata overflow only evicts cache lookup entries. The
                    // containing sealed pack and its handle stay retained.
                    let index = self.records.iter().position(Option::is_none).unwrap_or(0);
                    self.records[index] = Some(r);
                }
                for (index, a) in self.assets[..count].iter_mut().enumerate() {
                    if matches!(self.group[start + index].op, 4 | 6) && a.0 == render::NO_ASSET {
                        a.0 = handle;
                    }
                }
                used[slot] = true;
            }
            self.serial = self.serial.checked_add(1).ok_or(-5isize)?;
            for (n, p) in self.packs.iter_mut().enumerate() {
                if used[n] {
                    p.as_mut().unwrap().used = self.serial;
                }
            }
            let channel = self.channel.as_ref().unwrap();
            let identity = channel.identity();
            let mut index = 0;
            let len = gpu_painter::encode_batch_with_scratch(
                channel.next_scope(),
                identity.width,
                identity.height,
                &self.group[start..start + count],
                &mut self.wire,
                &mut self.encoded_draws,
                |_| {
                    while !matches!(self.group[start + index].op, 4 | 6) {
                        index += 1;
                    }
                    let a = self.assets[index];
                    index += 1;
                    Ok(a)
                },
            )
            .map_err(|_| -1isize)?;
            self.submit(len, false)?;
            start += count;
        }
        Ok(())
    }
}

/// Successful preparation means the private probe target was discarded.
/// This bit permits a read-only recheck. It never grants access by itself.
#[cfg(any(test, all(target_os = "none", target_arch = "x86_64")))]
mod video_admission {
    use super::BUSY;
    use core::sync::atomic::{AtomicBool, Ordering};
    pub(super) struct Qualification(AtomicBool);
    impl Qualification {
        pub const fn new() -> Self {
            Self(AtomicBool::new(false))
        }
        pub fn publish(&self, ready: bool) {
            self.0.store(ready, Ordering::Release);
        }
        pub fn during_paint(
            &self,
            width: u32,
            height: u32,
            check_binding: impl FnOnce() -> Result<bool, isize>,
        ) -> Result<bool, isize> {
            if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
                return Err(-1);
            }
            if !self.0.load(Ordering::Acquire) {
                return Err(BUSY);
            }
            // No access to CLIENT or its scratch buffer. Revalidate each
            // request with the kernel even after successful preparation.
            if check_binding()? && self.0.load(Ordering::Acquire) {
                Ok(true)
            } else {
                Err(BUSY)
            }
        }
    }

    #[cfg(test)]
    #[test]
    fn paint_contention_can_only_recheck_an_already_qualified_video_binding() {
        let q = Qualification::new();
        assert_eq!(q.during_paint(640, 360, || panic!()), Err(BUSY));
        q.publish(true);
        assert_eq!(q.during_paint(640, 360, || Ok(true)), Ok(true));
        assert_eq!(q.during_paint(0, 360, || panic!()), Err(-1));
        assert_eq!(q.during_paint(640, 360, || Ok(false)), Err(BUSY));
        assert_eq!(q.during_paint(640, 360, || Err(-8)), Err(-8));
        assert_eq!(
            q.during_paint(640, 360, || {
                q.publish(false);
                Ok(true)
            }),
            Err(BUSY)
        );
        assert_eq!(q.during_paint(640, 360, || panic!()), Err(BUSY));
    }
}

#[cfg(all(target_os = "none", target_arch = "x86_64"))]
mod native {
    use super::*;
    use core::{
        cell::UnsafeCell,
        sync::atomic::{AtomicBool, Ordering},
    };
    use osaiku_gpu_runtime::native::{self, Native};
    struct Clock;
    impl Wait for Clock {
        fn now_ms(&self) -> Result<u64, isize> {
            native::clock_millis()
        }
        // Painter/compositord run on the main thread. THREAD_SLEEP is worker
        // only; falling back to YIELD keeps the UI class continuously runnable
        // while its renderer/backend compete for System service. A local
        // event wait relinquishes demand without consuming application IPC.
        // Completion is latched, including the POLL -> WAIT race.
        fn wait(&mut self) {
            let _ = crate::desktop::graphics_event_wait(200_000);
        }
    }
    struct Global(UnsafeCell<Client<Native, Native, Clock>>);
    unsafe impl Sync for Global {}
    static CLIENT: Global = Global(UnsafeCell::new(Client::new(Native, Native, Clock)));
    static LOCK: AtomicBool = AtomicBool::new(false);
    static VIDEO: video_admission::Qualification = video_admission::Qualification::new();
    unsafe extern "C" fn dispatch(c: *mut Command) -> i32 {
        if c.is_null() {
            return 22;
        }
        if LOCK
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return crate::gpu_painter::CLIENT_CONTENDED as i32;
        }
        let client = unsafe { &mut *CLIENT.0.get() };
        let result = unsafe { client.dispatch(&mut *c) };
        if !client.healthy() {
            VIDEO.publish(false);
        }
        let refused = client.refused;
        LOCK.store(false, Ordering::Release);
        result.err().map_or(0, |e| match e {
            _ if refused => gpu_painter::NO_RENDERER as i32,
            BUSY | osaiku_gpu_protocol::channel::FRAME_DEFERRED => 16,
            osaiku_gpu_protocol::channel::NO_SPACE => {
                osaiku_gpu_protocol::channel::FRAME_NO_SPACE[0] as i32
            }
            -1 => 22,
            -8 => 13,
            _ => 5,
        })
    }
    pub(super) fn prepare_video(width: u32, height: u32) -> Result<bool, isize> {
        if LOCK
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return VIDEO.during_paint(width, height, || {
                osaiku_gpu_runtime::channel::vp9_stream(&mut Native)
            });
        }
        VIDEO.publish(false);
        // Serialize both setup commands with the painter. Only a fresh
        // channel can start the private probe target.
        let result = unsafe { (&mut *CLIENT.0.get()).prepare_vp9(width, height) };
        VIDEO.publish(result == Ok(true));
        LOCK.store(false, Ordering::Release);
        result
    }
    pub fn install(application: u32) {
        install_if_granted(application, crate::launch::current().ok());
    }

    /// External packages receive their application number at launch.
    pub fn install_current() {
        if let Ok(context) = crate::launch::current() {
            // The label in the legacy painter log is 32-bit. Authorization
            // uses the authenticated context even for a larger application ID.
            install_if_granted(
                u32::try_from(context.application).unwrap_or(0),
                Some(context),
            );
        }
    }

    fn install_if_granted(application: u32, context: Option<crate::launch::Context>) {
        gpu_painter::label(application);
        // The same HostedRaster/Scene/Painter API serves both modes. Ordinary
        // UI never opens a channel, loads Mesa or uploads GPU asset packs.
        // This is only an optimization; the kernel rechecks authority on use.
        if context.is_some_and(|c| c.permissions & crate::launch::permission::GPU_RENDER != 0) {
            gpu_painter::install(dispatch);
            crate::log_write("app-render:v1;mode=gpu-opt-in;fallback=cpu;compositor=independent\n");
        } else {
            crate::log_write("app-render:v1;mode=cpu;reason=no-gpu-grant;compositor=independent\n");
        }
    }
    pub unsafe fn composition(c: &mut crate::gpu_compositor::Command) -> Result<(), u32> {
        if LOCK
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err(16);
        }
        let result = unsafe { (&mut *CLIENT.0.get()).compose(c) };
        LOCK.store(false, Ordering::Release);
        result.map_err(|e| match e {
            BUSY => 16,
            osaiku_gpu_protocol::channel::NO_SPACE => 28,
            -1 => 22,
            -8 => 13,
            _ => 5,
        })
    }
}
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
pub use native::composition;
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
pub use native::{install, install_current};

pub use osaiku_gpu_protocol::channel::Vp9Probe;
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
pub mod video {
    pub use osaiku_gpu_protocol::{backend as rpc, video::*};
    pub use osaiku_gpu_runtime::video_output::Reader;
    use osaiku_gpu_runtime::{backend::Client, channel::Channel, native::Native};
    fn retry_busy(mut check: impl FnMut() -> Result<bool, isize>) -> Result<bool, isize> {
        let mut reply = check();
        for _ in 0..3 {
            if reply != Err(osaiku_gpu_protocol::channel::BUSY) {
                break;
            }
            crate::desktop::thread_sleep(1000);
            reply = check();
        }
        reply
    }
    pub fn available() -> bool {
        retry_busy(|| osaiku_gpu_runtime::channel::vp9_stream(&mut Native)) == Ok(true)
    }
    /// Serialize setup with drawing. Once qualified, use an independent
    /// kernel binding query if a paint is in progress.
    pub fn try_available_for_surface(width: u32, height: u32) -> Result<bool, isize> {
        if !crate::gpu_painter::available() {
            return Ok(false);
        }
        retry_busy(|| super::native::prepare_video(width, height))
    }
    pub fn available_for_surface(width: u32, height: u32) -> bool {
        try_available_for_surface(width, height).unwrap_or(false)
    }
    pub fn route() -> Result<[u64; 5], isize> {
        let id = Channel::connect(Native)?.identity();
        Ok([
            id.client,
            id.session,
            id.generation,
            id.device,
            id.connection,
        ])
    }
    pub fn call(route: [u64; 5], packet: &mut [u8], bytes: usize) -> Result<usize, isize> {
        let [client, session, generation, device, connection] = route;
        let peer = rpc::Peer {
            client,
            renderer: client,
            session,
            generation,
            device,
            connection,
        };
        Client::video(Native, peer)?.call(packet, bytes)
    }
}
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
pub fn vp9_probe() -> Result<Vp9Probe, isize> {
    osaiku_gpu_runtime::channel::vp9_probe(&mut osaiku_gpu_runtime::native::Native)
}
