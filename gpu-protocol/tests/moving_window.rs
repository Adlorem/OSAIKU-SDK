//! The commands that draw a window on its way over the finished scene.
use osaiku_gpu_protocol::{
    compositor::{encode, Batch, Command, MOVING_WINDOW, SLIDING_WINDOW, WINDOW_SCALE},
    render::Scope,
};

const VIEWPORT: (u32, u32) = (1920, 1080);

fn moving() -> Command {
    Command {
        op: MOVING_WINDOW,
        slot: 3,
        rect: [400, 200, 640, 480],
        clip: [368, 168, 704, 544],
        window: [400, 200, 640, 480],
        args: [WINDOW_SCALE * 9 / 10, 128, 32, 19 << 24 | 0x4f5e6c],
        ..Command::EMPTY
    }
}
/// A panel at the right edge, half out of it.
fn sliding() -> Command {
    Command {
        op: SLIDING_WINDOW,
        slot: 3,
        width: 30,
        height: 186,
        rect: [1500, 0, 420, 1030],
        clip: [1160, 0, 760, 1030],
        window: [1160, 0, 760, 1030],
        args: [128, 320, 0, 0],
        ..Command::EMPTY
    }
}

#[test]
fn a_moving_window_travels_in_a_batch_with_the_draws_around_it() {
    let leaving = Command {
        clip: [0; 4],
        ..moving()
    };
    let commands = [
        Command {
            op: 8,
            ..Command::EMPTY
        },
        moving(),
        leaving,
        sliding(),
    ];
    assert!(commands.iter().all(|c| c.deferred()));
    let scope = Scope {
        session: 1,
        generation: 2,
        sequence: 3,
    };
    let mut wire = [0; 4096];
    let len = encode(scope, VIEWPORT, &commands, &mut wire).unwrap();
    let batch = Batch::decode(&wire[..len], scope).unwrap();
    assert_eq!(batch.len(), commands.len());
    for (i, c) in commands.into_iter().enumerate() {
        assert_eq!(batch.command(i), Some(c));
    }
}

#[test]
fn a_moving_window_outside_the_display_or_its_limits_is_refused() {
    assert!(moving().validate(VIEWPORT).is_ok());
    let resized = Command {
        width: 39,
        height: 135,
        ..moving()
    };
    assert!(resized.validate(VIEWPORT).is_ok());
    let refused: [fn(&mut Command); 14] = [
        |c| c.slot = 8,
        |c| c.width = 480,
        |c| c.rect[2] = 0,
        |c| c.rect[0] = 1900,
        |c| c.window[1] = 1000,
        |c| c.window[3] = 0,
        |c| c.clip[3] = 1000,
        |c| c.args[0] = WINDOW_SCALE / 2 - 1,
        |c| c.args[0] = WINDOW_SCALE * 2 + 1,
        |c| c.args[1] = 0,
        |c| c.args[1] = 256,
        |c| c.args[3] = 1,
        |c| c.args[3] = 65 << 24,
        |c| (c.width, c.height) = (0, 135),
    ];
    for (i, change) in refused.into_iter().enumerate() {
        let mut c = moving();
        change(&mut c);
        assert!(c.validate(VIEWPORT).is_err(), "{i}: {c:?}");
    }
}

#[test]
fn a_panel_slides_only_out_of_the_right_edge_of_its_own_place() {
    let whole = Command {
        rect: sliding().window,
        clip: [0; 4],
        width: 0,
        height: 0,
        ..sliding()
    };
    assert!(sliding().validate(VIEWPORT).is_ok() && whole.validate(VIEWPORT).is_ok());
    let refused: [fn(&mut Command); 14] = [
        |c| c.slot = 8,
        |c| c.rect[2] -= 1,
        |c| c.rect[0] = 1100,
        |c| (c.rect[0], c.rect[2]) = (1159, 761),
        |c| c.rect[1] = 1,
        |c| c.rect[3] = 1029,
        |c| (c.rect[0], c.rect[2]) = (1920, 0),
        |c| (c.window[0], c.rect[0]) = (1161, 1501),
        |c| c.clip[3] = 1081,
        |c| c.width = 0,
        |c| c.args[0] = 0,
        |c| c.args[0] = 256,
        |c| c.args[1] = 4097,
        |c| c.args[3] = 1,
    ];
    for (i, change) in refused.into_iter().enumerate() {
        let mut c = sliding();
        change(&mut c);
        assert!(c.validate(VIEWPORT).is_err(), "{i}: {c:?}");
    }
}

#[test]
fn a_window_in_the_scene_may_blur_what_is_behind_it_within_limits() {
    let window = |width, height| Command {
        op: 7,
        slot: 3,
        width,
        height,
        rect: [368, 168, 704, 544],
        clip: [368, 168, 704, 544],
        args: [0, 200 << 32 | 400, 32, 0],
        ..Command::EMPTY
    };
    for (width, height) in [(0, 0), (24, 225), (1, 1), (64, 255)] {
        assert!(window(width, height).validate(VIEWPORT).is_ok());
    }
    // Both or neither, and none beyond what the renderers do.
    for (width, height) in [(24, 0), (0, 225), (65, 225), (24, 256)] {
        assert!(window(width, height).validate(VIEWPORT).is_err());
    }
}
