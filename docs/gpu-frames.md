# Pictures of a secondary GPU

`osaiku_runtime::gpu_frames` hands finished pictures of a secondary GPU to one
application. Request `GPU_RENDER` in the signed manifest (mask value `16` in
`[package].permissions`). Since system 2026121641 the driver of that GPU starts
with the computer and draws when an application asks. Somebody can switch the
card off in Device Manager. On an earlier system the pictures have to be turned
on there after every start.

## Which cards there are

[`gpu_cards`](../runtime/src/gpu_cards.rs) lists the graphics cards of the
computer. Never expect a card at a certain place.

```rust
use osaiku_runtime::gpu_cards::{self, State, Transport};

/// The card whose pictures this application can take now.
fn second_card(system: &mut impl Transport) -> Option<u64> {
    let cards = gpu_cards::list(system).ok()?;
    let ready = |c: &&gpu_cards::Card| !c.desktop && c.state == State::Ready;
    cards.as_slice().iter().find(ready).map(|c| c.device)
}
```

- `desktop` marks the card that shows the desktop. Use the
  [3D interface](gpu-3d.md) of its window there, and `gpu_3d::Card` on the
  others.
- `state` says why another card cannot draw: it starts, it is switched off, it
  has failed, or it has no driver.
- `kind` and `name` are for people. Do not choose a way of drawing by them.
- `Error::Busy` means that the system reads its drivers now. Keep your last list
  and ask again later. A system before 2026121641 answers `Unavailable`.

## Pictures

The application decides what the card draws: send a scene with
[`gpu_3d::Card`](gpu-3d.md#on-a-card-that-does-not-show-the-desktop), and the
pictures below show it. A driver that takes no scene, or one on an older
system, draws pictures of its own, and a driver that takes scenes draws an
empty picture until one arrives.

Call `wish(width, height)` before `take` to ask for pictures that fill your
window, and again after each change of its size. Some drivers follow the wish,
others have only one size, and an older system knows no wishes. The answer says
which size counts.

```rust
use osaiku_runtime::gpu_frames::{Error, Frames, Next, Transport};

/// Returns true when `pixels` holds a new picture of `size`.
fn on_tick<T: Transport>(
    frames: &mut Frames<T>,
    pixels: &mut Vec<u32>,
    size: &mut (u32, u32),
) -> Result<bool, Error> {
    match frames.take(pixels)? {
        Next::Frame(_) => Ok(true),
        Next::Wait => Ok(false),
        Next::Size { width, height, .. } => {
            *size = (width, height);
            pixels.resize(width as usize * height as usize, 0);
            Ok(false)
        }
    }
}
```

Create the value with `Frames::new(Native)`. The first call with an empty
buffer asks for the size. Check it against what your window can hold before
you allocate.

- **Pixels** are rows without gaps, opaque, with blue in the lowest byte.
- **Pace** is yours. The next picture is drawn only after you took the last
  one. Call `take` again later after `Wait`, for example after 4 ms.
- **Ownership** is exclusive. A second application gets `Error::Busy`. Call
  `close()` when your window is hidden. The host also releases the pictures
  when the process exits.
- **The end** arrives as `Error::Unavailable`. Show that the card does not draw
  and ask again every few seconds, because somebody can switch it on again.
- **Times** in `Frame` come from the driver and only inform. Measure your own
  frame rate from accepted window frames.

Every picture of `take` is a copy. No memory of the device is mapped into the
application, so a picture never changes after `take` returned it.

## Without a copy

If the GPU of the desktop draws your window, it can read a picture where the
other GPU has left it. Ask with `keep` instead of `take`, and draw the picture
by its number as the last command of a frame:

```rust
use osaiku_runtime::{gpu_frames::{Frames, Next, Transport}, gpu_painter};

/// The command for the next frame, or `None` if nothing is new.
fn on_tick<T: Transport>(
    frames: &mut Frames<T>,
    stage: [i32; 4],
    copies: &mut bool,
) -> Option<gpu_painter::Command> {
    match frames.keep() {
        Ok(Next::Frame(picture)) => Some(gpu_painter::picture(picture.number, stage)),
        Ok(Next::Copy) => {
            *copies = true; // Use `take` from now on.
            None
        }
        _ => None,
    }
}
```

- The kept picture does not change until `keep` returns another one, or until
  `take` copies one or `close` ends it. Draw it as often as you like.
- `Next::Copy` means that this desktop, its driver or the other GPU cannot do
  that. Ask for copies then.
- The number works only for your own process, and only while you keep the
  picture. The application never sees an address or a pixel.
- If a frame with such a command is not accepted by the GPU, the window is drawn
  without it. Compare `hosted::gpu_window_frames()` before and after the frame,
  and go back to `take`.

## A layer of your window

Drawing the window for each picture can take longer than the picture itself.
With a layer you draw the window once, and the desktop shows every new picture
in it without another call:

```rust
use osaiku_runtime::{gpu_frames::{Frames, Next, Transport}, gpu_painter};

/// The last command of the next frame, if the window has to be drawn now.
/// `run` is false to keep the last picture.
fn on_change<T: Transport>(
    frames: &mut Frames<T>,
    stage: [i32; 4],
    run: bool,
    copies: &mut bool,
) -> Option<gpu_painter::Command> {
    match frames.layer(run) {
        Ok(Next::Frame(_)) => Some(gpu_painter::layer(stage)),
        Ok(Next::Copy) => {
            *copies = true; // Use `take` from now on.
            None
        }
        _ => None, // `Wait`: ask again until the first picture is there.
    }
}
```

- `layer(true)` lets the pictures run. The card draws the next one as soon as
  the desktop has read the last one, so the pace is that of the screen.
- `layer(false)` keeps the last picture. A new one is drawn only after another
  `wish`.
- `Frame::shown` counts the pictures that the desktop has shown since the first
  call. Read it a few times in a second, not for every picture.
- The command clears its rectangle, also what was drawn there before. Commands
  behind it appear above the picture, and may be transparent.
- A picture of another size stands in the middle, on black, never scaled.
- One window can have one such layer. It cannot be combined with a video layer.
- If `shown` stands still while the pictures run, draw the window again. Go back
  to `take` if that does not help.
