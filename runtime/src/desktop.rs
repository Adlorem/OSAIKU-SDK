//! Native desktop and filesystem client operations. The kernel checks the
//! caller's protected profile and every window/object binding; names grant no rights.
use crate::{abi::*, process::*, session::*};
pub use crate::{
    ipc::ReplyError, log_write, process_exit, scheduler_yield, ui_fullscreen, ui_video_cancel,
    ui_video_refresh, ui_video_refresh_at, ui_view_invalidate, yield_to as yield_to_endpoint,
};
pub fn ipc_send_bytes_to(peer: ProcessEndpoint, bytes: &[u8]) -> isize {
    unsafe { crate::reply_slot::send_application(peer, bytes) }
}
pub use ipc_send_bytes_to as ipc_send_reply_to;
pub fn ipc_send_reply_with_metadata(
    peer: ProcessEndpoint,
    bytes: &[u8],
    kind: u64,
    id: u64,
) -> isize {
    unsafe { crate::reply_slot::send_application_with_metadata(peer, bytes, kind, id) }
}

pub fn ipc_reply_and_yield(peer: ProcessEndpoint, bytes: &[u8]) -> Result<(), ReplyError> {
    let id =
        crate::lifecycle::WindowSessionTeardownReceipt::decode(bytes).map_or(0, |r| r.notice_id);
    crate::ipc::send_then_handoff(
        || ipc_send_reply_with_metadata(peer, bytes, 2, id),
        || crate::yield_to(peer),
    )
}
pub fn process_self_endpoint(out: &mut ProcessEndpoint) -> isize {
    match crate::process_self() {
        Ok(v) => {
            *out = v;
            0
        }
        Err(e) => e,
    }
}
pub fn ipc_recv_from_endpoint(b: &mut [u8], s: &mut ProcessEndpoint) -> isize {
    crate::ipc_receive(crate::ipc::ReceiveMode::Blocking, b, s)
}
pub fn ipc_recv_timed(b: &mut [u8], s: &mut ProcessEndpoint, t: u64) -> isize {
    crate::ipc_receive(crate::ipc::ReceiveMode::Timed { timeout_us: t }, b, s)
}
static UI_PUBLISHED_EPOCH: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
fn syscall1(number: u64, a0: u64) -> u64 {
    unsafe { crate::raw::syscall(number, [a0, 0, 0, 0, 0]) }
}
fn syscall2(number: u64, a0: u64, a1: u64) -> u64 {
    unsafe { crate::raw::syscall(number, [a0, a1, 0, 0, 0]) }
}
fn syscall4(number: u64, a0: u64, a1: u64, a2: u64, a3: u64) -> u64 {
    unsafe { crate::raw::syscall(number, [a0, a1, a2, a3, 0]) }
}
fn syscall5(number: u64, a0: u64, a1: u64, a2: u64, a3: u64, a4: u64) -> u64 {
    unsafe { crate::raw::syscall(number, [a0, a1, a2, a3, a4]) }
}
pub fn file_operation(
    request: &crate::files::FileRequest,
    reply: &mut crate::files::FileReply,
) -> isize {
    syscall2(
        crate::abi::number::FILE_OPERATION,
        request as *const _ as u64,
        reply as *mut _ as u64,
    ) as isize
}
/// # Safety
/// The entry, argument and aligned stack must remain valid for the new thread
/// until it exits; concurrent access must obey Rust's aliasing rules.
pub unsafe fn thread_create(request: &crate::threads::Create) -> isize {
    syscall1(
        crate::abi::number::THREAD_CREATE,
        request as *const _ as u64,
    ) as isize
}
pub fn thread_join(id: u64, code: &mut u64) -> isize {
    syscall2(crate::abi::number::THREAD_JOIN, id, code as *mut _ as u64) as isize
}
pub fn thread_sleep(micros: u64) -> isize {
    syscall1(crate::abi::number::THREAD_SLEEP, micros) as isize
}
/// Latched graphics completion wait, valid on the main thread as well as
/// workers. Does not receive or discard application IPC messages.
pub fn graphics_event_wait(micros: u64) -> isize {
    syscall1(crate::abi::number::THREAD_EVENT_WAIT, micros) as isize
}
pub fn thread_exit(code: u64) -> ! {
    syscall1(crate::abi::number::THREAD_EXIT, code);
    loop {
        core::hint::spin_loop();
    }
}
pub fn file_manager_content_submit(
    payload: &crate::file_manager::ContentFrame,
    bytes: &[u8],
    status: &mut crate::window::UiDocumentWindowChannelStatusRecord,
) -> isize {
    syscall4(
        348,
        payload as *const _ as u64,
        status as *mut _ as u64,
        bytes.as_ptr() as u64,
        bytes.len() as u64,
    ) as isize
}
pub fn file_browser_snapshot(
    window: u64,
    generation: u64,
    view: &mut crate::file_manager::View,
) -> isize {
    syscall4(
        crate::file_browser::SYSCALL,
        crate::file_browser::SNAPSHOT,
        window,
        generation,
        view as *mut _ as u64,
    ) as isize
}
pub fn file_browser_snapshot_with_metadata(
    window: u64,
    generation: u64,
    view: &mut crate::file_manager::View,
    metadata: &mut crate::file_browser::PageMetadata,
) -> isize {
    syscall5(
        crate::file_browser::SYSCALL,
        crate::file_browser::SNAPSHOT_WITH_METADATA,
        window,
        generation,
        view as *mut _ as u64,
        metadata as *mut _ as u64,
    ) as isize
}
pub fn file_browser_devices(
    window: u64,
    generation: u64,
    devices: &mut crate::file_browser::Devices,
) -> isize {
    syscall4(
        crate::file_browser::SYSCALL,
        crate::file_browser::DEVICES,
        window,
        generation,
        devices as *mut _ as u64,
    ) as isize
}
pub fn file_browser_volumes(
    window: u64,
    generation: u64,
    volumes: &mut crate::file_browser::VolumeList,
) -> isize {
    syscall4(
        crate::file_browser::SYSCALL,
        crate::file_browser::VOLUMES,
        window,
        generation,
        volumes as *mut _ as u64,
    ) as isize
}
pub fn file_browser_picker(
    window: u64,
    generation: u64,
    picker: &mut crate::file_browser::Picker,
) -> isize {
    syscall4(
        crate::file_browser::SYSCALL,
        crate::file_browser::PICKER,
        window,
        generation,
        picker as *mut _ as u64,
    ) as isize
}
/// Tell the system which files the person has marked, before the frame that
/// shows them (`file_browser::MARK`).
pub fn file_browser_mark(
    window: u64,
    generation: u64,
    marks: u64,
    files: &[crate::file_browser::Mark],
) -> isize {
    if crate::file_browser::marked(marks) != files.len() as u64 {
        return crate::abi::SYSCALL_ERR_INVALID_BUFFER;
    }
    syscall5(
        crate::file_browser::SYSCALL,
        crate::file_browser::MARK,
        window,
        generation,
        marks,
        files.as_ptr() as u64,
    ) as isize
}
/// The numbers of the files at `files.len()` places from `first` on
/// (`file_browser::RANGE`). Busy while the system still has to list the folder.
pub fn file_browser_range(window: u64, generation: u64, first: u32, files: &mut [u32]) -> isize {
    syscall5(
        crate::file_browser::SYSCALL,
        crate::file_browser::RANGE,
        window,
        generation,
        crate::file_browser::marks(first, files.len()),
        files.as_mut_ptr() as u64,
    ) as isize
}
pub fn file_browser_viewport(
    window: u64,
    generation: u64,
    part: crate::file_browser::Part,
    hash: u64,
) -> isize {
    syscall5(
        crate::file_browser::SYSCALL,
        crate::file_browser::VIEWPORT,
        window,
        generation,
        part.word(),
        hash,
    ) as isize
}
pub fn ui_action_take_for(window: u64, event: &mut crate::window::Event) -> isize {
    // SAFETY: output is exclusively borrowed through the copying trap.
    unsafe { crate::raw::ui_action_take_for(window, event) }
}
pub fn ui_published_epoch() -> u64 {
    UI_PUBLISHED_EPOCH.load(core::sync::atomic::Ordering::Acquire)
}
pub fn ui_frame_offer(
    request: &crate::window::UiDocumentWindowPresentRequest,
    owner: crate::process::ProcessEndpoint,
) -> Result<crate::surface::FrameOffer, isize> {
    use crate::surface::*;
    let query = Request {
        version: VERSION,
        operation: QUERY,
        ..Request::default()
    };
    let mut receipt = Receipt::default();
    let code = unsafe { transition(&query, &mut [], &mut receipt) };
    if code != 0 {
        return Err(code);
    }
    let target = Target {
        owner: owner.encode(),
        window: request.expected_window_id,
        incarnation: request.expected_window_generation,
        epoch: receipt.epoch,
    };
    frame_offer_with(
        target,
        request.request_id,
        request.request_hash,
        |r, b, o| unsafe { transition(r, b, o) },
    )
    .map_err(|_| crate::abi::SYSCALL_ERR_INVALID_STATE)
}
pub fn ui_publish_pixels_with_images(
    request: &crate::window::UiDocumentWindowPresentRequest,
    owner: crate::process::ProcessEndpoint,
    bytes: &[u8],
    images: &'static [osaiku_ui::image::ImageSet],
) -> isize {
    let offer = match ui_frame_offer(request, owner) {
        Ok(v) => v,
        Err(code) => return code,
    };
    ui_publish_offered_pixels_with_images(offer, bytes, images)
}
pub fn ui_publish_offered_pixels_with_images(
    offer: crate::surface::FrameOffer,
    bytes: &[u8],
    images: &'static [osaiku_ui::image::ImageSet],
) -> isize {
    use crate::surface::*;
    static RASTER: crate::hosted::HostedRaster = crate::hosted::HostedRaster::new();
    match RASTER.publish_with_images(
        offer,
        bytes,
        images,
        |r, b, o| unsafe { transition(r, b, o) },
        || {
            let code = scheduler_yield();
            if code == 0 {
                Ok(())
            } else {
                Err(code)
            }
        },
    ) {
        Ok(handle) => {
            UI_PUBLISHED_EPOCH.store(handle.target.epoch, core::sync::atomic::Ordering::Release);
            0
        }
        Err(crate::hosted::RasterError::Publish(
            PublishError::Receipt | PublishError::Cleanup { .. },
        )) => process_exit(57),
        Err(_) => crate::abi::SYSCALL_ERR_INVALID_STATE,
    }
}
/// # Safety
/// A released mapping must have no live references, pending workers or executing
/// code. Newly mapped memory must be initialized before typed access.
pub unsafe fn process_session_memory_transition(
    request: &ProcessSessionMemoryRequest,
    receipt_out: &mut ProcessSessionMemoryReceipt,
) -> isize {
    // SAFETY: native adapter; caller upholds the mapping lifetime contract.
    unsafe { crate::raw::session_memory_transition(request, receipt_out) }
}
