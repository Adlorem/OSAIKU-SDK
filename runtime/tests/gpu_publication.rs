use osaiku_runtime::{
    abi::*,
    gpu_painter::{self, Command},
    graphics::*,
    hosted::{HostedRaster, RasterError},
    surface::*,
};
use std::sync::atomic::{AtomicU32, Ordering::*};
static BUSY_OP: AtomicU32 = AtomicU32::new(0);
static FAIL: AtomicU32 = AtomicU32::new(0);
static FAIL_CODE: AtomicU32 = AtomicU32::new(5);
static RESETS: AtomicU32 = AtomicU32::new(0);
static DRAWS: AtomicU32 = AtomicU32::new(0);
static VIDEO_DRAWS: std::sync::Mutex<Vec<(u32, u32)>> = std::sync::Mutex::new(Vec::new());

fn dual_video() -> gpu_painter::VideoLayers {
    static PAGE: [u32; 1] = [0];
    [31, 47].map(|picture| {
        let bounds = osaiku_ui::layout::Rect {
            x: if picture == 31 { 2 } else { 23 },
            y: 1,
            width: 20,
            height: 20,
        };
        Some(gpu_painter::VideoLayer {
            picture,
            bounds,
            clip: bounds,
            page: PAGE.as_ptr() as usize,
            page_revision: 10,
        })
    })
}
unsafe extern "C" fn dispatch(c: *mut Command) -> i32 {
    DRAWS.fetch_add(1, Relaxed);
    let c = unsafe { &mut *c };
    if BUSY_OP.compare_exchange(c.op, 0, Relaxed, Relaxed).is_ok() {
        return if c.op == 7 {
            gpu_painter::CLIENT_CONTENDED as i32
        } else {
            gpu_painter::CHANNEL_BUSY as i32
        };
    }
    if c.op == 9 {
        let batch = unsafe {
            std::slice::from_raw_parts(
                c.data.cast::<Command>(),
                c.len / std::mem::size_of::<Command>(),
            )
        };
        for draw in batch.iter().filter(|d| d.op == 11) {
            assert!(draw.data.is_null() && draw.len == 0);
            VIDEO_DRAWS
                .lock()
                .unwrap()
                .push((draw.params[1], draw.params[2]));
        }
    }
    if c.op == 8 {
        RESETS.fetch_add(1, Relaxed);
        return 0;
    }
    if c.op == 1 && FAIL.load(Relaxed) > 0 {
        FAIL.fetch_sub(1, Relaxed);
        return FAIL_CODE.load(Relaxed) as i32;
    }
    if c.op == 2 {
        c.result = [11, 12, 256, ARGB8888 as u64];
    }
    0
}
fn offer() -> FrameOffer {
    FrameOffer {
        geometry: GeometryOffer {
            version: osaiku_runtime::surface::VERSION,
            theme: 0,
            target: Target {
                owner: (1 << 32) | 20,
                window: 1,
                incarnation: 1,
                epoch: 1,
            },
            resize_generation: 1,
            window_width: 64,
            window_height: 65,
            content: Rect {
                x: 0,
                y: 1,
                width: 64,
                height: 64,
            },
            frame_layout_hash: 1,
        },
        request: RenderRequest {
            request_id: 1,
            request_hash: 2,
            arm_generation: 1,
            revision: 1,
        },
    }
}
#[test]
fn sdk_gpu_revision_atomicity_context_recreation_and_explicit_cpu_recovery() {
    gpu_painter::install(dispatch);
    let d = osaiku_ui::compiler::compile("<main id=\"r\"><p id=\"t\">Test</p></main>", "").unwrap();
    let mut wire = vec![0; osaiku_ui::MAX_WIRE];
    let n = d.encode(&mut wire).unwrap();
    wire.truncate(n);
    // The identical application scene and publication API work when the host
    // withholds GPU permission, with GPU permission, and after GPU failure.
    for phase in -1..6 {
        let previous_resets = RESETS.load(Relaxed);
        if phase == 0 {
            gpu_painter::install_video_layers_provider(dual_video, || {
                panic!("unexpected video readback")
            });
        }
        if phase == 2 {
            video_backpressure(&wire);
            gpu_painter::install_video_provider(|| None, || Ok(None));
            FAIL.store(1, Relaxed);
        }
        if phase == 3 {
            FAIL_CODE.store(gpu_painter::NO_RENDERER, Relaxed);
            FAIL.store(1, Relaxed);
        }
        if phase == 5 {
            FAIL_CODE.store(5, Relaxed);
            FAIL.store(2, Relaxed);
        }
        let raster = Box::new(HostedRaster::new());
        let mut operations = Vec::new();
        let mut gpu_selected = false;
        let result = raster.publish_with(
            offer(),
            &wire,
            |req, data, receipt| {
                operations.push(req.operation);
                receipt.handle = req.handle;
                receipt.epoch = req.handle.target.epoch;
                if req.operation == NEGOTIATE {
                    let q = unsafe { data.as_mut_ptr().cast::<Negotiation>().read_unaligned() };
                    let device = [Device {
                        id: 1,
                        generation: if phase >= 2 { 2 } else { 1 },
                        integrated: true,
                        capabilities: capability::UI,
                        presentation_device: 1,
                    }];
                    let selected = q.resolve(if phase == -1 { &[] } else { &device }).unwrap();
                    gpu_selected = selected.renderer == 1;
                    unsafe {
                        data.as_mut_ptr()
                            .cast::<Negotiation>()
                            .write_unaligned(selected)
                    };
                    *receipt = Receipt::default();
                } else if req.operation == BEGIN_GPU {
                    assert!(gpu_selected);
                    let g = unsafe { data.as_ptr().cast::<GpuOffer>().read_unaligned() };
                    assert_eq!(g.frame, offer());
                    assert_eq!((g.data, g.fence), (11, 12));
                    receipt.handle.serial = 7;
                } else if matches!(req.operation, BEGIN_FRAME | BEGIN_STREAM) {
                    receipt.handle.serial = 8;
                } else if req.operation == SEAL {
                    let p = unsafe { &*data.as_ptr().cast::<Publication>() };
                    assert_eq!(p.source_hash, osaiku_ui::wire_hash(&wire));
                    assert_eq!(p.handle.revision, 1);
                    assert!(p.validate().is_ok());
                    if phase == 1 {
                        return SYSCALL_ERR_STALE_ENDPOINT;
                    }
                }
                SYSCALL_OK
            },
            || Ok(()),
        );
        if phase == 1 {
            assert!(result.is_err());
            assert_eq!(operations.last(), Some(&CANCEL));
        } else {
            assert!(result.is_ok(), "{phase}: {result:?}");
        }
        if matches!(phase, 0 | 1) {
            let reuse = u32::from(phase == 1);
            let mut draws = VIDEO_DRAWS.lock().unwrap();
            assert_eq!(&*draws, &[(31, reuse), (47, reuse)]);
            draws.clear();
        }
        // Phase 2 resets on device change and retries a failed BEGIN.
        // The system starts no renderer in phase 3: the processor draws that
        // frame, and phase 4 uses the GPU again.
        // Phase 5 retries and then discards the failed context after the second failure.
        assert_eq!(
            RESETS.load(Relaxed) - previous_resets,
            if matches!(phase, 2 | 5) { 2 } else { 0 }
        );
        if phase == -1 {
            assert_eq!(
                DRAWS.load(Relaxed),
                0,
                "CPU policy must never call the renderer"
            );
            assert!(operations.contains(&UPLOAD));
            assert!(!operations.contains(&BEGIN_GPU));
        } else if !matches!(phase, 3 | 5) {
            assert!(!operations.contains(&UPLOAD));
            assert!(operations.contains(&BEGIN_GPU));
        } else {
            assert!(operations.contains(&UPLOAD));
            assert!(!operations.contains(&BEGIN_GPU));
        }
    }
}

// Run in the same process-wide renderer session after a successful video page.
// No CPU callback, stale handle, reset or synchronous spin is allowed on busy.
fn video_backpressure(wire: &[u8]) {
    let raster = Box::new(HostedRaster::new());
    let mut revision = 1;
    let mut draw = |op, busy, permission| {
        revision += 1;
        let mut frame = offer();
        frame.request.revision = revision;
        frame.request.request_id = revision;
        let mut operations = Vec::new();
        BUSY_OP.store(op, Relaxed);
        let result = raster.publish_with(
            frame,
            wire,
            |req, data, receipt| {
                operations.push(req.operation);
                if req.operation == busy {
                    return SYSCALL_ERR_BUSY;
                }
                receipt.handle = req.handle;
                receipt.epoch = req.handle.target.epoch;
                match req.operation {
                    NEGOTIATE => {
                        let query = data.as_mut_ptr().cast::<Negotiation>();
                        let q = unsafe { query.read_unaligned() };
                        let devices = [Device {
                            id: 1,
                            generation: if op == 8 { 2 } else { 1 },
                            integrated: true,
                            capabilities: capability::UI,
                            presentation_device: 1,
                        }];
                        let selected = q.resolve(if permission { &devices } else { &[] }).unwrap();
                        unsafe { query.write_unaligned(selected) };
                        *receipt = Receipt::default();
                    }
                    BEGIN_GPU => receipt.handle.serial = 9,
                    SEAL | CANCEL => assert_eq!(req.handle.revision, revision),
                    _ => panic!("unexpected software upload"),
                }
                SYSCALL_OK
            },
            || panic!("busy video must leave the transaction"),
        );
        assert_eq!(BUSY_OP.load(Relaxed), 0);
        if op != 0 || busy != 0 || !permission {
            assert_eq!(result, Err(RasterError::Deferred));
            assert_eq!(operations.contains(&CANCEL), busy == SEAL);
            assert!(operations.iter().filter(|&&id| id == busy).count() <= 1);
        } else {
            assert_eq!(result.unwrap().revision, revision);
            assert_eq!(operations, [NEGOTIATE, BEGIN_GPU, SEAL]);
        }
    };
    draw(1, 0, true); // BEGIN
    draw(7, 0, true); // prior DISCARD still pending
    draw(9, 0, true); // command batch
    draw(2, 0, true); // DONE
    draw(8, 0, true); // contended reset must restore the previous generation
    draw(0, NEGOTIATE, true);
    draw(0, BEGIN_GPU, true);
    draw(0, SEAL, true);
    draw(0, 0, true);
    gpu_painter::install_video_layers_provider(dual_video, || Err(SYSCALL_ERR_BUSY));
    draw(0, 0, false); // asynchronous CPU repaint has no pixels to submit yet
    VIDEO_DRAWS.lock().unwrap().clear();
}
