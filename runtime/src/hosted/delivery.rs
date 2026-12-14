//! One native host per process. Count locally rather than sending per-frame
//! logs or querying the renderer. These relaxed samples carry no authority.
use core::sync::atomic::{AtomicU16, Ordering::Relaxed};
use osaiku_gpu_protocol::playback::Delivery;

static NOTICES: AtomicU16 = AtomicU16::new(0);
static FOLDED: AtomicU16 = AtomicU16::new(0);
static PUBLISHED: AtomicU16 = AtomicU16::new(0);
static SEALED: AtomicU16 = AtomicU16::new(0);
static DEFERRED: AtomicU16 = AtomicU16::new(0);

pub(super) fn notice(sent: bool) {
    (if sent { &NOTICES } else { &FOLDED }).fetch_add(1, Relaxed);
}
pub(super) fn published() {
    PUBLISHED.fetch_add(1, Relaxed);
}
pub(super) fn sealed() {
    SEALED.fetch_add(1, Relaxed);
}
pub(super) fn deferred() {
    DEFERRED.fetch_add(1, Relaxed);
}

pub(crate) fn snapshot(mut source: Delivery) -> Delivery {
    source.notices = NOTICES.load(Relaxed);
    source.folded = FOLDED.load(Relaxed);
    source.published = PUBLISHED.load(Relaxed);
    source.sealed = SEALED.load(Relaxed);
    source.deferred = DEFERRED.load(Relaxed);
    source
}
