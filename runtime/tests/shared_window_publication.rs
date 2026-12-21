//! Execute the native publication algorithm with a receipt/lease provider.
//! Page permissions themselves are covered by the kernel window-memory tests.
pub use osaiku_runtime::{abi, gpu_timing};
use osaiku_runtime::{abi::*, hosted::RasterError};
mod surface {
    pub use osaiku_runtime::surface::*;
    #[path = "../../src/surface/dirty.rs"]
    pub mod dirty;
    pub(crate) use dirty::DirtyTracker;
}
use surface::*;
#[path = "../src/hosted/shared.rs"]
mod shared;

mod window_buffer {
    pub use osaiku_runtime::window_buffer::Handle;
    use std::{
        cell::RefCell,
        collections::{BTreeMap, BTreeSet},
    };
    #[derive(Default)]
    pub struct State {
        pub next: u64,
        pub pinned: BTreeSet<u64>,
        pub released: Vec<u64>,
        pub sealed: BTreeMap<u64, Vec<u8>>,
        /// The memory of the window ends here, if it is not zero.
        pub most: u64,
    }
    thread_local! {pub static STATE: RefCell<State> = RefCell::new(State::default());}
    pub struct Buffer {
        id: u64,
        generation: u64,
        data: Vec<u8>,
        writing: bool,
    }
    impl Buffer {
        pub fn create(bytes: usize) -> Result<Self, isize> {
            let id = STATE.with(|s| {
                let mut s = s.borrow_mut();
                if s.most != 0 && s.next == s.most {
                    return Err(-10isize);
                }
                s.next += 1;
                Ok(s.next)
            })?;
            Ok(Self {
                id,
                generation: 0,
                data: vec![0; bytes],
                writing: true,
            })
        }
        pub fn len(&self) -> usize {
            self.data.len()
        }
        pub fn write(&mut self) -> Result<(), isize> {
            if STATE.with(|s| s.borrow().pinned.contains(&self.id)) {
                return Err(-13);
            }
            self.writing = true;
            Ok(())
        }
        pub fn bytes_mut(&mut self) -> &mut [u8] {
            assert!(self.writing);
            &mut self.data
        }
        pub fn seal(&mut self) -> Result<Handle, isize> {
            assert!(self.writing);
            self.writing = false;
            self.generation += 1;
            STATE.with(|s| s.borrow_mut().sealed.insert(self.id, self.data.clone()));
            Ok(Handle {
                id: self.id,
                generation: self.generation,
            })
        }
        pub fn release(self) -> Result<(), Self> {
            STATE.with(|s| s.borrow_mut().released.push(self.id));
            Ok(())
        }
    }
}

fn offer(revision: u64, width: u32) -> FrameOffer {
    FrameOffer {
        geometry: GeometryOffer {
            version: VERSION,
            theme: 0,
            target: Target {
                owner: (1 << 32) | 8,
                window: 1,
                incarnation: 1,
                epoch: 1,
            },
            resize_generation: width as u64,
            window_width: width,
            window_height: 130,
            content: Rect {
                x: 0,
                y: 1,
                width,
                height: 129,
            },
            frame_layout_hash: 1,
        },
        request: RenderRequest {
            request_id: revision,
            request_hash: 2,
            arm_generation: 3,
            revision,
        },
    }
}

fn publish(
    pool: &mut shared::Pool,
    tracker: &mut DirtyTracker,
    revision: u64,
    width: u32,
    exchange: &mut impl FnMut(&Request, &mut [u8], &mut Receipt) -> isize,
) -> Result<Handle, RasterError> {
    use osaiku_ui::{
        layout::{Layout, Workspace},
        paint::Scene,
    };
    let doc = osaiku_ui::compiler::compile(
        "<main id=\"root\"><button id=\"go\" action=\"go\">Test</button></main>",
        "",
    )
    .unwrap();
    let mut wire = vec![0; osaiku_ui::MAX_WIRE];
    let len = doc.encode(&mut wire).unwrap();
    let mut layout = Layout::EMPTY;
    let mut workspace = Workspace::EMPTY;
    let scene = Scene::prepare_in(&doc, width, 129, &mut layout, &mut workspace).unwrap();
    let mut metadata = Publication::EMPTY;
    shared::publish(
        pool,
        &scene,
        offer(revision, width),
        &wire[..len],
        None,
        &mut metadata,
        tracker,
        exchange,
        &mut || Ok(()),
    )
}

#[test]
fn disjoint_image_edits_repair_both_buffers_and_survive_a_stale_gpu_base() {
    use osaiku_ui::{
        image::{Image, ImageSet},
        layout::Layout,
        paint::Scene,
        raster,
    };
    window_buffer::STATE.with(|s| *s.borrow_mut() = Default::default());
    let mut pool = shared::Pool::new();
    let mut tracker = DirtyTracker::new();
    let doc = osaiku_ui::compiler::compile_unstyled(
        r#"<main id="root"><ui-icon id="page" src="page"></ui-icon></main>"#,
        "main { padding: 0px; } #page { width: 64px; height: 129px; padding: 0px; }",
    )
    .unwrap();
    let mut wire = vec![0; osaiku_ui::MAX_WIRE];
    let len = doc.encode(&mut wire).unwrap();
    let mut pixels = vec![0xff302010; 64 * 129];
    let mut front = None;
    for (i, (x, y)) in [(0, 0), (12, 6), (19, 95), (51, 42), (10, 124), (2, 1)]
        .into_iter()
        .enumerate()
    {
        let revision = i as u64 + 1;
        pixels[(64 * y + x) as usize] = 0xffaabb00 + i as u32;
        let images = Box::leak(Box::new([Image {
            width: 64,
            height: 129,
            pixels: Box::leak(pixels.clone().into_boxed_slice()),
        }]));
        let sets = Box::leak(Box::new([ImageSet {
            name: "page",
            images,
        }]));
        let mut layout = Layout::EMPTY;
        let scene = Scene::prepare(&doc, 64, 129, &mut layout)
            .unwrap()
            .with_images(sets);
        let mut expected = vec![0; 64 * 129 * 4];
        raster::rows(&scene, 0, &mut expected).unwrap();
        let at = (y * 64 + x) as usize * 4;
        assert_eq!(
            &expected[at..at + 4],
            &(0xffaabb00 + i as u32).to_le_bytes()
        );
        let pixel = Rect {
            x,
            y,
            width: 1,
            height: 1,
        };
        let full = Rect {
            x: 0,
            y: 0,
            width: 64,
            height: 129,
        };
        let mut stale = revision == 4;
        let mut candidate = 0;
        let mut metadata = Publication::EMPTY;
        shared::publish(
            &mut pool,
            &scene,
            offer(revision, 64),
            &wire[..len],
            Some(pixel),
            &mut metadata,
            &mut tracker,
            &mut |req, data, receipt| {
                if req.operation == BEGIN_SHARED {
                    let shared = unsafe { data.as_ptr().cast::<SharedOffer>().read_unaligned() };
                    candidate = shared.buffer.id;
                    if stale {
                        stale = false;
                        assert_ne!(shared.base, Handle::default());
                        return SYSCALL_ERR_STALE_ENDPOINT;
                    }
                    if revision == 4 {
                        assert_eq!(shared.base, Handle::default());
                    }
                } else {
                    assert_eq!(req.operation, SEAL);
                    let meta = unsafe { &*data.as_ptr().cast::<Publication>() };
                    assert_eq!(meta.damage_count, 1);
                    assert_eq!(
                        meta.damage[0],
                        if revision == 1 || revision == 4 {
                            full
                        } else {
                            Rect {
                                x: 0,
                                width: 64,
                                ..pixel
                            }
                        }
                    );
                    window_buffer::STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        assert_eq!(s.sealed[&candidate], expected);
                        assert!(s.pinned.insert(candidate));
                        if let Some(old) = front.replace(candidate) {
                            assert!(s.pinned.remove(&old));
                        }
                    });
                }
                accept(req, receipt);
                SYSCALL_OK
            },
            &mut || Ok(()),
        )
        .unwrap();
    }
}

fn accept(req: &Request, receipt: &mut Receipt) {
    receipt.handle = req.handle;
    if req.operation == BEGIN_SHARED {
        receipt.handle.serial = req.handle.revision + 100;
    }
    receipt.epoch = req.handle.target.epoch;
}

#[test]
fn alternating_shared_buffers_reuse_pixels_and_resize_retires_old_sizes() {
    window_buffer::STATE.with(|s| *s.borrow_mut() = Default::default());
    let mut pool = shared::Pool::new();
    let mut tracker = DirtyTracker::new();
    let mut ids = Vec::new();
    let mut displayed = None;
    let mut candidate = 0;
    let mut exchange = |req: &Request, data: &mut [u8], receipt: &mut Receipt| {
        match req.operation {
            BEGIN_SHARED => {
                let shared = unsafe { data.as_ptr().cast::<SharedOffer>().read_unaligned() };
                candidate = shared.buffer.id;
                ids.push((candidate, shared.buffer.generation));
                if req.handle.revision == 1 || req.handle.revision == 4 {
                    assert_eq!(shared.base, Handle::default());
                } else {
                    assert_eq!(shared.base.revision, req.handle.revision - 1);
                }
                window_buffer::STATE.with(|s| {
                    s.borrow_mut().pinned.insert(candidate);
                });
            }
            SEAL => {
                let metadata = unsafe { &*data.as_ptr().cast::<Publication>() };
                metadata.validate().unwrap();
                if req.handle.revision == 2 || req.handle.revision == 3 {
                    assert_eq!(metadata.damage_count, 0);
                } else {
                    assert_eq!(metadata.damage_count, 1);
                    assert_eq!(metadata.damage[0].height, 129);
                }
                window_buffer::STATE.with(|s| {
                    if let Some(old) = displayed.replace(candidate) {
                        s.borrow_mut().pinned.remove(&old);
                    }
                });
            }
            _ => panic!("unexpected pixel-copy operation {}", req.operation),
        }
        accept(req, receipt);
        SYSCALL_OK
    };
    for revision in 1..=3 {
        publish(&mut pool, &mut tracker, revision, 64, &mut exchange).unwrap();
    }
    publish(&mut pool, &mut tracker, 4, 80, &mut exchange).unwrap();
    assert_eq!(ids, [(1, 1), (2, 1), (1, 2), (3, 1)]);
    window_buffer::STATE.with(|s| {
        let s = s.borrow();
        assert_eq!(s.next, 3);
        assert_eq!(s.released, [1, 2]);
    });
}

#[test]
fn a_moving_window_draws_into_a_third_buffer_and_then_waits_for_one() {
    for (most, frames) in [(0, 3), (3, 3), (2, 2)] {
        window_buffer::STATE.with(|s| {
            *s.borrow_mut() = window_buffer::State {
                most,
                ..Default::default()
            }
        });
        let mut pool = shared::Pool::new();
        let mut tracker = DirtyTracker::new();
        let mut bases = Vec::new();
        let mut asked = 0;
        // Nothing is released: one frame is on screen, and others follow it.
        let mut exchange = |req: &Request, data: &mut [u8], receipt: &mut Receipt| {
            asked += 1;
            if req.operation == BEGIN_SHARED {
                let shared = unsafe { data.as_ptr().cast::<SharedOffer>().read_unaligned() };
                bases.push(shared.base.revision);
                window_buffer::STATE.with(|s| s.borrow_mut().pinned.insert(shared.buffer.id));
            }
            accept(req, receipt);
            SYSCALL_OK
        };
        for revision in 1..=frames {
            publish(&mut pool, &mut tracker, revision, 64, &mut exchange).unwrap();
        }
        // No failure, and the host hears nothing of it.
        for _ in 0..3 {
            let next = publish(&mut pool, &mut tracker, frames + 1, 64, &mut exchange);
            assert_eq!(next, Err(RasterError::Deferred));
        }
        // The first frame has left the screen. Its buffer is complete again,
        // although it has missed every frame since.
        window_buffer::STATE.with(|s| s.borrow_mut().pinned.remove(&1));
        publish(&mut pool, &mut tracker, frames + 1, 64, &mut exchange).unwrap();
        assert_eq!(asked, 2 * (frames + 1));
        // A frame that was put off still follows the last one.
        assert_eq!(bases, (0..=frames).collect::<Vec<_>>());
        window_buffer::STATE.with(|s| {
            let s = s.borrow();
            assert_eq!((s.next, s.released.len()), (frames, 0));
            assert!(s.sealed.values().all(|pixels| *pixels == s.sealed[&1]));
        });
    }
    // Without any memory the reason stays visible.
    window_buffer::STATE.with(|s| {
        *s.borrow_mut() = window_buffer::State {
            next: 7,
            most: 7,
            ..Default::default()
        }
    });
    let (mut pool, mut tracker) = (shared::Pool::new(), DirtyTracker::new());
    let refused = publish(&mut pool, &mut tracker, 1, 64, &mut |_, _, _| SYSCALL_OK);
    let lost = RasterError::Publish(PublishError::Transport(-10));
    assert_eq!(refused, Err(lost));
}

#[test]
fn failed_seal_cancels_candidate_and_next_publication_has_no_stale_base() {
    window_buffer::STATE.with(|s| *s.borrow_mut() = Default::default());
    let mut pool = shared::Pool::new();
    let mut tracker = DirtyTracker::new();
    let mut cancelled = false;
    let mut exchange = |req: &Request, data: &mut [u8], receipt: &mut Receipt| {
        if req.operation == BEGIN_SHARED {
            let shared = unsafe { data.as_ptr().cast::<SharedOffer>().read_unaligned() };
            assert_eq!(shared.base, Handle::default());
        }
        if req.operation == SEAL && req.handle.revision == 1 {
            return -5;
        }
        if req.operation == CANCEL {
            cancelled = true;
        }
        if req.operation == SEAL {
            assert_eq!(
                unsafe { &*data.as_ptr().cast::<Publication>() }.damage_count,
                1
            );
        }
        accept(req, receipt);
        SYSCALL_OK
    };
    assert_eq!(
        publish(&mut pool, &mut tracker, 1, 64, &mut exchange),
        Err(RasterError::Publish(PublishError::Transport(-5)))
    );
    assert!(tracker.base.is_none());
    publish(&mut pool, &mut tracker, 2, 64, &mut exchange).unwrap();
    assert!(cancelled);
    assert_eq!(tracker.base.unwrap().handle.revision, 2);
}

#[test]
fn full_paint_reports_only_changed_rows_and_groups_adjacent_edits() {
    use osaiku_ui::{
        image::{Image, ImageSet},
        layout::Layout,
        paint::Scene,
    };
    window_buffer::STATE.with(|s| *s.borrow_mut() = Default::default());
    let mut pool = shared::Pool::new();
    let mut tracker = DirtyTracker::new();
    let doc = osaiku_ui::compiler::compile_unstyled(
        r#"<main id="root"><ui-icon id="page" src="page"></ui-icon></main>"#,
        "main { padding: 0px; } #page { width: 64px; height: 129px; padding: 0px; }",
    )
    .unwrap();
    let mut wire = vec![0; osaiku_ui::MAX_WIRE];
    let len = doc.encode(&mut wire).unwrap();
    let mut pixels = vec![0xff102030; 64 * 129];
    let row = |y, height| Rect {
        x: 0,
        y,
        width: 64,
        height,
    };
    for revision in 1..=5 {
        match revision {
            2 => {
                for y in [1, 2, 12, 31, 32, 128] {
                    pixels[64 * y + 5] ^= 0x1234;
                }
            }
            4 => {
                for y in (0..100).step_by(2) {
                    pixels[64 * y + 60] ^= 0x1111;
                }
            }
            _ => {}
        }
        let images = Box::leak(Box::new([Image {
            width: 64,
            height: 129,
            pixels: Box::leak(pixels.clone().into_boxed_slice()),
        }]));
        let sets = Box::leak(Box::new([ImageSet {
            name: "page",
            images,
        }]));
        let mut layout = Layout::EMPTY;
        let scene = Scene::prepare(&doc, 64, 129, &mut layout)
            .unwrap()
            .with_images(sets);
        let mut metadata = Publication::EMPTY;
        shared::publish(
            &mut pool,
            &scene,
            offer(revision, 64),
            &wire[..len],
            (revision == 2).then_some(row(0, 129)),
            &mut metadata,
            &mut tracker,
            &mut |req, _, receipt| {
                accept(req, receipt);
                SYSCALL_OK
            },
            &mut || Ok(()),
        )
        .unwrap();
        metadata.validate().unwrap();
        let runs = &metadata.damage[..metadata.damage_count as usize];
        match revision {
            1 => assert_eq!(runs, [row(0, 129)]),
            2 => assert_eq!(runs, [row(1, 2), row(12, 1), row(31, 2), row(128, 1)]),
            4 => {
                assert_eq!(runs.len(), MAX_DAMAGE);
                for y in (0..100).step_by(2) {
                    assert!(runs.iter().any(|r| r.contains(60, y)));
                }
            }
            _ => assert!(runs.is_empty()),
        }
    }
}
