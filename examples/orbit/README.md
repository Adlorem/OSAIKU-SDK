# Orbit Studio

Edit two Julia sets in one window. Pick **Lagoon** or **Ember**, change the
shape, palette or zoom, and use Undo to swap the two most recent settings of
that document. **Export PNG** starts a 1920 × 1080 render. Switch tabs while
it runs or cancel it. A completed render opens the file picker. Dismiss the
picker there to cancel the save.

The editable documents are recipes. The PNG is a separate export. Both
recipes survive a restart at the last successful session write. Undo history,
unfinished renders, file permissions and tab selection are process-local.

## Following the work

- [model.rs](src/model.rs) gives each job a tab and revision. Undo advances the
  revision too. Only an edit to the source makes a render stale.
- [lib.rs](src/lib.rs) uses a worker for preview, one for export and one for the
  session. The window retries a refused submission. It keeps the last usable
  preview of the same tab while new pixels are being made.
- [art.rs](src/art.rs) writes a row at a time into a fallibly reserved PNG
  buffer. Cancellation stops the encoder. The window checks again before the
  picker opens, including the case where the result was already waiting.
- [session.rs](src/session.rs) validates the version, exact length and fields
  on load. One atomic private-data replacement covers both documents. If
  another edit arrives during a write, its recipe still needs saving. On
  failure the footer offers **Retry**. A failed read blocks editing to keep
  the only copy intact. Wait for the save to complete before closing the app.
- Two helpers are shared by source with [Paint](../paint/src). To start an
  independent project copy `files.rs` and `worker.rs` into `src`, remove
  their two path attributes and set the Cargo package fields and dependency
  paths as in [Writing an application](../../docs/writing-applications.md).

## Building from the SDK directory

```sh
cargo test --locked -p osaiku-orbit
cargo build --locked --release -p osaiku-orbit --features native \
  --target targets/x86_64-osaiku-user.json -Zjson-target-spec \
  -Zbuild-std=core,alloc,compiler_builtins -Zbuild-std-features=compiler-builtins-mem
```

[Exercise allocation and storage failures](../../docs/testkit-services.md)
before [running a signed package in the guest](../../docs/qemu-lab.md).
