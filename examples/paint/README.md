# SDK Paint

A small editor, and the example to start an application of your own from. It
paints, undoes, goes back to any line in a list, opens PNG, JPEG and BMP, saves PNG,
and brings back what was not saved when it ended.

Paint accepts files up to 64 MiB with at most 2048 pixels per side. It waits
for outstanding edits before deciding whether New or Open needs confirmation.
The example keeps its icons in `images()` and lends the canvas through `pictures()`.

[Writing an application](../../docs/writing-applications.md) goes through it.
Five of its modules know nothing of a drawing and are made to be copied:

| Module | What it does |
|---|---|
| `worker.rs` | gives a value to a thread and gets it back |
| `pictures.rs` | pictures that change while the window is open |
| `files.rs` | opens and saves what the person chooses in Files |
| `safety.rs` | a value in the private data that survives the end of the process |
| `view.rs` | a view with menus and long lists |

The rest is the application: `app.rs` is the window, `engine.rs` the worker with
the drawing, `painting.rs` the drawing itself, with ordinary tests.

From the SDK root:

```text
cargo test -p osaiku-paint
cargo build --release -p osaiku-paint --features native --target targets/x86_64-osaiku-user.json -Z build-std=core,alloc,compiler_builtins -Z build-std-features=compiler-builtins-mem -Z json-target-spec
python tools/icons.py examples/paint/icons examples/paint/src/icons.rs 20
```
