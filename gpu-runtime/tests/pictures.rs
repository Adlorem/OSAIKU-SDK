//! Pictures of another GPU through the platform contract of a backend.
use osaiku_gpu_runtime::{
    platform::{Picture, Platform, Transport},
    protocol::{
        backend::Peer,
        control,
        platform::{self as wire, op, picture, Message},
    },
};

type Answer = Box<dyn FnMut(Message) -> Result<[u64; 16], isize>>;
struct Kernel(Answer);
impl Transport for Kernel {
    fn exchange(&mut self, request: Message) -> Result<Message, isize> {
        assert_eq!(request.request(), Ok(()));
        let mut reply = Message::new(request.operation, request.scope);
        reply.args = match request.operation {
            op::INFO => {
                let mut info = [0; 16];
                info[..11].copy_from_slice(&[
                    0x9bc4_8086,
                    0,
                    4096,
                    1 << 20,
                    64,
                    64,
                    64,
                    0,
                    16384,
                    1,
                    39,
                ]);
                info
            }
            op::HANDOFF => [0; 16],
            _ => (self.0)(request)?,
        };
        Ok(reply)
    }
}
const PEER: Peer = Peer {
    client: 0x1_0000_0011,
    renderer: 0x1_0000_0012,
    session: 3,
    generation: 4,
    device: 0x1_0010,
    connection: 1,
};
fn platform(answer: impl FnMut(Message) -> Result<[u64; 16], isize> + 'static) -> Platform<Kernel> {
    let identity = control::Message {
        role: 4,
        attempt: 1,
        selection: 2,
        device: PEER.device,
        connection: PEER.connection,
        digest: [7; 32],
        ..control::Message::new(control::op::IDENTITY)
    };
    let mut platform = Platform::connect(Kernel(Box::new(answer)), identity).unwrap();
    // SAFETY: there is no hardware.
    unsafe { platform.handoff() }.unwrap();
    platform
}
fn words(words: &[u64]) -> Result<[u64; 16], isize> {
    let mut out = [0; 16];
    out[..words.len()].copy_from_slice(words);
    Ok(out)
}

#[test]
fn a_kept_picture_opens_with_its_pages_and_closes_again() {
    let mut p = platform(|m| match (m.operation, m.args[0]) {
        (op::PICTURE, picture::OFFER | picture::LAYERS) => words(&[]),
        (op::PICTURE, picture::NEWEST) => {
            assert_eq!(
                m.args[1..6],
                [PEER.client, PEER.renderer, PEER.session, PEER.generation, 0]
            );
            words(&[5, 4096, 1466, 1896, 791, 11])
        }
        (op::PICTURE, picture::OPEN) => {
            assert_eq!(
                m.args[1..6],
                [PEER.client, PEER.renderer, PEER.session, PEER.generation, 8]
            );
            words(&[5, 2048, 1466, 1896, 791])
        }
        (op::PICTURE, picture::CLOSE) => {
            assert_eq!(m.args[1..3], [5, 8]);
            words(&[])
        }
        (op::PICTURE, picture::ALIVE) => words(&[u64::from(m.args[1] == 5)]),
        (op::ALLOCATE, 32) => {
            assert_eq!(m.args[1..4], [wire::ALLOC_PICTURE, 5, 2080]);
            words(&[9, wire::DMA_START, 1 << 38, 32 * wire::PAGE])
        }
        other => panic!("{other:?}"),
    });
    p.offer_pictures(false).unwrap();
    p.offer_pictures(true).unwrap();
    let found = p.open_picture(PEER, 8).unwrap();
    assert_eq!(
        found,
        Some(Picture {
            session: 5,
            first: 2048,
            pages: 1466,
            width: 1896,
            height: 791,
        })
    );
    let newest = p.newest_picture(PEER).unwrap();
    assert_eq!(
        newest,
        Some((
            11,
            Picture {
                first: 4096,
                ..found.unwrap()
            }
        ))
    );
    let pages = p.allocate_picture(5, 2080, 32).unwrap();
    assert_eq!((pages.iova(), pages.bytes()), (1 << 38, 32 * wire::PAGE));
    // SAFETY: there is no GPU that could read it.
    unsafe { p.close_picture(5, 8) }.unwrap();
    assert_eq!(p.pictures_alive(5), Ok(true));
    assert_eq!(p.pictures_alive(6), Ok(false));
    assert!(p.healthy());
}

#[test]
fn a_refused_picture_leaves_the_backend_healthy_and_a_wrong_one_does_not() {
    let mut p = platform(|m| match m.operation {
        op::PICTURE => words(&[]),
        _ => Err(wire::ALLOC_NO_SPACE),
    });
    assert_eq!(p.open_picture(PEER, 1), Ok(None));
    assert_eq!(p.newest_picture(PEER), Ok(None));
    // The session has ended between both calls.
    assert_eq!(
        p.allocate_picture(5, 0, 32).unwrap_err(),
        wire::ALLOC_NO_SPACE
    );
    assert!(p.healthy());
    // The wrong peer or no number never reach the kernel.
    let other = Peer {
        device: 0x1_0100,
        ..PEER
    };
    assert_eq!(p.open_picture(other, 1), Err(-8));
    assert_eq!(p.newest_picture(other), Err(-8));
    assert_eq!(p.open_picture(PEER, 0), Err(-8));
    for answer in [
        [0, 0, 1465, 1896, 791],
        [5, 0, 1464, 1896, 791],
        [5, 0, 1467, 1896, 791],
        [5, 0, 1465, 0, 791],
        [5, 0, 1465, 1896, 16385],
        [5, u64::MAX, 1465, 1896, 791],
    ] {
        let mut p = platform(move |_| words(&answer));
        assert_eq!(p.open_picture(PEER, 1), Err(-5), "{answer:?}");
        assert!(!p.healthy());
        let mut p = platform(move |_| {
            let [session, first, pages, width, height] = answer;
            words(&[session, first, pages, width, height, 3])
        });
        assert_eq!(p.newest_picture(PEER), Err(-5), "{answer:?}");
        assert!(!p.healthy());
    }
    // The newest one without a number could never be given back.
    let mut p = platform(|_| words(&[5, 0, 1465, 1896, 791]));
    assert_eq!(p.newest_picture(PEER), Err(-5));
}
