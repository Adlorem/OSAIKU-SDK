//! The command that makes the desktop smaller than the display.
use osaiku_gpu_protocol::{
    compositor::{encode, Batch, Command, DESKTOP_SIZE},
    render::Scope,
};

const VIEWPORT: (u32, u32) = (1920, 1080);

fn size(width: u32, height: u32) -> Command {
    Command {
        op: DESKTOP_SIZE,
        width,
        height,
        ..Command::EMPTY
    }
}

#[test]
fn a_desktop_no_larger_than_the_display_travels_alone() {
    let scope = Scope {
        session: 1,
        generation: 2,
        sequence: 3,
    };
    let mut wire = [0; 4096];
    for (width, height) in [VIEWPORT, (1280, 720), (1, 1)] {
        let command = size(width, height);
        // What was drawn before it belongs to the old size.
        assert!(!command.deferred());
        let len = encode(scope, VIEWPORT, &[command], &mut wire).unwrap();
        let batch = Batch::decode(&wire[..len], scope).unwrap();
        assert_eq!((batch.len(), batch.command(0)), (1, Some(command)));
        assert_eq!(batch.viewport(), VIEWPORT);
    }
    assert!(encode(scope, VIEWPORT, &[size(1280, 720); 2], &mut wire).is_err());
}

#[test]
fn a_larger_or_an_empty_desktop_and_a_filled_field_are_refused() {
    for (width, height) in [(0, 720), (1280, 0), (1921, 1080), (1920, 1081)] {
        assert!(size(width, height).validate(VIEWPORT).is_err());
    }
    let good = size(1280, 720);
    assert!(good.validate(VIEWPORT).is_ok());
    for bad in [
        Command { slot: 1, ..good },
        Command {
            rect: [0, 0, 1, 1],
            ..good
        },
        Command {
            args: [0, 0, 0, 1],
            ..good
        },
        Command { length: 4, ..good },
    ] {
        assert!(bad.validate(VIEWPORT).is_err());
    }
}
