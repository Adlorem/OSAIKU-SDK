# For coding agents

To write or change a **program with a window**, read
[docs/writing-applications.md](docs/writing-applications.md) from beginning to end
before the first line of code. It is short, and the traps that cost the most time are
in it. Then open the example that is closest: [examples/window-hello](examples/window-hello)
for a small window, [examples/paint](examples/paint) for an editor or
[examples/orbit](examples/orbit) for independent documents and cancellation.

Do not read the other guides through. They are references of a thousand lines each, and
large parts of them are about the system. Search them for the element, the property or
the call that you need. Where a guide and a comment in the source differ, the source is
right.

How to work:

1. Make the project beside the SDK, not inside it. Change nothing in the SDK to make a
   program work. If something is missing there, say so.
2. Copy `worker.rs`, `pictures.rs`, `files.rs`, `safety.rs` and `view.rs` from the paint
   example where you need them. They are written for that and have their traps behind them.
3. Test with `osaiku-testkit`, save `desk.picture()` as PNG and look at it. Without that
   you do not know what the window looks like.
4. Build for the system early, not only at the end: `no_std` and the size of the state
   show there.
5. Try the bad days: cancel, a full disk, a USB stick, `crash`, a small window, another
   language.
6. [Simulate a memory budget and service failures](docs/testkit-services.md).
   The kit counts allocations in an instrumented host test. Check native
   behaviour in a [disposable OSAIKU guest](docs/qemu-lab.md) when a test
   image is available. Report separately what ran on the host and in the guest.
   Neither measures a physical graphics card or real hardware performance.

Never put a signing key into a repository or a package. Never go round the file picker:
the kernel refuses it, and the person would lose control over their files.

To change **the SDK itself**: format only what you have changed, run
`cargo test --features osaiku-ui/compiler` with `RUST_MIN_STACK=16777216`, build the
examples for the system, and keep the guides true.
