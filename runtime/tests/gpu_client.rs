use osaiku_driver_protocol::shared::{self, Request};
use osaiku_gpu_protocol::{
    buffer::{kind, Handle},
    channel::{op, status, Message, Vp9Probe},
    render::{Batch, Draw, Scope},
};
use osaiku_gpu_runtime::{channel, upload};
use osaiku_runtime::{
    gpu_client::{Client, Wait},
    gpu_painter::Command,
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
const OWNER: u64 = (2 << 32) | 1001;
const RENDERER: u64 = (3 << 32) | 1002;
#[derive(Default)]
struct State {
    next: u64,
    width: u32,
    height: u32,
    seq: u64,
    pages: BTreeMap<u64, u64>,
    data: BTreeMap<u64, Vec<u8>>,
    seals: Vec<u64>,
    handles: BTreeMap<u64, u64>,
    calls: Vec<(char, u64)>,
    draws: Vec<Draw>,
    payloads: Vec<Vec<u8>>,
    result: [u64; 4],
    lost: bool,
    frame_pressure: bool,
    frame_busy: bool,
    busy_once: Option<u32>,
    no_offer: bool,
    vp9: Vp9Probe,
    stream: bool,
    context_test: Option<(Vp9Probe, bool)>,
    pending_identity: bool,
    /// The system cannot start a renderer: the open session is withdrawn.
    refuse_renderer: bool,
    lose_discard: bool,
    lost_op: u32,
    max_live: usize,
    clock: u64,
    owner: u64,
    composition: Vec<osaiku_gpu_protocol::compositor::Command>,
}
fn owner(s: &State) -> u64 {
    if s.owner == 0 {
        OWNER
    } else {
        s.owner
    }
}
#[derive(Clone)]
struct Host(Rc<RefCell<State>>);
fn identity(s: &State) -> Message {
    let mut m = Message::new(op::IDENTITY);
    m.session = 11;
    m.generation = 12;
    m.status = status::IDLE;
    m.args[..6].copy_from_slice(&[owner(s), RENDERER, 9, 10, s.width as u64, s.height as u64]);
    m
}
fn renderer_identity(s: &State) -> Message {
    let mut reply = identity(s);
    if s.pending_identity {
        reply.status = status::PENDING;
        reply.args[1] = 0;
    }
    reply
}
impl channel::Transport for Host {
    fn exchange(&mut self, mut m: Message, bytes: &mut [u8]) -> Result<Message, isize> {
        m.request().unwrap();
        let mut s = self.0.borrow_mut();
        s.calls.push(('c', m.operation as u64));
        if s.busy_once == Some(m.operation) {
            s.busy_once = None;
            return Err(osaiku_gpu_protocol::channel::BUSY);
        }
        match m.operation {
            op::OFFER => {
                if !s.no_offer {
                    m.status = 1;
                    m.args[..4].copy_from_slice(&[9, 10, 1920, 1080]);
                }
            }
            op::VIDEO_PROBE => m.args[0] = s.vp9 as u64,
            op::VIDEO_STREAM => {
                m.args[0] = u64::from(s.seq != 0 && s.vp9 == Vp9Probe::Matched && s.stream);
            }
            op::OPEN => {
                s.width = m.args[0] as u32;
                s.height = m.args[1] as u32;
                s.seq = 1;
                return Ok(renderer_identity(&s));
            }
            op::IDENTITY if s.refuse_renderer => return Err(-12), // stale session
            op::IDENTITY => {
                let id = renderer_identity(&s);
                s.pending_identity = false;
                return Ok(id);
            }
            op::REGISTER => {
                assert!(s.seals.contains(&m.args[0]));
                s.next += 1;
                let id = s.next;
                s.handles.insert(id, m.args[0]);
                m.handle = Handle {
                    owner: owner(&s),
                    device: 9,
                    generation: 10,
                    serial: id,
                    kind: kind::BUFFER,
                    reserved: 0,
                };
            }
            op::RELEASE => {
                assert!(s.handles.remove(&m.handle.serial).is_some());
            }
            op::RESIZE => {
                s.width = m.args[0] as u32;
                s.height = m.args[1] as u32;
            }
            op::SUBMIT => {
                if bytes.starts_with(b"OSAGCB01") {
                    let b = osaiku_gpu_protocol::compositor::Batch::decode(
                        bytes,
                        Scope {
                            session: 11,
                            generation: 12,
                            sequence: s.seq,
                        },
                    )
                    .unwrap();
                    for n in 0..b.len() {
                        let c = b.command(n).unwrap();
                        if c.length != 0 {
                            let storage = s.handles[&c.asset.serial];
                            assert!(s.seals.contains(&storage));
                            let payload = s.data[&storage]
                                [c.offset as usize..(c.offset + c.length) as usize]
                                .to_vec();
                            s.payloads.push(payload);
                        }
                        s.result = if c.op == 16 {
                            core::array::from_fn(|n| c.args[0] * 4 + n as u64)
                        } else {
                            [0; 4]
                        };
                        s.composition.push(c);
                    }
                    if s.lost || s.composition.last().is_some_and(|c| c.op == s.lost_op) {
                        return Err(-5);
                    }
                    s.seq += 1;
                    m.status = status::QUEUED;
                    m.length = 0;
                    return Ok(m);
                }
                let b = Batch::decode(
                    bytes,
                    Scope {
                        session: 11,
                        generation: 12,
                        sequence: s.seq,
                    },
                )
                .unwrap();
                assert_eq!(b.viewport(), (s.width, s.height));
                for n in 0..b.len() {
                    let d = b.draw(n).unwrap().unwrap();
                    if d.length != 0 {
                        let storage = s.handles[&d.asset.serial];
                        assert!(s.seals.contains(&storage));
                        let source = &s.data[&storage];
                        let payload =
                            source[d.offset as usize..(d.offset + d.length) as usize].to_vec();
                        s.payloads.push(payload);
                    }
                    if d.operation == 1 {
                        // The renderer creates its first context on BEGIN, not OPEN.
                        if let Some((probe, stream)) = s.context_test.take() {
                            s.vp9 = probe;
                            s.stream = stream;
                        }
                    }
                    if d.operation == 7 && s.lose_discard {
                        return Err(-5);
                    }
                    s.result = if d.operation == 2 {
                        [
                            (1 << 63) | 1,
                            (1 << 63) | 2,
                            u64::from(s.width) * 4,
                            0x34325241,
                        ]
                    } else {
                        [0; 4]
                    };
                    s.draws.push(d);
                }
                if s.lost {
                    return Err(-5);
                }
                s.seq += 1;
                m.status = status::QUEUED;
                m.length = 0;
            }
            op::POLL => {
                if std::mem::take(&mut s.frame_busy) {
                    m.status = status::FAILED;
                    m.args[..4].copy_from_slice(&osaiku_gpu_protocol::channel::FRAME_BUSY);
                } else if std::mem::take(&mut s.frame_pressure) {
                    m.status = status::FAILED;
                    m.args[..4].copy_from_slice(&osaiku_gpu_protocol::channel::FRAME_NO_SPACE);
                } else {
                    m.status = status::DONE;
                    m.args[..4].copy_from_slice(&s.result);
                }
            }
            _ => panic!("unexpected operation {}", m.operation),
        }
        Ok(m)
    }
}
unsafe impl upload::Transport for Host {
    fn exchange(&mut self, mut m: Request) -> Result<Request, isize> {
        let mut s = self.0.borrow_mut();
        s.calls.push(('u', m.operation));
        match m.operation {
            shared::op::CREATE => {
                s.next += 1;
                m.handle = shared::Handle {
                    id: s.next,
                    generation: 1,
                };
                s.pages.insert(m.handle.id, m.pages);
                s.max_live = s.max_live.max(s.pages.len());
                let packs = osaiku_gpu_protocol::resources::painter_packs(s.width, s.height);
                assert!(s.pages.len() <= packs);
                assert!(s.pages.values().sum::<u64>() <= packs as u64 * shared::MAX_PAGES);
            }
            shared::op::MAP => {
                m.token = m.handle.id;
                m.address = shared::WINDOW_START;
            }
            shared::op::SEAL => {
                s.seals.push(m.handle.id);
                m.pages = s.pages[&m.handle.id];
                m.live = m.pages;
                m.token = 1;
            }
            shared::op::REVOKE => {
                assert!(!s.handles.values().any(|n| *n == m.handle.id));
                m.returned = s.pages.remove(&m.handle.id).unwrap();
                s.data.remove(&m.handle.id);
                s.seals.retain(|n| *n != m.handle.id);
            }
            _ => panic!("unexpected upload {}", m.operation),
        }
        Ok(m)
    }
    fn write(&mut self, address: u64, bytes: &[u8]) -> Result<(), isize> {
        assert_eq!(address, shared::WINDOW_START);
        let mut s = self.0.borrow_mut();
        let id = s.next;
        s.data.insert(id, bytes.to_vec());
        Ok(())
    }
}
impl Wait for Host {
    fn now_ms(&self) -> Result<u64, isize> {
        Ok(self.0.borrow().clock)
    }
    fn wait(&mut self) {
        self.0.borrow_mut().clock += 1;
    }
}
fn client() -> (Box<Client<Host, Host, Host>>, Rc<RefCell<State>>) {
    let s = Rc::new(RefCell::new(State::default()));
    let h = Host(s.clone());
    (Box::new(Client::new(h.clone(), h.clone(), h)), s)
}
fn begin(c: &mut Client<Host, Host, Host>, width: i32, height: i32) {
    unsafe {
        c.dispatch(&mut Command {
            op: 1,
            rect: [0, 0, width, height],
            ..Command::EMPTY
        })
    }
    .unwrap();
}
fn glyph(data: &[u8]) -> Command {
    Command {
        op: 4,
        rect: [0, 0, 8, 8],
        clip: [0, 0, 64, 64],
        params: [255, 12, 1, 0, 0, 0, 0, 0],
        data: data.as_ptr(),
        len: data.len(),
        ..Command::EMPTY
    }
}
fn draw(c: &mut Client<Host, Host, Host>, commands: &[Command]) -> Result<(), isize> {
    unsafe {
        c.dispatch(&mut Command {
            op: 9,
            data: commands.as_ptr().cast(),
            len: core::mem::size_of_val(commands),
            ..Command::EMPTY
        })
    }
}
#[test]
fn video_session_opens_without_a_gpu_frame_and_is_reused_by_the_first_draw() {
    let (mut client, state) = client();
    assert!(client.prepare_surface(0, 969).is_err());
    assert!(client.prepare_surface(1920, 4097).is_err());
    assert!(state.borrow().calls.is_empty());
    client.prepare_surface(1920, 969).unwrap();
    {
        let s = state.borrow();
        assert_eq!(
            s.calls,
            [('c', op::OPEN as u64), ('c', op::IDENTITY as u64)]
        );
        assert!(s.seals.is_empty() && s.draws.is_empty());
    }
    begin(&mut client, 1920, 969);
    let s = state.borrow();
    assert_eq!(
        s.calls
            .iter()
            .filter(|&&c| c == ('c', op::OPEN as u64))
            .count(),
        1
    );
    assert!(s.calls.contains(&('c', op::SUBMIT as u64)));
}

#[test]
fn vp9_cold_start_qualifies_without_publishing_or_reopening_the_window() {
    let (mut client, state) = client();
    state.borrow_mut().pending_identity = true;
    state.borrow_mut().context_test = Some((Vp9Probe::Matched, true));
    state.borrow_mut().busy_once = Some(op::SUBMIT);
    assert_eq!(client.prepare_vp9(1920, 969), Ok(true));
    {
        let s = state.borrow();
        assert_eq!(
            s.draws.iter().map(|d| d.operation).collect::<Vec<_>>(),
            [1, 7]
        );
        assert_eq!(s.seq, 3);
        assert!(s.clock >= 2);
        assert!(s.pages.is_empty() && s.seals.is_empty() && s.payloads.is_empty());
        assert_eq!(s.calls.last(), Some(&('c', op::VIDEO_STREAM as u64)));
    }
    assert_eq!(client.prepare_vp9(1920, 969), Ok(true));
    begin(&mut client, 1920, 969);
    // A decoder query must leave even an in-progress paint alone.
    assert_eq!(client.prepare_vp9(800, 600), Ok(true));
    let s = state.borrow();
    assert_eq!(
        s.calls
            .iter()
            .filter(|&&c| c == ('c', op::OPEN as u64))
            .count(),
        1
    );
    assert_eq!((s.width, s.height), (1920, 969));
    assert_eq!(
        s.draws.iter().map(|d| d.operation).collect::<Vec<_>>(),
        [1, 7, 1]
    );
}

#[test]
fn vp9_matched_probe_still_needs_a_client_binding_and_a_stream_offer() {
    let (mut client, state) = client();
    state.borrow_mut().vp9 = Vp9Probe::Matched;
    assert_eq!(client.prepare_vp9(740, 440), Ok(false));
    state.borrow_mut().stream = true;
    assert_eq!(client.prepare_vp9(740, 440), Ok(true));
    let s = state.borrow();
    assert!(s.draws.is_empty());
    assert_eq!(
        s.calls
            .iter()
            .filter(|&&c| c == ('c', op::OPEN as u64))
            .count(),
        1
    );
}

#[test]
fn vp9_does_not_open_for_invalid_windows_cpu_only_or_a_negative_probe() {
    let (mut client, state) = client();
    assert!(client.prepare_vp9(0, 440).is_err());
    assert!(client.prepare_vp9(740, 4097).is_err());
    assert!(state.borrow().calls.is_empty());
    state.borrow_mut().no_offer = true;
    assert_eq!(client.prepare_vp9(740, 440), Ok(false));
    state.borrow_mut().no_offer = false;
    state.borrow_mut().vp9 = Vp9Probe::Unconfirmed;
    assert_eq!(client.prepare_vp9(740, 440), Ok(false));
    assert!(!state.borrow().calls.contains(&('c', op::OPEN as u64)));
}

#[test]
fn vp9_missing_stream_does_not_restart_the_driver_or_discard_a_normal_paint() {
    for probe in [
        Vp9Probe::Unreported,
        Vp9Probe::Unconfirmed,
        Vp9Probe::Matched,
    ] {
        let (mut client, state) = client();
        state.borrow_mut().context_test = Some((probe, false));
        for _ in 0..266 {
            assert_eq!(client.prepare_vp9(740, 440), Ok(false));
        }
        begin(&mut client, 740, 440);
        assert_eq!(client.prepare_vp9(740, 440), Ok(false));
        let s = state.borrow();
        assert_eq!(
            s.draws.iter().map(|d| d.operation).collect::<Vec<_>>(),
            [1, 7, 1]
        );
    }
}

#[test]
fn vp9_allocation_pressure_leaves_the_painter_usable_without_double_discard() {
    let (mut client, state) = client();
    state.borrow_mut().frame_pressure = true;
    assert_eq!(
        client.prepare_vp9(740, 440),
        Err(osaiku_gpu_protocol::channel::NO_SPACE)
    );
    assert!(client.healthy());
    assert_eq!(client.prepare_vp9(740, 440), Ok(false));
    begin(&mut client, 740, 440);
    let s = state.borrow();
    assert_eq!(
        s.draws.iter().map(|d| d.operation).collect::<Vec<_>>(),
        [1, 1]
    );
}

#[test]
fn vp9_busy_setup_is_retryable_and_lost_cleanup_fails_closed() {
    let (mut client, state) = client();
    state.borrow_mut().busy_once = Some(op::OPEN);
    state.borrow_mut().context_test = Some((Vp9Probe::Matched, true));
    assert_eq!(
        client.prepare_vp9(800, 600),
        Err(osaiku_gpu_protocol::channel::BUSY)
    );
    assert!(client.healthy());
    state.borrow_mut().lose_discard = true;
    assert_eq!(client.prepare_vp9(800, 600), Err(-5));
    assert!(!client.healthy());
    let calls = state.borrow().calls.len();
    assert_eq!(client.prepare_vp9(800, 600), Err(-5));
    assert_eq!(state.borrow().calls.len(), calls);
}

#[test]
fn glyphs_share_one_sealed_pack_and_repeated_frames_reuse_exact_asset_identity() {
    let (mut c, s) = client();
    begin(&mut c, 64, 64);
    let data: Vec<_> = (0..32).map(|n| [n; 32]).collect();
    let commands: Vec<_> = data.iter().map(|b| glyph(b)).collect();
    draw(&mut c, &commands).unwrap();
    let first = s.borrow().draws[1..].to_vec();
    begin(&mut c, 64, 64);
    draw(&mut c, &commands).unwrap();
    let s = s.borrow();
    assert_eq!(
        s.calls
            .iter()
            .filter(|m| **m == ('u', shared::op::CREATE))
            .count(),
        1
    );
    assert_eq!(s.draws[34..], first);
    assert_eq!(s.max_live, 1);
}
#[test]
fn moving_strip_and_changes_between_sampled_pixels_reach_the_renderer() {
    let (mut client, state) = client();
    begin(&mut client, 128, 64);
    let mut pixels = vec![0u8; 128 * 64 * 4];
    let image = Command {
        op: 6,
        rect: [0, 0, 128, 64],
        clip: [0, 0, 128, 64],
        params: [255, 128, 64, 0, 0, 0, 0, 0],
        data: pixels.as_ptr(),
        len: pixels.len(),
        ..Command::EMPTY
    };
    for (index, value) in [(0, 0), (0, 1), (9, 2), (9, 3), (9, 3)] {
        pixels[index] = value;
        draw(&mut client, &[image]).unwrap();
        assert_eq!(state.borrow().payloads.last().unwrap(), &pixels);
    }
    let state = state.borrow();
    assert_eq!(
        state.draws.last().unwrap().asset,
        state.draws[state.draws.len() - 2].asset
    );
    assert_eq!(state.seals.len(), 4);
}
#[test]
fn large_image_tiles_preserve_every_row_without_enlarging_shared_quota() {
    let (mut c, s) = client();
    begin(&mut c, 1024, 512);
    let bytes: Vec<_> = (0..2 * 1024 * 1024).map(|n| (n / 4096) as u8).collect();
    let image = Command {
        op: 6,
        rect: [0, 0, 1024, 512],
        clip: [0, 0, 1024, 512],
        params: [255, 1024, 512, 0, 0, 0, 0, 0],
        data: bytes.as_ptr(),
        len: bytes.len(),
        ..Command::EMPTY
    };
    draw(&mut c, &[image]).unwrap();
    let s = s.borrow();
    assert_eq!(s.payloads.concat(), bytes);
    assert_eq!(s.draws[1].rect, [0, 0, 1024, 256]);
    assert_eq!(s.draws[2].rect, [0, 256, 1024, 256]);
    assert!(s.pages.values().all(|n| *n <= 256));
}

#[test]
fn painter_clips_large_browser_surfaces_before_upload_and_reuses_unchanged_strips() {
    use osaiku_runtime::gpu_painter::{GpuPainter, COMMAND_CAPACITY};
    use osaiku_ui::{image::Image, layout::Rect, paint::Painter};
    let (mut client, state) = client();
    let (width, height) = (1280u16, 1024u16);
    let bounds = Rect {
        x: 0,
        y: 0,
        width: u32::from(width),
        height: u32::from(height),
    };
    let clip = Rect {
        y: 126,
        height: 42,
        ..bounds
    };
    let first: Vec<_> = (0..usize::from(width) * usize::from(height))
        .map(|n| n as u32)
        .collect();
    let mut second = first.clone();
    second[usize::from(width) * 128] ^= 0x00ffffff;
    for pixels in [first, second] {
        let image = Box::leak(Box::new(Image {
            width,
            height,
            pixels: pixels.leak(),
        }));
        begin(&mut client, i32::from(width), i32::from(height));
        let mut commands = [Command::EMPTY; COMMAND_CAPACITY];
        let mut painter = GpuPainter::new(bounds, &mut commands, |c| {
            unsafe { client.dispatch(c) }.map_err(|_| 5u32)
        });
        painter.image(bounds, image, clip);
        painter.finish().unwrap();
    }
    let state = state.borrow();
    let images: Vec<_> = state.draws.iter().filter(|d| d.operation == 6).collect();
    assert_eq!(images.len(), 4);
    for (a, b) in images[..2].iter().zip(&images[2..]) {
        assert_eq!(a.rect, b.rect);
        assert_eq!(a.clip, b.clip);
        assert!(a.length <= 128 * 1024);
    }
    assert_eq!(images[0].clip, [0, 126, 1280, 24]);
    assert_eq!(images[1].clip, [0, 150, 1280, 18]);
    assert_ne!(images[0].asset, images[2].asset);
    assert_eq!(
        (images[1].asset, images[1].offset),
        (images[3].asset, images[3].offset)
    );
}
#[test]
fn letters_of_a_program_are_drawn_as_letters_in_as_many_batches_as_they_need() {
    use osaiku_runtime::gpu_painter::{GpuPainter, COMMAND_CAPACITY};
    use osaiku_ui::{layout::Rect, paint::Painter, text_area::LetterPicture};
    let (mut client, state) = client();
    let bounds = Rect {
        x: 0,
        y: 0,
        width: 640,
        height: 480,
    };
    begin(&mut client, 640, 480);
    let coverage = [[0x1fu8; 8 * 16 / 2], [0xf1; 8 * 16 / 2], [0x77; 8 * 16 / 2]];
    let letter = |n: usize| LetterPicture {
        left: 1,
        top: 2,
        width: 8,
        height: 16,
        coverage: &coverage[n % 3],
    };
    let mut commands = [Command::EMPTY; COMMAND_CAPACITY];
    // Room for two of them at a time.
    let mut room = [0; 2 * 64 + 63];
    let mut painter = GpuPainter::new(bounds, &mut commands, |c| {
        unsafe { client.dispatch(c) }.map_err(|_| 5u32)
    })
    .with_letters(&mut room);
    for n in 0..5 {
        painter.letter((n as i32 * 10, 20), &letter(n), 0xff112233, bounds);
    }
    // Nothing of these is seen.
    painter.letter((700, 20), &letter(0), 0xff112233, bounds);
    painter.letter(
        (10, 20),
        &letter(0),
        0xff112233,
        Rect { width: 5, ..bounds },
    );
    painter.finish().unwrap();
    {
        let state = state.borrow();
        let letters: Vec<_> = state.draws.iter().filter(|d| d.operation == 4).collect();
        // The first one clears the window.
        assert_eq!((state.draws.len(), letters.len()), (6, 5));
        let places: Vec<_> = letters.iter().map(|d| d.rect).collect();
        assert_eq!(places, [0, 10, 20, 30, 40].map(|x| [x + 1, 22, 8, 16]));
        // The coverage was still there when its batch went out.
        let asset = |n: usize| (letters[n].asset, letters[n].offset);
        assert!(asset(0) == asset(3) && asset(1) == asset(4) && asset(0) != asset(1));
    }

    // Without room for it a letter is still drawn.
    let mut painter = GpuPainter::new(bounds, &mut commands, |c| {
        unsafe { client.dispatch(c) }.map_err(|_| 5u32)
    });
    painter.letter((10, 20), &letter(2), 0xff112233, bounds);
    painter.finish().unwrap();
    let state = state.borrow();
    assert!(state.draws.len() > 6 && state.draws[6..].iter().all(|d| d.operation != 4));
}
#[test]
fn a_marked_picture_reaches_the_window_without_blending() {
    use osaiku_runtime::gpu_painter::{GpuPainter, COMMAND_CAPACITY};
    use osaiku_ui::{
        image::{marked, Image},
        layout::Rect,
        paint::Painter,
    };
    // Strips of 32 rows. Only the second has a pixel without the mark.
    let bounds = Rect {
        x: 0,
        y: 0,
        width: 1024,
        height: 96,
    };
    let mut pixels = vec![marked(0xff0f0f0f); 1024 * 96];
    pixels[1024 * 64 - 1] = 0xff0f0f0f;
    let image = Box::leak(Box::new(Image {
        width: 1024,
        height: 96,
        pixels: pixels.leak(),
    }));
    let (mut client, state) = client();
    begin(&mut client, 1024, 96);
    let mut commands = [Command::EMPTY; COMMAND_CAPACITY];
    let mut painter = GpuPainter::new(bounds, &mut commands, |c| {
        unsafe { client.dispatch(c) }.map_err(|_| 5u32)
    });
    painter.picture(bounds, image, bounds);
    painter.image(bounds, image, bounds);
    painter.finish().unwrap();
    let state = state.borrow();
    let exact: Vec<_> = state
        .draws
        .iter()
        .filter(|d| d.operation == 6)
        .map(|d| d.params[3])
        .collect();
    assert_eq!(exact, [1, 0, 1, 0, 0, 0]);
}
#[test]
fn bad_last_command_is_rejected_before_upload_or_first_draw() {
    let (mut c, s) = client();
    begin(&mut c, 64, 64);
    let data = [1; 32];
    let mut bad = glyph(&data);
    bad.params[2] = 7;
    let count = s.borrow().calls.len();
    assert!(draw(&mut c, &[glyph(&data), bad]).is_err());
    assert_eq!(s.borrow().calls.len(), count);
}
#[test]
fn discarded_frame_keeps_the_same_channel_for_the_next_begin() {
    let (mut client, state) = client();
    let mut command = Command {
        op: 1,
        rect: [0, 0, 1920, 969],
        ..Command::EMPTY
    };
    state.borrow_mut().frame_pressure = true;
    assert_eq!(
        unsafe { client.dispatch(&mut command) },
        Err(osaiku_gpu_protocol::channel::NO_SPACE)
    );
    assert!(client.healthy());
    begin(&mut client, 1920, 969);
    assert_eq!(state.borrow().seq, 3);
}
#[test]
fn static_maximized_page_reuses_every_sealed_strip() {
    use osaiku_runtime::gpu_painter::{GpuPainter, COMMAND_CAPACITY};
    use osaiku_ui::{image::Image, layout::Rect, paint::Painter};
    let (mut client, state) = client();
    let bounds = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 969,
    };
    let pixels = (0..1920 * 969).map(|p| p as u32).collect::<Vec<_>>().leak();
    let image = Box::leak(Box::new(Image {
        width: 1920,
        height: 969,
        pixels,
    }));
    let mut seals = 0;
    for frame in 0..2 {
        begin(&mut client, 1920, 969);
        let mut commands = [Command::EMPTY; COMMAND_CAPACITY];
        let mut painter = GpuPainter::new(bounds, &mut commands, |c| {
            unsafe { client.dispatch(c) }.map_err(|_| 5u32)
        });
        painter.image(bounds, image, bounds);
        painter.finish().unwrap();
        let state = state.borrow();
        if frame == 0 {
            seals = state.seals.len();
            assert!(seals > 4);
        }
        assert_eq!(state.seals.len(), seals);
        assert_eq!(
            state.draws.iter().filter(|d| d.operation == 6).count(),
            57 * (frame + 1)
        );
    }
}
#[test]
fn fifth_pack_retires_renderer_alias_before_releasing_shared_pages() {
    let (mut c, s) = client();
    begin(&mut c, 64, 64);
    for value in 0..6 {
        draw(&mut c, &[glyph(&[value; 32])]).unwrap();
    }
    let s = s.borrow();
    assert_eq!(s.max_live, 4);
    assert_eq!(
        s.calls
            .iter()
            .filter(|m| **m == ('u', shared::op::REVOKE))
            .count(),
        2
    );
    for (n, m) in s.calls.iter().enumerate() {
        if *m == ('u', shared::op::REVOKE) {
            assert_eq!(s.calls[n - 1], ('c', op::RELEASE as u64));
        }
    }
}
#[test]
fn lost_submit_keeps_all_pins_and_prevents_replay() {
    let (mut c, s) = client();
    begin(&mut c, 64, 64);
    s.borrow_mut().lost = true;
    assert!(draw(&mut c, &[glyph(&[3; 32])]).is_err());
    let calls = s.borrow().calls.len();
    assert!(draw(&mut c, &[glyph(&[3; 32])]).is_err());
    let s = s.borrow();
    assert_eq!(s.calls.len(), calls);
    assert_eq!(s.pages.len(), 1);
    assert!(!s.calls.iter().any(|m| *m == ('u', shared::op::REVOKE)));
}
#[test]
fn compositor_uploads_large_texture_in_bounded_sealed_tiles_then_releases_every_alias() {
    use osaiku_runtime::gpu_compositor::Command as C;
    let (mut c, s) = client();
    s.borrow_mut().owner = (2 << 32) | 8;
    unsafe {
        c.compose(&mut C {
            op: 1,
            width: 1920,
            height: 1080,
            ..C::EMPTY
        })
    }
    .unwrap();
    let bytes: Vec<_> = (0..1920 * 1080 * 4).map(|n| (n / 7680) as u8).collect();
    let mut upload = C {
        op: 2,
        width: 1920,
        height: 1080,
        data: bytes.as_ptr(),
        len: bytes.len(),
        ..C::EMPTY
    };
    unsafe { c.compose(&mut upload) }.unwrap();
    assert_eq!(upload.result[..3], [8_294_400, 8, 10]);
    let s = s.borrow();
    assert_eq!(s.payloads.concat(), bytes);
    assert_eq!(s.max_live, 1);
    assert!(s.pages.is_empty());
    assert!(s.handles.is_empty());
    assert_eq!(s.composition[1].op, 20);
    assert_eq!(s.composition.last().unwrap().op, 22);
    assert!(s
        .composition
        .iter()
        .filter(|c| c.op == 21)
        .all(|c| c.length <= 1024 * 1024));
}
#[test]
fn compositor_partial_upload_crops_exact_source_rows_and_statistics_use_value_replies() {
    use osaiku_runtime::gpu_compositor::Command as C;
    let (mut c, s) = client();
    s.borrow_mut().owner = (2 << 32) | 8;
    unsafe {
        c.compose(&mut C {
            op: 1,
            width: 64,
            height: 64,
            ..C::EMPTY
        })
    }
    .unwrap();
    let bytes: Vec<_> = (0..64 * 64 * 4).map(|n| n as u8).collect();
    let mut upload = C {
        op: 5,
        width: 64,
        height: 64,
        rect: [3, 4, 8, 9],
        data: bytes.as_ptr(),
        len: bytes.len(),
        ..C::EMPTY
    };
    unsafe { c.compose(&mut upload) }.unwrap();
    assert_eq!(upload.result[..3], [288, 1, 1]);
    let expected: Vec<_> = (4..13)
        .flat_map(|y| bytes[(y * 64 + 3) * 4..(y * 64 + 11) * 4].iter().copied())
        .collect();
    assert_eq!(s.borrow().payloads.concat(), expected);
    let mut out = [u64::MAX; 24];
    unsafe {
        c.compose(&mut C {
            op: 16,
            data: out.as_mut_ptr().cast(),
            len: 192,
            ..C::EMPTY
        })
    }
    .unwrap();
    assert_eq!(out, core::array::from_fn(|n| n as u64));
}
#[test]
fn ordinary_painter_client_cannot_submit_display_commands() {
    use osaiku_runtime::gpu_compositor::Command as C;
    let (mut c, s) = client();
    assert!(unsafe {
        c.compose(&mut C {
            op: 1,
            width: 64,
            height: 64,
            ..C::EMPTY
        })
    }
    .is_err());
    assert!(s.borrow().composition.is_empty());
}
#[test]
fn retained_background_damage_sends_one_packed_tile_and_checks_its_bounds() {
    use osaiku_runtime::gpu_compositor::Command as C;
    // A desktop can be smaller than the display, and never larger.
    for (width, height, invalid) in [
        (640, 480, false),
        (640, 480, true),
        (600, 450, false),
        (641, 480, true),
    ] {
        let (mut c, s) = client();
        s.borrow_mut().owner = (2 << 32) | 8;
        unsafe {
            c.compose(&mut C {
                op: 1,
                width: 640,
                height: 480,
                ..C::EMPTY
            })
        }
        .unwrap();
        let bytes = vec![37; 72 * 24 * 4];
        let mut tile = C {
            op: 24,
            slot: 9,
            width,
            height,
            rect: [if invalid { 639 } else { 100 }, 420, 72, 24],
            data: bytes.as_ptr(),
            len: bytes.len(),
            ..C::EMPTY
        };
        let result = unsafe { c.compose(&mut tile) };
        if invalid {
            assert!(result.is_err());
            assert!(s.borrow().payloads.is_empty());
        } else {
            result.unwrap();
            assert_eq!(tile.result[..3], [6912, 1, 1]);
            let s = s.borrow();
            assert_eq!(s.payloads, [bytes]);
            assert_eq!(s.composition.last().unwrap().rect, [100, 420, 72, 24]);
            assert!(s.handles.is_empty());
            assert!(s.pages.is_empty());
        }
    }
}

#[test]
fn uncertain_compositor_tile_keeps_aliases_and_reports_partial_progress() {
    use osaiku_runtime::gpu_compositor::Command as C;
    let (mut c, s) = client();
    s.borrow_mut().owner = (2 << 32) | 8;
    unsafe {
        c.compose(&mut C {
            op: 1,
            width: 1024,
            height: 512,
            ..C::EMPTY
        })
    }
    .unwrap();
    s.borrow_mut().lost_op = 21;
    let bytes = vec![7; 1024 * 512 * 4];
    let mut upload = C {
        op: 2,
        width: 1024,
        height: 512,
        data: bytes.as_ptr(),
        len: bytes.len(),
        ..C::EMPTY
    };
    assert!(unsafe { c.compose(&mut upload) }.is_err());
    assert_eq!(upload.result[..3], [1024 * 1024, 1, 2]);
    assert_eq!(s.borrow().pages.len(), 1);
    assert_eq!(s.borrow().handles.len(), 1);
    let before = s.borrow().calls.len();
    assert!(unsafe {
        c.compose(&mut C {
            op: 2,
            width: 1024,
            height: 512,
            data: bytes.as_ptr(),
            len: bytes.len(),
            ..C::EMPTY
        })
    }
    .is_err());
    assert_eq!(
        s.borrow().calls.len(),
        before,
        "uncertain upload cannot be replayed"
    );
}

#[test]
fn retained_full_hd_window_uses_one_job_and_no_tile_allocations() {
    use osaiku_runtime::{gpu_compositor::Command as C, window_buffer::TAG};
    let (mut c, s) = client();
    s.borrow_mut().owner = (2 << 32) | 8;
    unsafe {
        c.compose(&mut C {
            op: 1,
            width: 1920,
            height: 1080,
            ..C::EMPTY
        })
    }
    .unwrap();
    let id = TAG | 42;
    let bytes = vec![31; 1920 * 1080 * 4];
    {
        let mut s = s.borrow_mut();
        s.seals.push(id);
        s.data.insert(id, bytes.clone());
    }
    for (generation, rect, new) in [(1, [0, 0, 1920, 1080], 1), (2, [9, 16, 75, 40], 0)] {
        let mut command = C {
            op: 23,
            width: 1920,
            height: 1080,
            rect,
            args: [id, generation, new, bytes.len() as u64],
            ..C::EMPTY
        };
        unsafe { c.compose(&mut command) }.unwrap();
        assert_eq!(command.result[..3], [0, 0, 1]);
    }
    let s = s.borrow();
    assert_eq!(s.composition.iter().filter(|c| c.op == 23).count(), 2);
    assert!(
        s.calls.iter().all(|(kind, _)| *kind != 'u'),
        "no CREATE/MAP/SEAL/REVOKE tile traffic"
    );
    assert!(s.handles.is_empty());
    assert_eq!(s.payloads, [bytes.clone(), bytes]);
    assert_eq!(s.composition[2].rect, [9, 16, 75, 40]);
}

#[test]
fn refused_shared_window_releases_its_lease_and_allows_a_fresh_upload() {
    use osaiku_runtime::{gpu_compositor::Command as C, window_buffer::TAG};
    let (mut client, state) = client();
    state.borrow_mut().owner = (2 << 32) | 8;
    unsafe {
        client.compose(&mut C {
            op: 1,
            width: 64,
            height: 64,
            ..C::EMPTY
        })
    }
    .unwrap();
    let id = TAG | 43;
    state.borrow_mut().seals.push(id);
    state.borrow_mut().data.insert(id, vec![0; 16384]);
    let command = C {
        op: 23,
        width: 64,
        height: 64,
        rect: [0, 0, 64, 64],
        args: [id, 1, 1, 16384],
        ..C::EMPTY
    };
    state.borrow_mut().frame_pressure = true;
    assert_eq!(
        unsafe { client.compose(&mut command.clone()) },
        Err(osaiku_gpu_protocol::channel::NO_SPACE)
    );
    assert!(client.healthy() && state.borrow().handles.is_empty());
    assert_eq!(unsafe { client.compose(&mut command.clone()) }, Ok(()));
    assert!(state.borrow().handles.is_empty());
}
#[test]
fn lost_shared_upload_keeps_its_reader_lease_and_cannot_replay() {
    use osaiku_runtime::{gpu_compositor::Command as C, window_buffer::TAG};
    let (mut c, s) = client();
    s.borrow_mut().owner = (2 << 32) | 8;
    unsafe {
        c.compose(&mut C {
            op: 1,
            width: 64,
            height: 64,
            ..C::EMPTY
        })
    }
    .unwrap();
    let id = TAG | 43;
    {
        let mut s = s.borrow_mut();
        s.seals.push(id);
        s.data.insert(id, vec![0; 16384]);
        s.lost_op = 23;
    }
    let mut command = C {
        op: 23,
        width: 64,
        height: 64,
        rect: [0, 0, 64, 64],
        args: [id, 1, 1, 16384],
        ..C::EMPTY
    };
    assert!(unsafe { c.compose(&mut command) }.is_err());
    assert_eq!(s.borrow().handles.len(), 1);
    let before = s.borrow().calls.len();
    assert!(unsafe { c.compose(&mut command) }.is_err());
    assert_eq!(before, s.borrow().calls.len());
}

#[test]
fn shared_window_wire_rejects_partial_creation_and_invalid_extents() {
    use osaiku_gpu_protocol::{
        buffer::{kind, Handle},
        compositor::{self, Command},
        render::Scope,
    };
    let base = Command {
        op: 23,
        slot: 0,
        width: 1920,
        height: 1080,
        rect: [0, 0, 1920, 1080],
        args: [2, 1, 0, 0],
        asset: Handle {
            owner: (2 << 32) | 8,
            device: 1,
            generation: 1,
            serial: 1,
            kind: kind::BUFFER,
            reserved: 0,
        },
        length: 1920 * 1080 * 4,
        ..Command::EMPTY
    };
    assert!(base.validate((1920, 1080)).is_ok());
    assert!(Command {
        args: [2, 0, 0, 0],
        rect: [4, 8, 32, 16],
        ..base
    }
    .validate((1920, 1080))
    .is_ok());
    for invalid in [
        Command {
            rect: [4, 8, 32, 16],
            ..base
        }, // A new texture needs all initial pixels.
        Command {
            offset: 4096,
            ..base
        },
        Command {
            length: base.length - 4,
            ..base
        },
        Command {
            width: 4160,
            height: 4160,
            length: 4160 * 4160 * 4,
            rect: [0, 0, 4160, 4160],
            ..base
        },
        Command { slot: 8, ..base },
        Command {
            args: [2, 0, 0, 0],
            rect: [1919, 0, 2, 1],
            ..base
        },
        Command {
            args: [2, 0, 0, 1],
            ..base
        },
    ] {
        assert!(invalid.validate((1920, 1080)).is_err());
    }
    let mut wire = [0; 1024];
    assert!(compositor::encode(
        Scope {
            session: 1,
            generation: 1,
            sequence: 1
        },
        (1920, 1080),
        &[base, base],
        &mut wire
    )
    .is_err());
}

#[test]
fn busy_open_register_and_poll_preserve_the_channel_and_release_unregistered_packs() {
    let (mut client, state) = client();
    state.borrow_mut().busy_once = Some(op::OPEN);
    let mut start = Command {
        op: 1,
        rect: [0, 0, 64, 64],
        ..Command::EMPTY
    };
    assert_eq!(
        unsafe { client.dispatch(&mut start) },
        Err(osaiku_gpu_protocol::channel::BUSY)
    );
    state.borrow_mut().busy_once = Some(op::POLL);
    begin(&mut client, 64, 64);
    state.borrow_mut().busy_once = Some(op::REGISTER);
    assert_eq!(
        draw(&mut client, &[glyph(&[42; 32])]),
        Err(osaiku_gpu_protocol::channel::BUSY)
    );
    assert!(client.healthy());
    assert!(state.borrow().handles.is_empty());
    assert!(state.borrow().pages.is_empty());
    draw(&mut client, &[glyph(&[42; 32])]).unwrap();
}

#[test]
fn a_refused_renderer_is_asked_for_again_after_a_pause() {
    let (mut client, state) = client();
    let opens = |state: &Rc<RefCell<State>>| {
        let calls = &state.borrow().calls;
        calls
            .iter()
            .filter(|c| **c == ('c', op::OPEN as u64))
            .count()
    };
    let start = || Command {
        op: 1,
        rect: [0, 0, 64, 64],
        ..Command::EMPTY
    };
    state.borrow_mut().vp9 = Vp9Probe::Matched;
    state.borrow_mut().stream = true;
    state.borrow_mut().pending_identity = true;
    state.borrow_mut().refuse_renderer = true;
    // Both users of the client, the painter and a decoder, may meet it.
    assert_eq!(unsafe { client.dispatch(&mut start()) }, Err(-12));
    assert!(client.healthy());
    assert_eq!(opens(&state), 1);
    // The system is not asked again for every frame.
    for _ in 0..100 {
        assert_eq!(unsafe { client.dispatch(&mut start()) }, Err(-5));
        assert_eq!(client.prepare_vp9(64, 64), Err(-5));
        state.borrow_mut().clock += 49;
    }
    assert_eq!(opens(&state), 1);
    // The pause doubles with every refusal, up to a minute.
    let mut asked = 1;
    for pause in [5_000, 10_000, 20_000, 40_000, 60_000, 60_000] {
        state.borrow_mut().clock += pause;
        state.borrow_mut().pending_identity = true;
        assert_eq!(client.prepare_vp9(64, 64), Err(-12));
        asked += 1;
        assert_eq!(opens(&state), asked);
        state.borrow_mut().clock += (pause * 2).min(60_000) - 1;
        assert_eq!(unsafe { client.dispatch(&mut start()) }, Err(-5));
        assert_eq!(opens(&state), asked);
        state.borrow_mut().clock -= (pause * 2).min(60_000) - 1;
    }
    // Memory is free again. The processor draws while the renderer starts:
    // no call waits for it.
    state.borrow_mut().clock += 60_000;
    state.borrow_mut().refuse_renderer = false;
    let before = state.borrow().clock;
    for _ in 0..3 {
        state.borrow_mut().pending_identity = true;
        assert_eq!(unsafe { client.dispatch(&mut start()) }, Err(-5));
        assert!(client.healthy());
    }
    assert_eq!(state.borrow().clock, before);
    assert_eq!(opens(&state), asked + 1);
    state.borrow_mut().pending_identity = false;
    begin(&mut client, 64, 64);
    assert_eq!(opens(&state), asked + 1);
    assert_eq!(client.prepare_vp9(64, 64), Ok(true));
    draw(&mut client, &[glyph(&[42; 32])]).unwrap();
}

#[test]
fn a_renderer_lost_after_it_worked_is_not_replaced() {
    let (mut client, state) = client();
    begin(&mut client, 64, 64);
    state.borrow_mut().refuse_renderer = true;
    let mut start = Command {
        op: 1,
        rect: [0, 0, 64, 64],
        ..Command::EMPTY
    };
    assert_eq!(unsafe { client.dispatch(&mut start) }, Err(-12));
    assert!(!client.healthy());
    state.borrow_mut().clock += 60_000;
    assert_eq!(unsafe { client.dispatch(&mut start) }, Err(-5));
}

#[test]
fn a_discarded_busy_job_advances_the_sequence_once() {
    let (mut client, state) = client();
    state.borrow_mut().frame_busy = true;
    let mut start = Command {
        op: 1,
        rect: [0, 0, 64, 64],
        ..Command::EMPTY
    };
    assert_eq!(
        unsafe { client.dispatch(&mut start) },
        Err(osaiku_gpu_protocol::channel::FRAME_DEFERRED)
    );
    assert!(client.healthy());
    begin(&mut client, 64, 64);
    assert_eq!(state.borrow().seq, 3);
}

#[test]
fn leased_video_draw_carries_no_pixels_and_validates_geometry() {
    let (mut client, state) = client();
    begin(&mut client, 64, 48);
    let movie = Command {
        op: 11,
        rect: [-4, 2, 60, 35],
        clip: [0, 2, 56, 35],
        params: [255, 7, 1, 0, 0, 0, 0, 0],
        ..Command::EMPTY
    };
    draw(&mut client, &[movie]).unwrap();
    let seen = state.borrow();
    let item = seen.draws.last().unwrap();
    assert_eq!(item.operation, 11);
    assert_eq!(item.params[1..3], [7, 1]);
    assert_eq!(item.asset, osaiku_gpu_protocol::render::NO_ASSET);
    assert!(seen.payloads.is_empty());
    assert!(seen.handles.is_empty());
    drop(seen);
    let mut invalid = movie;
    invalid.params[1] = 0;
    assert!(draw(&mut client, &[invalid]).is_err());
}

#[test]
fn frame_pixels_are_submitted_before_the_callers_buffer_can_change() {
    use osaiku_runtime::gpu_painter::{GpuPainter, COMMAND_CAPACITY};
    use osaiku_ui::{image::FrameImage, layout::Rect, paint::Painter};
    let bounds = Rect {
        x: 0,
        y: 0,
        width: 2,
        height: 1,
    };
    let mut commands = [Command::EMPTY; COMMAND_CAPACITY];
    let submitted = core::cell::Cell::new(0);
    let mut painter = GpuPainter::new(bounds, &mut commands, |batch| {
        assert_eq!(batch.op, 9);
        submitted.set(submitted.get() + 1);
        Ok(())
    });
    let pixels = [0xff123456, 0xffabcdef];
    painter.frame_image(
        bounds,
        &FrameImage {
            width: 2,
            height: 1,
            pixels: &pixels,
        },
        bounds,
        true,
    );
    assert_eq!(submitted.get(), 1);
    painter.finish().unwrap();
    assert_eq!(submitted.get(), 1);
}
