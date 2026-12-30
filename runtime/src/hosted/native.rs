use super::*;
use crate::{abi::*, application::*, ipc::ReceiveMode, process::*, session::*, *};
use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, Ordering},
};
use osaiku_ui::Identity;

struct Wire(UnsafeCell<[u8; osaiku_ui::MAX_WIRE]>);
// Only the process's unique, non-returning run() invocation accesses this buffer.
unsafe impl Sync for Wire {}
static WIRE: Wire = Wire(UnsafeCell::new([0; osaiku_ui::MAX_WIRE]));
static RUNNING: AtomicBool = AtomicBool::new(false);
static RASTER: HostedRaster = HostedRaster::new();
/// What an agent asks for and the answer, too large for the application stack.
struct Inquiry(UnsafeCell<(questions::Question, questions::Change, questions::Answer)>);
// As for WIRE: only the process's unique run() invocation accesses it.
unsafe impl Sync for Inquiry {}
static INQUIRY: Inquiry = Inquiry(UnsafeCell::new((
    questions::Question::EMPTY,
    questions::Change::EMPTY,
    questions::Answer::EMPTY,
)));
/// What is pasted into a field of one line, which holds less than this.
struct Paste(UnsafeCell<[u8; 4096]>);
// As for WIRE: only the process's unique run() invocation accesses it.
unsafe impl Sync for Paste {}
static PASTE: Paste = Paste(UnsafeCell::new([0; 4096]));
const INITD: ProcessId = ProcessId(1);

struct State<A> {
    window: WindowSession,
    app: A,
    language: u64,
    current: Identity,
    previous: Identity,
    dirty: bool,
    model_changed: bool,
    visible: bool,
    next_observation: u64,
    tooltip: osaiku_ui::tooltip::State,
    tooltip_geometry: u64,
    menu_rest: osaiku_ui::menu::Rest,
}

/// Run the window-host protocol using the kernel-issued launch context.
/// The image must already be admitted; this cannot grant authority.
/// One process owns one session. All IPC senders and submitted status records
/// are checked; view preparation/refusal preserves the last accepted picture.
/// Protocol/transport corruption exits the process for kernel reclamation.
pub fn run<A: WindowApplication>() -> ! {
    run_impl::<A, true>()
}

/// Compatibility alias for the application-rendered publication path.
pub fn run_with_surfaces<A: WindowApplication>() -> ! {
    run_impl::<A, true>()
}

fn run_impl<A: WindowApplication, const SURFACES: bool>() -> ! {
    if RUNNING.swap(true, Ordering::AcqRel)
        || core::mem::size_of::<State<A>>() > PROCESS_SESSION_MEMORY_PAGE_SIZE as usize
    {
        process_exit(40);
    }
    let owner = process_self().unwrap_or_else(|_| process_exit(41));
    let context = crate::launch::current().unwrap_or_else(|_| process_exit(41));
    if !context.valid_for(owner) {
        process_exit(41);
    }
    let app_id = context.application;
    let mut session: Option<SessionPage<State<A>>> = None;
    let mut memory_id = 0;
    let mut teardown_id = 0;
    let mut retry = super::retry::FrameRetry::default();
    let mut notice = super::retry::PendingNotice::default();
    loop {
        checkpoint(&mut session);
        let mut bytes = [0; MAX_IPC_MESSAGE_LEN];
        let mut sender = ProcessEndpoint::unbound(ProcessId::KERNEL);
        let mut mode = ReceiveMode::Blocking;
        if let Some(page) = session.as_mut() {
            let state = page.value_mut();
            if state.current.epoch != 0
                && (state.app.observe_window_state() || state.app.tooltips())
            {
                if let Ok(now) = monotonic_ms() {
                    if now >= state.next_observation {
                        state.next_observation = now.saturating_add(200);
                        let id = state.current;
                        let target = crate::surface::Target {
                            owner: id.owner,
                            window: id.window,
                            incarnation: id.incarnation,
                            epoch: id.epoch,
                        };
                        if let Ok(observation) = crate::surface::window_state_with(
                            target,
                            |req, bytes, receipt| unsafe {
                                crate::surface::transition(req, bytes, receipt)
                            },
                        ) {
                            state.visible = observation.visible != 0;
                            let changed = state.app.window_state(observation);
                            let help_changed = if observation.geometry_revision
                                != state.tooltip_geometry
                                || !state.visible
                            {
                                state.tooltip.cancel()
                            } else {
                                false
                            };
                            state.tooltip_geometry = observation.geometry_revision;
                            state.model_changed |= changed | help_changed;
                            state.dirty |= changed | help_changed;
                        }
                    }
                }
            }
            if context.permissions & crate::launch::permission::AGENT_ANSWERS != 0 {
                let changed = answer(&mut state.app, state.current);
                state.model_changed |= changed;
                state.dirty |= changed;
            }
            let changed = state.app.poll()
                | if state.app.tooltips() && state.tooltip.active() {
                    match monotonic_ms() {
                        Ok(now) => state.tooltip.tick(now),
                        Err(_) => state.tooltip.cancel(),
                    }
                } else {
                    false
                };
            // The pointer stays on an entry of an open menu.
            let rested = monotonic_ms()
                .ok()
                .and_then(|now| state.menu_rest.due(now))
                .is_some_and(|event| {
                    // The view may have been drawn again since the pointer came.
                    let target = state.current;
                    state
                        .app
                        .event(&osaiku_ui::input::Event { target, ..event })
                });
            state.model_changed |= changed | rested;
            state.dirty |= changed | rested;
            let retry_us = if retry.pending() {
                retry.poll(
                    monotonic_ms().unwrap_or(u64::MAX),
                    state.visible,
                    &mut state.model_changed,
                )
            } else {
                None
            };
            if state.visible && state.dirty && state.current.revision != 0 && retry_us.is_none() {
                let sent = notice.send(monotonic_ms().ok(), || {
                    ui_view_invalidate(&state.current) == SYSCALL_OK
                });
                super::delivery::notice(sent);
            } else {
                notice.clear();
            }
            let tooltip_interval = if state.tooltip.active() {
                monotonic_ms()
                    .ok()
                    .and_then(|now| state.tooltip.interval_us(now))
            } else {
                None
            };
            let menu_interval = monotonic_ms()
                .ok()
                .and_then(|now| state.menu_rest.interval_us(now));
            if let Some(interval) = state
                .app
                .poll_interval_us()
                .into_iter()
                .chain(menu_interval)
                .chain(tooltip_interval)
                .chain((state.visible && state.dirty).then_some(retry_us.unwrap_or(50_000)))
                .min()
            {
                mode = ReceiveMode::Timed {
                    timeout_us: interval.clamp(1, 200_000),
                };
            }
        }
        let received = ipc_receive(mode, &mut bytes, &mut sender);
        if received == SYSCALL_ERR_TIMEOUT {
            continue;
        }
        if received == SYSCALL_ERR_MAILBOX_EMPTY
            || received == crate::ipc::RECEIVE_INTERRUPTED as isize
        {
            retry.notified();
            continue;
        }
        if received <= 0 || received as usize > bytes.len() {
            process_exit(21);
        }
        if sender.process_id != INITD
            && session.as_mut().is_some_and(|p| {
                p.value_mut()
                    .app
                    .service_message(sender, &bytes[..received as usize])
            })
        {
            continue;
        }
        let message = ApplicationHost::FixedService(INITD)
            .classify(sender, &bytes[..received as usize])
            .unwrap_or_else(|_| process_exit(22));
        match message {
            ApplicationMessage::Report => send(sender, APPLICATION_REPLY_RUNNING, true, 0, 0),
            ApplicationMessage::Exit => {
                if let Some(mut page) = session.take() {
                    page.value_mut().app.closing();
                    release(page.retire(), &mut memory_id);
                }
                process_exit(0);
            }
            ApplicationMessage::Present(payload) => {
                notice.clear();
                let request = UiDocumentWindowPresentRequest::decode(payload)
                    .unwrap_or_else(|| process_exit(44));
                let state = session
                    .as_mut()
                    .unwrap_or_else(|| process_exit(44))
                    .value_mut();
                if request.expected_app_id != app_id || !state.window.matches_present(&request) {
                    process_exit(44);
                }
                // SAFETY: run's process-wide guard uniquely owns WIRE forever.
                let wire = unsafe { &mut *WIRE.0.get() };
                let decline_code = core::cell::Cell::new(1000i64);
                let offer = if SURFACES {
                    match state.window.frame_offer_with(
                        &request,
                        app_id,
                        owner,
                        |req, bytes, receipt| unsafe {
                            crate::surface::transition(req, bytes, receipt)
                        },
                    ) {
                        Ok(offer) => Some(offer),
                        Err(error) => {
                            log_present_failure(app_id, "offer", &error);
                            if matches!(
                                error,
                                crate::surface::PublishError::Receipt
                                    | crate::surface::PublishError::Cleanup { .. }
                            ) {
                                process_exit(57);
                            }
                            None
                        }
                    }
                } else {
                    None
                };
                if offer.is_some() || !SURFACES {
                    decline_code.set(2000);
                }
                let len = if let Some(offer) = offer.as_ref() {
                    Some(super::render_offered(
                        &mut state.app,
                        offer,
                        &mut state.language,
                        wire,
                    ))
                } else if !SURFACES {
                    super::sync_window_language(&mut state.app, &mut state.language);
                    Some(state.app.render(wire))
                } else {
                    None
                }
                .and_then(|result| {
                    result
                        .map_err(|error| log_present_failure(app_id, "render", &error))
                        .ok()
                })
                .filter(|len| {
                    let valid = *len > 0 && *len <= wire.len();
                    if !valid {
                        decline_code.set(3000);
                    }
                    valid
                });
                let len = len.and_then(|len| {
                    if state.app.tooltips() && state.tooltip.active() {
                        if let Some(offer) = offer.as_ref() {
                            decline_code.set(4000);
                            return RASTER
                                .prepare_tooltips(
                                    wire,
                                    len,
                                    offer.geometry.content.width,
                                    offer.geometry.content.height,
                                    &mut state.tooltip,
                                )
                                .map_err(|e| log_present_failure(app_id, "tooltip", &e))
                                .ok();
                        }
                    }
                    Some(len)
                });
                let sealed = if SURFACES {
                    len.and_then(|len| {
                        decline_code.set(4000);
                        let result = RASTER.publish_with_damage(
                            offer?,
                            &wire[..len],
                            state.app.images(),
                            state.app.image_damage(),
                            state.app.prefer_shared_surface(),
                            state.current.revision != 0 && retry.prefer_wait(),
                            |req, bytes, receipt| unsafe {
                                crate::surface::transition(req, bytes, receipt)
                            },
                            || {
                                let code = scheduler_yield();
                                if code == SYSCALL_OK {
                                    Ok(())
                                } else {
                                    Err(code)
                                }
                            },
                        );
                        if result == Err(RasterError::Deferred) && state.current.revision != 0 {
                            // The old surface and its input identity remain authoritative.
                            // Do not retain the offer, handles or layer addresses.
                            decline_code.set(0);
                            super::delivery::deferred();
                            retry.defer(monotonic_ms().unwrap_or(0));
                            state.dirty = true;
                        } else if let Err(error) = &result {
                            log_present_failure(app_id, "raster", error);
                        }
                        match result {
                            Ok(handle) => Some(handle),
                            Err(
                                RasterError::Publish(
                                    crate::surface::PublishError::Receipt
                                    | crate::surface::PublishError::Cleanup { .. },
                                )
                                | RasterError::Checkpoint(_),
                            ) => process_exit(57),
                            Err(_) => None,
                        }
                    })
                } else {
                    None
                };
                let mut status = UiDocumentWindowChannelStatusRecord::EMPTY;
                let accepted = len
                    .filter(|_| !SURFACES || sealed.is_some())
                    .and_then(|len| {
                        decline_code.set(3000);
                        let frame = UiDocumentWindowContentFrame::for_ui(&request, &wire[..len])?;
                        state.app.before_submit();
                        // Bound backpressure; a refusal leaves the previous view.
                        let mut result = SYSCALL_ERR_BUSY;
                        for _ in 0..8 {
                            result = ui_content_submit(&frame, &wire[..len], &mut status);
                            if result != SYSCALL_ERR_BUSY {
                                break;
                            }
                            if scheduler_yield() != SYSCALL_OK {
                                process_exit(49);
                            }
                        }
                        if result != UI_DOCUMENT_WINDOW_CHANNEL_STATUS_OK as isize {
                            decline_code.set(5000 + result.unsigned_abs().min(999) as i64);
                            log_present_failure(app_id, "submit", &result);
                        }
                        (result == UI_DOCUMENT_WINDOW_CHANNEL_STATUS_OK as isize).then_some(())
                    })
                    .is_some();
                clear(wire);
                if accepted {
                    if !status.is_submitted_for(&request, owner) {
                        process_exit(47);
                    }
                    state.previous = state.current;
                    state.current = Identity {
                        epoch: sealed.map_or(0, |h| h.target.epoch),
                        owner: owner.encode(),
                        window: request.expected_window_id,
                        incarnation: request.expected_window_generation,
                        revision: status.next_public_generation,
                    };
                    if let Some(handle) = sealed {
                        if (
                            handle.target.owner,
                            handle.target.window,
                            handle.target.incarnation,
                            handle.revision,
                        ) != (
                            state.current.owner,
                            state.current.window,
                            state.current.incarnation,
                            state.current.revision,
                        ) {
                            process_exit(47);
                        }
                    }
                    if state.previous.epoch != state.current.epoch {
                        state.previous = osaiku_ui::Action::EMPTY.target;
                    }
                    retry = super::retry::FrameRetry::default();
                    state.dirty = state.model_changed;
                    state.app.submitted(state.current);
                    send(sender, &status.encode(), false, 1, request.request_id);
                } else {
                    state.app.submission_refused();
                    if decline_code.get() == 0 {
                        send(
                            sender,
                            &ui_content_declined(&request),
                            false,
                            1,
                            request.request_id,
                        );
                        continue;
                    }
                    send(
                        sender,
                        &ui_content_declined_with_code(&request, decline_code.get()),
                        false,
                        1,
                        request.request_id,
                    );
                }
            }
            ApplicationMessage::Teardown(payload) => {
                let notice = WindowSessionTeardownNotice::decode(payload);
                let validated = validate_window_session_teardown_notice(
                    notice.as_ref(),
                    app_id,
                    u64::from(owner.process_id.0),
                    teardown_id,
                );
                let receipt = match validated {
                    Err(error) => {
                        if error.consumes_notice_id() {
                            if let Some(notice) = notice.as_ref() {
                                teardown_id = notice.notice_id;
                            }
                        }
                        WindowSessionTeardownReceipt::rejected(
                            notice.as_ref(),
                            error.status(),
                            error.reason(),
                            u64::from(session.is_some()),
                        )
                    }
                    Ok(notice) => {
                        teardown_id = notice.notice_id;
                        if session
                            .as_ref()
                            .is_some_and(|p| p.value().window.matches_teardown(notice))
                        {
                            // Check cursor exhaustion before detaching the owner.
                            memory_id.checked_add(1).unwrap_or_else(|| process_exit(51));
                            session.as_mut().unwrap().value_mut().app.closing();
                            let mapping = session.take().unwrap().retire();
                            release(mapping, &mut memory_id);
                            WindowSessionTeardownReceipt::released(notice, &mapping, 0)
                        } else {
                            WindowSessionTeardownReceipt::rejected(
                                Some(notice),
                                WINDOW_SESSION_TEARDOWN_STATUS_STALE,
                                WINDOW_SESSION_TEARDOWN_REASON_UNKNOWN_SESSION,
                                u64::from(session.is_some()),
                            )
                        }
                    }
                }
                .unwrap_or_else(|| process_exit(54));
                send(
                    sender,
                    &receipt.encode(),
                    true,
                    2,
                    notice.as_ref().map_or(0, |n| n.notice_id),
                );
            }
            ApplicationMessage::Other(payload) if payload.len() == DOCUMENT_EDITOR_COMMAND_SIZE => {
                let command = WindowCommand::decode(payload).unwrap_or_else(|| process_exit(31));
                let response = if command.command_kind == DOCUMENT_EDITOR_COMMAND_OPEN
                    && session.is_none()
                {
                    match WindowSession::open(&command) {
                        Err(error) => error,
                        Ok(window) => {
                            let id = memory_id.checked_add(1).unwrap_or_else(|| process_exit(50));
                            let request = ProcessSessionMemoryRequest::map(
                                id,
                                window.session_key(),
                                core::mem::size_of::<State<A>>(),
                            )
                            .unwrap_or_else(|| process_exit(50));
                            let mut mapping = ProcessSessionMemoryReceipt::EMPTY;
                            // SAFETY: new MAP with live stack control records.
                            let result =
                                unsafe { session_memory_transition(&request, &mut mapping) };
                            if result == PROCESS_SESSION_MEMORY_STATUS_RESOURCE_UNAVAILABLE as isize
                                && mapping.matches_request(&request, u64::from(owner.process_id.0))
                                && mapping.status
                                    == PROCESS_SESSION_MEMORY_STATUS_RESOURCE_UNAVAILABLE
                                && mapping.decision == PROCESS_SESSION_MEMORY_DECISION_REJECTED
                            {
                                let reason = resource_reason(mapping.reason)
                                    .unwrap_or_else(|| process_exit(50));
                                reply(
                                    &DocumentEditorStateRecord::canonical_unbound(),
                                    &command,
                                    DOCUMENT_EDITOR_STATUS_RESOURCE_UNAVAILABLE,
                                    DOCUMENT_EDITOR_DECISION_REJECTED,
                                    reason,
                                )
                            } else {
                                let response = window.opened_reply(&command);
                                retry = super::retry::FrameRetry::default();
                                // SAFETY: private just-mapped page, no aliases; the handle
                                // remains outside it and the SDK checks metadata before access.
                                session = Some(unsafe {
                                    open_state(
                                        window,
                                        &context,
                                        &request,
                                        &mapping,
                                        result,
                                        u64::from(owner.process_id.0),
                                    )
                                });
                                memory_id = id;
                                response
                            }
                        }
                    }
                } else if let Some(page) = session.as_mut() {
                    let state = page.value_mut();
                    match state.window.validate_query(&command) {
                        Err(error) => error,
                        Ok(()) => {
                            // Exact reads confirm the observed snapshot. Collect input and
                            // advance it only on a wildcard refresh, never on confirmation.
                            let refresh = command.expected_editor_generation == 0;
                            if refresh && !state.visible {
                                // The host also refreshes on restore. Recheck before
                                // the next receive, even after a very short hide.
                                state.next_observation = 0;
                            }
                            let mut changed = refresh && state.model_changed;
                            for _ in 0..if refresh {
                                osaiku_ui::input::CAPACITY
                            } else {
                                0
                            } {
                                let mut event = osaiku_ui::input::Event::EMPTY;
                                let result = ui_action_take(&mut event);
                                if result == SYSCALL_ERR_MAILBOX_EMPTY {
                                    break;
                                }
                                if result != SYSCALL_OK {
                                    process_exit(55);
                                }
                                if event.target.owner != 0
                                    && (event.target == state.current
                                        || event.target == state.previous)
                                {
                                    if state.app.tooltips() {
                                        changed |= match monotonic_ms() {
                                            Ok(now) => state.tooltip.event(&event, now),
                                            Err(_) => state.tooltip.cancel(),
                                        };
                                    }
                                    match monotonic_ms() {
                                        Ok(now) => state.menu_rest.event(&event, now),
                                        Err(_) => state.menu_rest.cancel(),
                                    }
                                    if event.kind != osaiku_ui::input::HOVER {
                                        // Help activation belongs to the SDK. Preserve keyboard
                                        // focus in the app without dispatching a business action.
                                        let event = if event.kind == osaiku_ui::input::ACTIVATE
                                            && event.action == osaiku_ui::tooltip::ACTION
                                        {
                                            osaiku_ui::input::Event {
                                                kind: osaiku_ui::input::FOCUS,
                                                ..event
                                            }
                                        } else {
                                            event
                                        };
                                        changed |= if event.kind == osaiku_ui::input::FIELD {
                                            field(&mut state.app, &event)
                                        } else {
                                            state.app.event(&event)
                                        };
                                    }
                                }
                            }
                            let response = state.window.query(&command, changed);
                            if refresh && response.status == DOCUMENT_EDITOR_STATUS_OK {
                                state.model_changed = false;
                                state.dirty |= changed;
                            }
                            response
                        }
                    }
                } else {
                    let state = DocumentEditorStateRecord::canonical_unbound();
                    let (status, reason) = classify_document_editor_command(&command, &state)
                        .unwrap_or((
                            DOCUMENT_EDITOR_STATUS_NOT_OPEN,
                            DOCUMENT_EDITOR_REASON_EDITOR_NOT_OPEN,
                        ));
                    reply(
                        &state,
                        &command,
                        status,
                        DOCUMENT_EDITOR_DECISION_REJECTED,
                        reason,
                    )
                };
                send(
                    sender,
                    &response.encode(),
                    false,
                    0x100 + u64::from(command.command_kind),
                    command.command_id,
                );
            }
            ApplicationMessage::Other(payload) => {
                let mut response = [0; MAX_IPC_MESSAGE_LEN];
                let length = session.as_mut().and_then(|p| {
                    p.value_mut()
                        .app
                        .host_message(sender, payload, &mut response)
                });
                match length.filter(|n| *n > 0 && *n <= response.len()) {
                    Some(n) => send(sender, &response[..n], true, 3, 0),
                    None => send(sender, APPLICATION_REPLY_INVALID_COMMAND, true, 4, 0),
                }
                clear(&mut response);
            }
        }
        clear(&mut bytes);
    }
}

fn log_present_failure(app: u64, stage: &str, error: &impl core::fmt::Debug) {
    use core::fmt::Write;
    let mut line = osaiku_ui::text_model::Text::EMPTY;
    if writeln!(
        line,
        "application.present declined app={app};stage={stage};error={error:?}"
    )
    .is_ok()
    {
        let _ = crate::log_write(line.as_str());
    }
}

/// Let the application answer the question that an agent has for this window, or
/// carry out the change that the person has approved. True when it has changed.
#[inline(never)]
fn answer(app: &mut impl WindowApplication, current: Identity) -> bool {
    // SAFETY: run's process-wide guard uniquely owns INQUIRY forever.
    let (question, change, answer) = unsafe { &mut *INQUIRY.0.get() };
    let own = |window, incarnation| (window, incarnation) == (current.window, current.incarnation);
    match questions::next(question) {
        None => return false,
        Some(true) => {}
        Some(false) => {
            if !questions::next_change(change) {
                return false;
            }
            let outcome = match change.act() {
                Some(act) if own(change.window, change.incarnation) => {
                    app.change(act, change.revision)
                }
                _ => questions::Outcome::Refused,
            };
            answer.revision = outcome as u64;
            (answer.length, answer.total) = (0, 0);
            let _ = questions::reply(change.id, answer);
            change.clear();
            return outcome == questions::Outcome::Done;
        }
    }
    // An unanswered question ends at its time limit.
    let own = own(question.window, question.incarnation);
    if let Some(text) = question.text().filter(|_| own) {
        let mut page = questions::Page::new(&mut answer.text, question.offset as usize);
        answer.revision = app.answer(text, &mut page);
        answer.length = page.written() as u32;
        answer.total = page.total().min(u32::MAX as usize) as u32;
        let _ = questions::reply(question.id, answer);
    }
    clear(&mut question.text);
    clear(&mut answer.text);
    false
}

/// Paste, copy or cut in a field of one line. True when the application changed.
#[inline(never)]
fn field(app: &mut impl WindowApplication, event: &osaiku_ui::input::Event) -> bool {
    // SAFETY: run's process-wide guard uniquely owns PASTE forever.
    let room = unsafe { &mut *PASTE.0.get() };
    let done = crate::clipboard::field(event.value, app.field(event.element), room);
    let changed = done
        .keys(*event)
        .fold(false, |changed, key| changed | app.event(&key));
    clear(room);
    changed
}

fn send(target: ProcessEndpoint, bytes: &[u8], handoff: bool, kind: u64, id: u64) {
    let report = crate::ipc::send_with_backpressure_report(
        || unsafe { crate::reply_slot::send_application_with_metadata(target, bytes, kind, id) },
        scheduler_yield,
        monotonic_ms,
    );
    if report.status == crate::reply_slot::CLOSED {
        return;
    }
    if report.status != SYSCALL_OK {
        for part in 0..2 {
            let mut line = osaiku_ui::text_model::Text::EMPTY;
            if report
                .diagnostic(&mut line, part, target.encode(), kind, id)
                .is_ok()
            {
                let _ = crate::log_write(line.as_str());
            }
        }
        process_exit(32);
    }
    let result = if handoff {
        yield_to(target)
    } else {
        scheduler_yield()
    };
    if result != SYSCALL_OK {
        process_exit(33);
    }
}

fn release(mapping: ProcessSessionMemoryReceipt, cursor: &mut u64) {
    let id = cursor.checked_add(1).unwrap_or_else(|| process_exit(51));
    let request =
        ProcessSessionMemoryRequest::release(id, &mapping).unwrap_or_else(|| process_exit(51));
    let mut receipt = ProcessSessionMemoryReceipt::EMPTY;
    // SAFETY: caller has consumed/retired the page. Control records are on stack.
    let result = unsafe { session_memory_transition(&request, &mut receipt) };
    if result != PROCESS_SESSION_MEMORY_STATUS_OK as isize
        || !receipt.matches_request(&request, mapping.owner_process_id)
        || receipt.decision != PROCESS_SESSION_MEMORY_DECISION_RELEASED
    {
        process_exit(51);
    }
    *cursor = id;
}

/// Build the window's state and move it into its page. The state may fill that
/// page, so this has a stack frame of its own: in `run_impl` the copies would
/// stay on the 16 KiB application stack below every call for good.
///
/// # Safety
/// As for `SessionPage::adopt`: a private, just-mapped page without aliases.
#[inline(never)]
unsafe fn open_state<A: WindowApplication>(
    window: WindowSession,
    context: &crate::launch::Context,
    request: &ProcessSessionMemoryRequest,
    mapping: &ProcessSessionMemoryReceipt,
    status: isize,
    owner_pid: u64,
) -> SessionPage<State<A>> {
    let value = State {
        window,
        language: crate::language::refresh(),
        app: A::launched(context),
        current: osaiku_ui::Action::EMPTY.target,
        previous: osaiku_ui::Action::EMPTY.target,
        dirty: false,
        model_changed: false,
        visible: true,
        next_observation: 0,
        tooltip: osaiku_ui::tooltip::State::EMPTY,
        tooltip_geometry: 0,
        menu_rest: osaiku_ui::menu::Rest::EMPTY,
    };
    // SAFETY: the caller's.
    unsafe { SessionPage::adopt(request, mapping, status, owner_pid, value) }
        .unwrap_or_else(|_| process_exit(50))
}

fn checkpoint<A: WindowApplication>(session: &mut Option<SessionPage<State<A>>>) {
    let epoch = shutdown_prepare_epoch().unwrap_or_else(|_| process_exit(56));
    if let Some(epoch) = epoch {
        let ready = session
            .as_mut()
            .is_none_or(|p| p.value_mut().app.prepare_shutdown());
        if shutdown_prepare_reply(epoch, ready) != SYSCALL_OK {
            process_exit(56);
        }
    }
}

fn clear(bytes: &mut [u8]) {
    for byte in bytes {
        unsafe { core::ptr::write_volatile(byte, 0) };
    }
}

fn resource_reason(reason: u8) -> Option<u8> {
    Some(match reason {
        PROCESS_SESSION_MEMORY_REASON_PROCESS_QUOTA => DOCUMENT_EDITOR_REASON_SESSION_PROCESS_QUOTA,
        PROCESS_SESSION_MEMORY_REASON_PROTECTED_RESERVE => {
            DOCUMENT_EDITOR_REASON_SESSION_PROTECTED_RESERVE
        }
        PROCESS_SESSION_MEMORY_REASON_TOTAL_EXHAUSTED => {
            DOCUMENT_EDITOR_REASON_SESSION_TOTAL_EXHAUSTED
        }
        PROCESS_SESSION_MEMORY_REASON_FRAGMENTED => DOCUMENT_EDITOR_REASON_SESSION_FRAGMENTED,
        PROCESS_SESSION_MEMORY_REASON_VIRTUAL_RANGE_EXHAUSTED => {
            DOCUMENT_EDITOR_REASON_SESSION_VIRTUAL_RANGE_EXHAUSTED
        }
        PROCESS_SESSION_MEMORY_REASON_MAPPING_FAILED => {
            DOCUMENT_EDITOR_REASON_SESSION_MAPPING_UNAVAILABLE
        }
        PROCESS_SESSION_MEMORY_REASON_TRANSITION_GENERATION_EXHAUSTED => {
            DOCUMENT_EDITOR_REASON_SESSION_TRANSITION_EXHAUSTED
        }
        _ => return None,
    })
}
