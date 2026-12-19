# Pictures of a secondary GPU

`osaiku_runtime::gpu_frames` hands finished pictures of a secondary GPU to one
application. Request `GPU_RENDER` in the signed manifest (mask value `16` in
`[package].permissions`). The operator turns the pictures on in Device Manager
after a successful hardware test. They stay on until the operator turns them
off or the computer restarts.

The driver decides what it draws. An application cannot send its own scene yet.
Use the [3D interface](gpu-3d.md) of the desktop renderer for that.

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
- **The end** arrives as `Error::Unavailable`. Show that the pictures are off
  and ask again once a second, because the operator can turn them back on.
- **Times** in `Frame` come from the driver and only inform. Measure your own
  frame rate from accepted window frames.

Every picture is a copy. No memory of the device is mapped into the
application, so a picture never changes after `take` returned it.
