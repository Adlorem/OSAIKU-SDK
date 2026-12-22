use osaiku_runtime::{gpu_3d::*, gpu_painter::Command};

struct Triangle;

impl Scene for Triangle {
    fn load(&self, gpu: &mut Encoder<'_>) -> Result {
        gpu.program(
            1,
            "layout(location=0) in vec2 p; void main(){ gl_Position=vec4(p,0.,1.); }",
            "precision highp float; uniform vec4 u[16]; out vec4 c; void main(){ c=u[0]; }",
        )?;
        let vertices: Vec<_> = [-1f32, -1., 1., -1., 0., 1.]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        gpu.mesh(
            1,
            Mesh {
                attributes: &[2],
                vertices: &vertices,
                indices: &[0, 0, 1, 0, 2, 0],
                per_instance: &[],
                instances: &[],
            },
        )
    }
    fn frame(&self, gpu: &mut Encoder<'_>) -> Result {
        gpu.target(Target::Window)?;
        gpu.constants(0, &[[1., 0.5, 0., 1.]])?;
        gpu.draw(
            Draw {
                program: 1,
                mesh: 1,
                ..Draw::default()
            },
            &[],
        )
    }
}

fn done() -> Command {
    Command {
        op: 2,
        result: [77, 0, 0, 0],
        ..Command::EMPTY
    }
}
const STAGE: [i32; 4] = [12, 8, 320, 240];
const VERSION: u64 = 0x3341 << 48;
fn word(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap())
}

#[test]
fn older_painter_gets_only_a_transparent_probe_and_ordinary_done() {
    let mut session = Session::NEW;
    let mut scratch = vec![0; CAPACITY];
    let mut ops = Vec::new();
    for _ in 0..2 {
        session
            .present(&Triangle, STAGE, false, &mut scratch, &mut done(), |c| {
                ops.push(c.op);
                if c.op == 6 {
                    assert_eq!(c.len, 4);
                    assert_eq!(c.color, 0x33443f01);
                    // The synchronous callback borrows the SDK's live command.
                    assert_eq!(
                        unsafe { std::slice::from_raw_parts(c.data, c.len) },
                        &[0; 4]
                    );
                }
                if c.op == 10 {
                    c.result[3] = 123456;
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(session.state(), State::Unsupported);
    }
    assert_eq!(ops, [6, 10, 2, 2]);
}

#[test]
fn sealed_rows_are_padded_once_and_resources_survive_receipt_wrap() {
    let mut session = Session::NEW;
    let mut scratch = vec![0xab; CAPACITY];
    let mut serial = u16::MAX;
    let mut packets = Vec::new();
    for wait in [true, false] {
        let mut publication = done();
        session
            .present(
                &Triangle,
                STAGE,
                wait,
                &mut scratch,
                &mut publication,
                |c| {
                    match c.op {
                        6 if c.len > 4 => {
                            let bytes = unsafe { std::slice::from_raw_parts(c.data, c.len) };
                            assert_eq!(&bytes[..4], b"O3D1");
                            assert_eq!(c.color, 0x33440001);
                            assert_eq!(c.clip, STAGE);
                            assert_eq!(c.len, (c.params[1] * c.params[2] * 4) as usize);
                            assert!(bytes[32 + word(bytes, 28) as usize..]
                                .iter()
                                .all(|&b| b == 0));
                            let op = word(bytes, 4);
                            if op == 4 {
                                assert_eq!(word(bytes, 12), u32::from(wait));
                            }
                            packets.push(op);
                        }
                        6 => assert!(packets.is_empty()),
                        10 => c.result[3] = VERSION | (u64::from(serial) << 32) | 987,
                        2 => {
                            assert_eq!(c.result[0], 77);
                            c.result = [1, 2, 3, 4];
                            serial = serial.wrapping_add(1);
                        }
                        _ => unreachable!(),
                    }
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(publication.result, [1, 2, 3, 4]);
        assert_eq!(session.state(), State::Complete);
    }
    assert_eq!(packets, [1, 3, 4, 4]);
    assert!(session
        .present(
            &Triangle,
            [4090, 0, 8, 1],
            false,
            &mut scratch,
            &mut done(),
            |_| unreachable!()
        )
        .is_err());
    assert_eq!(session.state(), State::Pending);
}

#[test]
fn lost_or_stale_receipt_cannot_replay_an_accepted_publication() {
    for after in [
        Ok(VERSION),
        Ok(VERSION | (2 << 32)),
        Ok(1 << 32),
        Err(-5isize),
    ] {
        let mut session = Session::NEW;
        let mut scratch = vec![0; CAPACITY];
        let mut published = false;
        session
            .present(&Triangle, STAGE, true, &mut scratch, &mut done(), |c| {
                if c.op == 10 {
                    c.result[3] = if published { after? } else { VERSION };
                }
                if c.op == 2 {
                    assert!(!published);
                    published = true;
                }
                Ok(())
            })
            .unwrap();
        assert!(published);
        assert_eq!(session.state(), State::Failed);
        session
            .present(&Triangle, STAGE, true, &mut scratch, &mut done(), |c| {
                assert_eq!(c.op, 2);
                Ok(())
            })
            .unwrap();
        assert_eq!(session.state(), State::Failed);
    }
}

#[test]
fn failed_submission_restarts_negotiation_without_a_false_completion() {
    let mut session = Session::NEW;
    let mut scratch = vec![0; CAPACITY];
    for rejected in [6, 2] {
        let mut probes = 0;
        let result = session.present(&Triangle, STAGE, true, &mut scratch, &mut done(), |c| {
            if c.op == 6 && c.len == 4 {
                probes += 1;
            } else if c.op == rejected {
                return Err(-7);
            } else if c.op == 10 {
                c.result[3] = VERSION;
            }
            Ok(())
        });
        assert_eq!(result, Err(-7));
        assert_eq!(session.state(), State::Pending);
        assert_eq!(probes, 1);
    }
}

#[test]
fn invalid_local_resources_and_commands_never_cross_the_channel() {
    struct Bad;
    impl Scene for Bad {
        fn load(&self, gpu: &mut Encoder<'_>) -> Result {
            const PLAIN: &str = "void main() {}";
            for source in [
                "",
                "void main() { for (;;) {} }",
                "void main() { while (true) {} }",
                "// What this has to do.\nvoid main() {}",
                "#define A 1\nvoid main() {}",
                "void main() {} \\",
                "// światło\nvoid main() {}",
                "void main() {}\0",
            ] {
                assert!(gpu.program(1, PLAIN, source).is_err(), "{source}");
                assert!(gpu.program(1, source, PLAIN).is_err(), "{source}");
            }
            let m = Mesh {
                attributes: &[2],
                vertices: &[0; 8],
                per_instance: &[],
                instances: &[],
                indices: &[],
            };
            assert!(gpu
                .mesh(
                    1,
                    Mesh {
                        indices: &[1, 0],
                        ..m
                    }
                )
                .is_err());
            assert!(gpu
                .mesh(
                    1,
                    Mesh {
                        attributes: &[0],
                        ..m
                    }
                )
                .is_err());
            assert!(gpu
                .mesh(
                    1,
                    Mesh {
                        per_instance: &[4],
                        ..m
                    }
                )
                .is_err());
            assert!(gpu.texture(1, [8193, 1], &[], false, false).is_err());
            assert!(gpu.target(Target::Shadow(5, 16, 16)).is_err());
            assert!(gpu
                .draw(
                    Draw {
                        program: 1,
                        ..Draw::default()
                    },
                    &[Texture::Map(0)]
                )
                .is_err());
            Ok(())
        }
        fn frame(&self, gpu: &mut Encoder<'_>) -> Result {
            gpu.constants(0, &[[0., 0., 0., f32::NAN]])
        }
    }
    let mut session = Session::NEW;
    let mut scratch = vec![0; CAPACITY];
    let mut ops = Vec::new();
    let result = session.present(&Bad, STAGE, false, &mut scratch, &mut done(), |c| {
        ops.push(c.op);
        if c.op == 10 {
            c.result[3] = VERSION;
        }
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(ops, [6, 10]);
}

#[test]
fn over_budget_frame_never_submits_passes_or_done() {
    struct Work {
        depth: usize,
        window: usize,
        clears: usize,
    }
    impl Scene for Work {
        fn load(&self, _: &mut Encoder<'_>) -> Result {
            Ok(())
        }
        fn frame(&self, gpu: &mut Encoder<'_>) -> Result {
            for _ in 0..self.clears {
                gpu.target(Target::ColorDepth(1, 2048, 2048))?;
            }
            for _ in 0..self.depth {
                gpu.draw(
                    Draw {
                        program: 1,
                        mesh: 1,
                        depth_test: true,
                        ..Draw::default()
                    },
                    &[],
                )?;
            }
            gpu.target(Target::Window)?;
            for _ in 0..self.window {
                gpu.draw(
                    Draw {
                        program: 1,
                        ..Draw::default()
                    },
                    &[],
                )?;
            }
            Ok(())
        }
    }
    let mut scratch = vec![0; CAPACITY];
    for (depth, window, clears, ok) in [
        (0, 16, 0, true),
        (0, 17, 0, false),
        (0, 1, 16, false),
        (126, 1, 1, true),
        (127, 1, 1, false),
    ] {
        let mut submitted = 0;
        let mut published = 0;
        let result = Session::NEW.present(
            &Work {
                depth,
                window,
                clears,
            },
            [0, 0, 2048, 2048],
            false,
            &mut scratch,
            &mut done(),
            |c| {
                match c.op {
                    10 => c.result[3] = VERSION | ((published as u64) << 32),
                    6 if c.len > 4 => submitted += 1,
                    2 => published += 1,
                    _ => {}
                }
                Ok(())
            },
        );
        assert_eq!(result.is_ok(), ok);
        assert_eq!((submitted, published), (i32::from(ok), i32::from(ok)));
    }
}
