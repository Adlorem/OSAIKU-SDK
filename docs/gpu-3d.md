# Programmable 3D passes for Painter windows

The optional `osaiku_runtime::gpu_3d` module lets a hosted application supply its own GLSL ES programs, mesh buffers, textures, uniforms and draw order. A compatible renderer owns the GL context and resources. No application identifier, renderer-private header or GL object name is part of the interface. Use the existing GPU_RENDER permission, graphics negotiation and Painter window channel.

## Client lifecycle

Keep one `Session::NEW` and a `CAPACITY`-byte scratch buffer per window. Keep scratch off the native thread stack. Call `prepare()` at the start of an attempted frame so a skipped submission cannot reuse a previous completion. Forward ordinary Painter commands through the SDK client. At DONE call `present(scene, [x, y, width, height], wait, scratch, done, send)` in place of forwarding DONE directly. The synchronous callback must consume each command while its bytes are live. The stage must lie inside the current viewport. Painter coordinates have their origin at the top left, with GL window row zero at the top.

The first call probes support. If available, `Scene::load` uploads immutable resources and `Scene::frame` records a sequence of passes. Later frames reuse those resources. Replace the session with `Session::NEW` on scene replacement, device or generation change, Painter reset or channel recreation. The next probe discards previous resources. A regular publication release keeps residency.

- `Pending` means there is no receipt for the attempted frame. Propagate transport and encoding errors to the window owner. Discard an unfinished turn through the normal Painter lifecycle.
- `Unsupported` allows the ordinary window to publish. The client sends no scene data to an older renderer.
- `Complete` requires exactly one serial increment after DONE. Also check the window seal, submission result and device generation before counting frames. A receipt does not imply scanout.
- `Failed` means DONE succeeded but the receipt was missing, stale or unexpected. Keep the original publication result. Do not retry DONE. Both Failed and Unsupported forward ordinary window publications until the session is replaced.

Set `wait` to request completion of GPU work before publication for measurements. Leave it false for normal pipelined rendering.

## Minimal example

This example uses the renderer's three-vertex draw and no assets. It can share a window with ordinary 2D controls.

```rust
use osaiku_runtime::gpu_3d::{Draw, Encoder, Result, Scene, Target};

struct Triangle;

impl Scene for Triangle {
    fn load(&self, gpu: &mut Encoder<'_>) -> Result {
        gpu.program(1, r#"
            void main() {
                vec2 p = vec2(gl_VertexID == 1 ? 0.8 : -0.8,
                              gl_VertexID == 2 ? 0.8 : -0.8);
                gl_Position = vec4(p, 0.0, 1.0);
            }
        "#, r#"
            precision highp float;
            uniform vec4 u[16];
            out vec4 color;
            void main() { color = u[0]; }
        "#)
    }

    fn frame(&self, gpu: &mut Encoder<'_>) -> Result {
        gpu.target(Target::Window)?;
        gpu.constants(0, &[[0.25, 0.5, 0.75, 1.0]])?;
        gpu.draw(Draw { program: 1, ..Draw::default() }, &[])
    }
}
```

## On a card that does not show the desktop

The same `Scene` can be drawn by a second card, whose pictures reach the window through [`gpu_frames`](gpu-frames.md). Keep one `Card::NEW`, a `Frames` value and a scratch area of `WORDS` words per window. Call `card.present(scene, (width, height), frames, scratch)` whenever the window wants a new picture, for example at each tick. The size becomes the wish of `frames`, and the stage of the scene is the whole picture: `[0, 0, width, height]`.

```rust
use osaiku_runtime::{gpu_3d::{Card, State, WORDS}, gpu_frames::{Frames, Native}};

let mut card = Card::NEW;
let mut frames = Frames::new(Native);
let mut scratch = vec![0u32; WORDS];
// At each tick:
card.present(&Triangle, (640, 360), &mut frames, &mut scratch)?;
match card.state() {
    State::Unsupported => { /* The driver draws its own pictures: take them. */ }
    State::Failed => { /* The card refused the scene. */ }
    _ => { /* Show the pictures, best with `frames.layer(true)`. */ }
}
```

- The call never waits. The first calls send the resources of `load`, one packet at a time, as fast as the card reads them. Later calls send the passes of `frame`.
- `Complete` means the host queued the frame. The driver may still refuse it. `Pending` means the previous packet is still waiting, so nothing was sent. Pictures follow accepted frames at most at the pace of the screen.
- While the window stands still, check `frames.scene_status()` occasionally. This leaves the current picture request alone. On `Sent::Refused`, stop submitting the scene. After `Error::Unavailable`, start a fresh `Card::NEW` when the driver returns. Older hosts answer `Sent::Plain`.
- `Unsupported` means that the driver of this card, or the system, takes no scene. The card then draws pictures of its own, which `gpu_frames` still delivers.
- `Failed` means that the card refused a packet: a program that does not compile, a resource or a pass that breaks a rule below. A scene that the desktop renderer takes is taken by a card too, and the other way round.
- `Failed` is final: the same scene gets the same answer. Stop asking often, tell the person, and take `Card::NEW` only for another scene, another card, or when the person asks for another attempt.
- An error of `gpu_frames` passes through. After `Unavailable` the session begins again by itself once the card is back. The system also answers so when another driver has started in the meantime, because that one has no scene yet.
- A packet that the card is not ready for stays in the scratch area and is sent again as it is, without encoding it twice. Keep one area per session and write nothing else to it. `card.traffic()` counts the bytes that were encoded, those that the card took, and how often it had to wait.
- Pictures from before the scene show nothing of it. The system holds them back as soon as `card.begun()`, which `card.begin(frames)` brings about while the resources of the scene are still prepared. Keep calling `present` until `card.loaded()` and one frame was `Complete` for the present size, also in a window that stands still.
- Take `Card::NEW` for another scene. The card forgets the old one at once.

The window target is the picture. It starts transparent in every frame and becomes opaque at its end. Off-screen targets, maps, meshes and programs follow the rules below, without exceptions.

## Resource and pass limits

- Program IDs 1–8 take vertex and fragment sources up to 16,384 bytes each. The renderer prepends `#version 300 es`. Use printable ASCII, tabs and line breaks. The profile forbids `#`, backslashes, embedded terminators and the tokens `for`, `while`, `do` anywhere in the input, including comments. The encoder refuses such a source too, so a host test of the application finds it before a renderer does. Compilation, linking and active uniform reflection must succeed.
- The allowed active uniforms are a `vec4 u[16]` array (shorter arrays are valid) and `sampler2D` or `sampler2DShadow` named `tex0` through `tex7`. No uniform blocks. Constants start at zero each frame. Replace a contiguous range with finite values. Match each active sampler with the corresponding entry in the draw texture list.
- Map IDs 1–16 store immutable BGRA8 texels. The maximum side is 8192, with at most 4,194,304 texels per map and 32 MiB of base levels in total. The encoder divides large maps into consecutive whole rows. Sampling is linear, with optional repeat and trilinear mipmaps.
- Mesh IDs 1–32 take interleaved little-endian float32 attributes. Use up to eight consecutive locations starting at zero, vertex attributes first and instance attributes second. Each attribute has 1–4 components. At most 65,535 vertices and 65,535 instances fit per mesh, subject to the packet limit. Empty instance data draws once. Optional little-endian u16 indices must be in range. Mesh zero generates a triangle from `gl_VertexID`.
- Off-screen target IDs 1–4 select RGBA8 with 24-bit depth or a 24-bit shadow depth texture with LEQUAL comparison. Each selection clears the target. Reuse its kind and dimensions within a frame. The maximum side is 4096, with at most 4,194,304 pixels per target and 48 MiB total at 8 or 4 bytes per pixel respectively. Sample a target only after selecting it earlier in the same frame and after switching away from it. Shadow inputs require shadow samplers.
- Select a target before drawing. Window draws use the stage viewport and scissor, preserve existing contents and have no depth attachment. Each frame needs at least one window draw. Mesh draws use triangles or points, optional LESS depth testing and optional premultiplied alpha blending. Triangle element counts must be multiples of three.
- Each frame allows up to 1024 commands, 64 target selections, 256 draws and 100,663,296 vertex or index references including instance multiplication. The renderer checks the complete pass list before drawing. Device resource limits can still cause allocation failure.

Each draw consumes the full selected area, even for small meshes. Each off-screen selection also consumes that area once for the clear. Window selection alone costs zero. The encoder and renderer allow at most 536,870,912 pixels per frame across all passes. Of those, at most 67,108,864 can be clears, mesh-zero draws or draws without depth testing combined. The limits bound submitted viewport area. Actual fragment counts, shader costs and completion time depend on geometry, programs and hardware.

## Packets for a card

A card takes the same packets without the rows of a Painter image: the 32-byte header, the payload, and zeros up to the next multiple of four bytes, at most 1 MiB. Each goes alone with request `SCENE` of `gpu_frames`, after one `BEGIN`. `osaiku_gpu_protocol::scene3d` reads and checks them as every renderer does.

## Sealed transport, version 1

This extension uses the existing Painter v1 image operation (6) on a sealed asset and statistics operation (10). The probe is a transparent 1 × 1 pixel at the origin with color tag `0x33443f01`, opacity 255, normal image mode. A compatible renderer returns `0x3341` in bits 48–63 of statistics word 3, the publication serial in bits 32–47 and the ordinary image cost in the low 32 bits. The serial increments modulo 65,536 on successful DONE with a recorded 3D frame. Discarding an unpublished frame does not advance it. The renderer keeps ordinary statistics for clients that have not opted in.

Each packet has color tag `0x33440001`, opacity 255, normal image mode, stage clip and the same top-left position as the stage. Its transport width is the smaller of 1024 and the unpadded byte length rounded up to words. Use the minimum whole row count and zero-fill the last row. Maximum sealed size is 1 MiB. All words are little-endian u32. The 32-byte header contains the four literal bytes `O3D1`, opcode, ID, four arguments and payload length in bytes excluding padding. Unused fields must be zero. Resources are scoped to the sealed owner, device and generation.

| Opcode | ID | Arguments | Payload |
| --- | --- | --- | --- |
| 1 | Program | Vertex bytes, fragment bytes, 0, 0 | Both sources in order, without terminators |
| 2 | Map | Width, height, first row, flags | Whole rows in upload order. Flags 1 and 2 enable repeat and mipmaps |
| 3 | Mesh | Vertex layout, instance layout, vertex count, instance count | Vertex bytes, instance bytes, then optional indices. Layouts pack component counts from the low nibble up |
| 4 | 0 | Wait (0 or 1), 0, 0, 0 | One pass list before DONE |

Pass list entries begin with a word identifying the command. Target entries are eight words `[1, slot, kind, width, height, 0, 0, 0]` with kinds 0 (window, all remaining fields zero), 1 (color and depth) and 2 (shadow). Constant entries start with `[2, first, count, 0]` followed by the float32 bits of each vec4. Draw entries are `[3, program, mesh, flags, slots0, slots1, 0, 0]`. Flags 1, 2 and 4 enable depth testing, premultiplied blending and points. The slot words pack eight byte IDs in sampler order. Zero is unbound, 1–16 select maps and 17–20 select targets 1–4.
