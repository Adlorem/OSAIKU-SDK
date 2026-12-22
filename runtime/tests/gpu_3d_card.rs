//! The 3D interface for a card that does not show the desktop, against a model
//! of the system: one packet waits at a time, and the card reads it later.
use osaiku_gpu_protocol::{
    frames::{op, status, Reply, Request, BYTES},
    scene3d::{self, Ledger, Packet, Units},
};
use osaiku_runtime::{
    gpu_3d::*,
    gpu_frames::{Error, Frames},
};
use std::{cell::RefCell, rc::Rc};

/// A scene with a program that samples a map of several packets, a mesh, and
/// one draw into the picture.
struct Textured;
const SIDE: u32 = 1024;
impl Scene for Textured {
    fn load(&self, gpu: &mut Encoder<'_>) -> Result {
        gpu.program(
            1,
            "layout(location=0) in vec2 p; void main(){ gl_Position=vec4(p,0.,1.); }",
            "precision highp float; uniform vec4 u[16]; uniform highp sampler2D tex0; out vec4 c; void main(){ c=u[0]*texture(tex0, vec2(.5)); }",
        )?;
        // Two packets: the encoder divides rows of 4 KiB into 1 MiB parts.
        let texels = vec![9u8; (SIDE * 300 * 4) as usize];
        gpu.texture(1, [SIDE, 300], &texels, false, false)?;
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
            &[Texture::Map(1)],
        )
    }
}

/// What the kernel and the driver do with the requests.
#[derive(Default)]
struct System {
    /// The driver has not asked for anything yet, or draws its own pictures.
    starting: bool,
    plain: bool,
    /// Requests until the card reads a waiting packet.
    slow: u32,
    countdown: u32,
    inbox: Option<Vec<u8>>,
    ledger: Ledger,
    scene: u64,
    refused: bool,
    unavailable: bool,
    /// Packets that the card took, by their opcode, and frames that it drew.
    taken: Vec<u32>,
    read: Vec<Vec<u8>>,
    frames: Vec<(u32, u32)>,
    wish: Option<(u32, u32)>,
    /// Bytes of the resources and of the frames that were accepted, and how
    /// often a packet came too early.
    resources: u64,
    passes: u64,
    early: u32,
}
impl System {
    /// The card reads the packet that waits, as a driver does.
    fn card(&mut self) {
        let Some(bytes) = self.inbox.take() else {
            return;
        };
        let packet = scene3d::decode(&bytes).expect("a packet of the format");
        let units = match packet {
            Packet::Program { fragment, .. } if fragment.windows(4).any(|w| w == b"tex0") => {
                Units {
                    samplers: 1,
                    shadows: 0,
                }
            }
            _ => Units::default(),
        };
        if let Packet::Frame { passes, .. } = packet {
            let size = self.wish.unwrap();
            if self.ledger.passes(passes, size).is_err() {
                self.refused = true;
                return;
            }
            self.frames.push(size);
        } else if self.ledger.admit(&packet).is_err() {
            self.refused = true;
            return;
        }
        self.ledger.record(&packet, units);
        self.taken.push(bytes[4].into());
        self.read.push(bytes);
    }
    fn exchange(&mut self, record: &mut [u8; BYTES], pixels: &mut [u32]) -> isize {
        let request = Request::decode(record).expect("a request of the format");
        self.wish = request.size.or(self.wish);
        if self.countdown == 0 {
            self.card();
            self.countdown = self.slow;
        } else {
            self.countdown -= 1;
        }
        let answer = |status, number| {
            Reply {
                status,
                device: 0x10001,
                width: 64,
                height: 64,
                number,
                ..Reply::default()
            }
            .encode()
        };
        *record = match request.op {
            _ if self.unavailable => answer(status::UNAVAILABLE, 0),
            op::BEGIN if self.starting => answer(status::WAIT, 0),
            op::BEGIN if self.plain => answer(status::PLAIN, 0),
            op::BEGIN => {
                self.scene += 1;
                (self.inbox, self.refused, self.ledger) = (None, false, Ledger::EMPTY);
                answer(status::READY, self.scene)
            }
            op::SCENE if self.refused => answer(status::REFUSED, 0),
            op::SCENE if self.inbox.is_some() => {
                self.early += 1;
                answer(status::WAIT, 0)
            }
            op::SCENE => {
                let bytes: Vec<u8> = pixels.iter().flat_map(|w| w.to_le_bytes()).collect();
                match bytes[4] {
                    4 => self.passes += bytes.len() as u64,
                    _ => self.resources += bytes.len() as u64,
                }
                self.inbox = Some(bytes);
                answer(status::READY, self.scene)
            }
            other => panic!("request {other}"),
        };
        0
    }
}
type Shared = Rc<RefCell<System>>;
fn frames(system: &Shared) -> Frames<impl osaiku_runtime::gpu_frames::Transport> {
    let system = system.clone();
    Frames::new(move |record: &mut [u8; BYTES], pixels: &mut [u32]| {
        system.borrow_mut().exchange(record, pixels)
    })
}

#[test]
fn a_slow_card_gets_every_packet_once_and_then_one_frame_at_a_time() {
    let system = Shared::new(RefCell::new(System {
        starting: true,
        slow: 2,
        ..System::default()
    }));
    let mut frames = frames(&system);
    let mut card = Card::NEW;
    let mut scratch = vec![0u32; WORDS];
    let mut calls = 0;
    while card.state() != State::Complete {
        if calls == 3 {
            system.borrow_mut().starting = false;
        }
        card.present(&Textured, (320, 200), &mut frames, &mut scratch)
            .unwrap();
        calls += 1;
        assert!(calls < 100, "never complete");
    }
    assert!(card.loaded());
    // The frame waits in the inbox until the card reads it.
    for _ in 0..8 {
        let _ = card.present(&Textured, (320, 200), &mut frames, &mut scratch);
    }
    let s = system.borrow();
    // A program, two parts of the map, a mesh, then frames.
    assert_eq!(s.taken[..4], [1, 2, 2, 3]);
    assert!(s.taken[4..].iter().all(|&op| op == 4));
    assert!(!s.frames.is_empty() && s.frames.iter().all(|&f| f == (320, 200)));
    assert!(!s.refused);
}

#[test]
fn a_driver_with_its_own_pictures_or_an_older_system_gets_nothing() {
    for older in [false, true] {
        let system = Shared::new(RefCell::new(System {
            plain: true,
            ..System::default()
        }));
        let requests = Rc::new(RefCell::new(0));
        let counted = requests.clone();
        let mut frames = Frames::new(move |record: &mut [u8; BYTES], pixels: &mut [u32]| {
            *counted.borrow_mut() += 1;
            if older {
                // A system before scenes refuses the request.
                return osaiku_runtime::abi::SYSCALL_ERR_INVALID_BUFFER;
            }
            system.borrow_mut().exchange(record, pixels)
        });
        let mut card = Card::NEW;
        let mut scratch = vec![0u32; WORDS];
        for _ in 0..3 {
            card.present(&Textured, (64, 64), &mut frames, &mut scratch)
                .unwrap();
            assert_eq!(card.state(), State::Unsupported);
        }
        assert_eq!(*requests.borrow(), 1, "older={older}");
    }
}

#[test]
fn a_refused_scene_fails_and_a_stopped_card_begins_again() {
    struct Broken;
    impl Scene for Broken {
        fn load(&self, gpu: &mut Encoder<'_>) -> Result {
            gpu.program(1, "void main(){}", "void main(){}")
        }
        // Draws with a program that the card does not have.
        fn frame(&self, gpu: &mut Encoder<'_>) -> Result {
            gpu.target(Target::Window)?;
            gpu.draw(
                Draw {
                    program: 2,
                    ..Draw::default()
                },
                &[],
            )
        }
    }
    let system = Shared::new(RefCell::new(System::default()));
    let mut frames = frames(&system);
    let mut card = Card::NEW;
    let mut scratch = vec![0u32; WORDS];
    for _ in 0..10 {
        card.present(&Broken, (64, 64), &mut frames, &mut scratch)
            .unwrap();
    }
    assert_eq!(card.state(), State::Failed);
    let mut card = Card::NEW;
    system.borrow_mut().unavailable = true;
    let stopped = card.present(&Textured, (64, 64), &mut frames, &mut scratch);
    assert_eq!(stopped, Err(CardError::Frames(Error::Unavailable)));
    system.borrow_mut().unavailable = false;
    let before = system.borrow().scene;
    while card.state() != State::Complete {
        card.present(&Textured, (64, 64), &mut frames, &mut scratch)
            .unwrap();
    }
    assert_eq!(system.borrow().scene, before + 1);
}

#[test]
fn a_scene_that_breaks_the_rules_never_reaches_the_card() {
    let system = Shared::new(RefCell::new(System::default()));
    let mut frames = frames(&system);
    let mut card = Card::NEW;
    let mut scratch = vec![0u32; WORDS];
    assert_eq!(
        card.present(&Textured, (0, 64), &mut frames, &mut scratch),
        Err(CardError::Scene(-1))
    );
    assert_eq!(
        card.present(&Textured, (64, 64), &mut frames, &mut scratch[..10]),
        Err(CardError::Scene(-1))
    );
    assert_eq!(system.borrow().scene, 0);
}

/// The scene, and how often each part of it was asked for.
#[derive(Default)]
struct Counted {
    loads: std::cell::Cell<u32>,
}
impl Scene for Counted {
    fn load(&self, gpu: &mut Encoder<'_>) -> Result {
        self.loads.set(self.loads.get() + 1);
        Textured.load(gpu)
    }
    fn frame(&self, gpu: &mut Encoder<'_>) -> Result {
        Textured.frame(gpu)
    }
}

#[test]
fn a_packet_that_waits_is_encoded_once() {
    let system = Shared::new(RefCell::new(System {
        slow: 9,
        ..System::default()
    }));
    let mut frames = frames(&system);
    let (mut card, scene) = (Card::NEW, Counted::default());
    let mut scratch = vec![0u32; WORDS];
    let mut calls = 0;
    while !card.loaded() {
        card.present(&scene, (320, 200), &mut frames, &mut scratch)
            .unwrap();
        calls += 1;
        assert!(calls < 200, "never loaded");
    }
    let traffic = card.traffic();
    let s = system.borrow();
    // Two parts of a map make a scene of more than a megabyte, which waited
    // many times and was written once. The frame after it is small.
    assert!(s.resources > 1 << 20 && s.early >= 20, "{}", s.early);
    assert_eq!(traffic.waits, s.early);
    assert_eq!(traffic.accepted, s.resources + s.passes);
    let again = traffic.prepared - s.resources;
    assert!(again < 4096, "{again} bytes were encoded again");
    // One look at the scene for each packet that was taken, not for each call.
    assert!(scene.loads.get() <= 5 && calls > 20);
}

#[test]
fn a_waiting_packet_never_outlives_its_scene_or_its_place() {
    for change in ["other area", "stopped"] {
        let system = Shared::new(RefCell::new(System {
            slow: 5,
            ..System::default()
        }));
        let mut frames = frames(&system);
        let mut card = Card::NEW;
        let mut areas = [vec![0u32; WORDS], vec![0u32; WORDS]];
        let resources = |s: &System| {
            let packets = s.read.iter().filter(|p| p[4] != 4);
            packets.cloned().collect::<Vec<_>>()
        };
        let mut expected = vec![];
        // The first packet is on the card, and the second one waits.
        for _ in 0..2 {
            card.present(&Textured, (320, 200), &mut frames, &mut areas[0])
                .unwrap();
        }
        assert!(card.traffic().waits != 0 && !card.loaded());
        let mut area = 0;
        if change == "other area" {
            // It begins like the packet, and the rest is something else.
            area = 1;
            let start = areas[0][..8].to_vec();
            areas[1][..8].copy_from_slice(&start);
        } else {
            system.borrow_mut().unavailable = true;
            let answer = card.present(&Textured, (320, 200), &mut frames, &mut areas[0]);
            assert_eq!(answer, Err(CardError::Frames(Error::Unavailable)));
            assert!(!card.begun() && card.traffic() == Traffic::default());
            system.borrow_mut().unavailable = false;
            system.borrow_mut().taken.clear();
            system.borrow_mut().read.clear();
        }
        for _ in 0..80 {
            card.present(&Textured, (320, 200), &mut frames, &mut areas[area])
                .unwrap();
        }
        // What a card gets that never lets a packet wait.
        {
            let fast = Shared::new(RefCell::new(System::default()));
            let mut frames = self::frames(&fast);
            let mut card = Card::NEW;
            while !card.loaded() {
                card.present(&Textured, (320, 200), &mut frames, &mut areas[0])
                    .unwrap();
            }
            fast.borrow_mut().card();
            expected.extend(resources(&fast.borrow()));
        }
        let s = system.borrow();
        assert!(resources(&s) == expected, "{change}: other bytes");
        assert_eq!(s.taken[..4], [1, 2, 2, 3], "{change}");
        assert!(!s.refused && !s.frames.is_empty(), "{change}");
    }
}
