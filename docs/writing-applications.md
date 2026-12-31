# Writing an application

This is the whole way from an empty folder to a signed package, for a program with
a window. You need this SDK, the Rust toolchain that `rust-toolchain.toml` names
and Python 3.11 or later. You need no OSAIKU sources and no computer that runs
OSAIKU: the window can be run, tested and looked at on your own computer.

Three examples go with it. Start from the one that is closest to your program:

| Example | What it is |
|---|---|
| [window-hello](../examples/window-hello) | the smallest window: two buttons and a number |
| [paint](../examples/paint) | a small editor: workers, a picture that changes, menus, a long list, files, undo, a safety copy |
| [https-download](../examples/https-download) | a window that downloads a file from the internet |

The other guides are references. Look something up in them when you need it; the
[last chapter](#where-the-rest-is) says what stands where. Where one of them seems
to say something else than this page, the comments in the source decide, and the
difference is a mistake worth reporting.

## 1. A project

Your program is a crate of its own, beside the SDK. Everything goes into the
library, so that tests can reach it, and the program itself is a few lines.

```text
my-app/
  Cargo.toml   build.rs   package.toml   icon.svg
  .cargo/config.toml
  src/main.rs  src/lib.rs  ...
  ui/main.ui.html  ui/main.ui.css
  locales/en.toml  locales/pl.toml
  icons/*.svg
sdk/
```

```toml
# Cargo.toml
[package]
name = "my-app"
version = "0.1.0"
edition = "2021"

[features]
native = []

[dependencies]
osaiku-heap = { path = "../sdk/heap" }
osaiku-program = { path = "../sdk/program" } # files, workers, lists, fields
osaiku-runtime = { path = "../sdk/runtime" }
osaiku-ui = { path = "../sdk/ui", default-features = false }

[build-dependencies]
osaiku-build = { path = "../sdk/build" }

[dev-dependencies]
osaiku-testkit = { path = "../sdk/testkit" }

[[bin]]
name = "my-app"
path = "src/main.rs"
required-features = ["native"]
test = false
```

`src/main.rs` and `build.rs` are those of [paint](../examples/paint/src/main.rs)
with other names. `src/lib.rs` begins with

```rust
#![cfg_attr(target_os = "none", no_std)]
extern crate alloc;
```

so that it is `no_std` in the system and an ordinary library in tests. Copy
`rust-toolchain.toml` from the SDK as well. The build for the system has a long
line of options, so give it a name:

```toml
# .cargo/config.toml
[alias]
osaiku = "build --release --features native --target ../sdk/targets/x86_64-osaiku-user.json -Z json-target-spec -Z build-std=core,alloc,compiler_builtins -Z build-std-features=compiler-builtins-mem"
```

`cargo test` runs the tests on your computer and `cargo osaiku` builds the program
for the system, as `target/x86_64-osaiku-user/release/my-app`. That file does not
run on your own computer.

Crates from elsewhere work when they are `no_std` (with `alloc` if they need it)
and call no operating system. There is no libc and no file system. The processor counts
as a plain x86-64 with SSE2: the system does not keep the registers of AVX for a
program. Floating point works on every thread, but `core` lacks `sqrt`, `floor`, `sin`
and the like: take the crate `libm`.

### With the standard library

Many crates want `std`. [`tools/std_build.py`](../tools/std_build.py) builds a program
together with it, from the source that the toolchain brings
(`rustup component add rust-src llvm-tools`):

```text
python ../sdk/tools/std_build.py .         the program, stripped: target/osaiku/my-app
python ../sdk/tools/std_build.py . check   only compile it
```

- In `main.rs` the first line of `_start` is `threads::library::begin()`. It gives each
  thread its `thread_local!` variables, at most 16 KiB of them together.
- `build.rs` calls `osaiku_build::link()` as always. It knows which build it is.
- Memory, `Mutex`, `Condvar`, `Instant`, `SystemTime` in UTC, random numbers and
  `println!` into the log work. Files, the network, processes and `thread::spawn` answer
  with an error: files come from the person, threads from
  [`osaiku_runtime::threads`](#5-threads).
- The library has the allocator, so leave `osaiku-heap` out.
- The program grows by some hundred KiB, and a crate that asks the processor for AVX is
  told that there is none.
- A crate that needs a change of its own is described by a few lines of Python that import
  the tool: see its class `Port`. It also writes the licenses of all crates into one file.

## 2. How a window lives

You implement [`hosted::WindowApplication`](../runtime/src/hosted.rs) and `_start`
calls `hosted::run::<App>()`. The runtime owns the loop. It calls you on one
thread, the window thread, and draws what you return:

| Call | When | What to do |
|---|---|---|
| `new` | once, before the first frame | make the state, start loading |
| `event` | the person did something | change the state; `true` when the view is another one now |
| `poll` | every time before the window goes to sleep: after events, frames and the end of a task, and when the time of `poll_interval_us` is over | take results; `true` when the view is another one now |
| `render_for_viewport` | a frame is wanted | put the view together for this width and height |
| `images` | right after that | the built-in images that the view names |
| `pictures` | while the window draws a frame | lend it the pictures that can change |
| `submitted` | the frame was accepted | remember the window's identity: files are asked for in its name |
| `host_message` | Files opens a file with this program | see [files](#7-files) |
| `unsaved` | in every turn of the window | `true` while there is work that is in no file |
| `asked_to_close` | the person closes a window with unsaved work | ask in the window what is to happen to it |
| `closes` | in every turn of the window | `true` when that is settled and the window can go |
| `prepare_shutdown` | the computer stops or the person logs out, and there is unsaved work | `true` when nothing would be lost |

The rest have a useful default. Four rules follow from this:

- **Nothing on the window thread may take long.** While you compute, the window
  neither draws nor reacts. A few milliseconds are fine. More goes to a
  [worker](#5-threads).
- **Nothing is called while nothing happens.** The window sleeps until there is an
  event, a finished task or the time that `poll_interval_us` gave. It is a time
  from now, at most 200 ms, and `None` means that there is nothing to wait for.
  Return an interval only as long as you wait for something: an open window that
  polls forever drains the battery.
- **The application value is small.** It lives in a page of 4 KiB together with the
  runtime's own data. A larger one does not compile; `hosted::STATE_BYTES` is the
  room there is. Keep a `Box` in it.
- **The end comes without a word, unless you say that there is unsaved work.** When
  the person closes the window, the system ends the process, and `closing` may not
  get a turn. As long as `unsaved` is true it asks first, see
  [before the window closes](#before-the-window-closes). A power cut asks nobody:
  what is not to be lost has to be [kept while the person
  works](#8-data-of-your-own).

`new` may meet statics that have been used before, so keep state in the value and
not in statics. A static `TaskPool` is fine.

### Before the window closes

A program with work that is in no file says so, and everything else follows:

```rust
fn unsaved(&self) -> bool {
    self.revision != self.saved
}
/// The close button: the window stays and shows a question.
fn asked_to_close(&mut self) {
    self.asks = true;
}
/// True after "do not save", or as soon as the file is written.
fn closes(&self) -> bool {
    self.leaves && !self.unsaved()
}
/// The computer stops: a safety copy is enough, and nobody is asked.
fn prepare_shutdown(&mut self) -> bool {
    self.copy_now();
    self.is_safe()
}
```

- `prepare_shutdown` is asked again for up to five seconds after `false`, so that
  a safety copy has time to be written. If the answer is `false` even then, the
  computer stays on, and the person is told to save first. The same goes for
  logging out.
- No program can keep its window. One that does not look at the question for three
  seconds loses it with the next press on the close button, and three presses within
  ten seconds close every window. One that does not answer at all is not waited for
  when the computer stops.
- [paint](../examples/paint) does all of this. In a test, `Desk::press_close`,
  `Desk::has_closed` and `Desk::may_shut_down` play the person.

## 3. The view

A window is an HTML-like file and a CSS-like one, compiled by `build.rs`. They hold
a small, fixed part of both languages, and a mistake ends the build with its place.
Everything that the program changes is a *binding*: `bind:text="name"`,
`bind:hidden`, `bind:selected`, `bind:disabled`, `bind:value`. The program answers
for each name with a [`Value`](../ui/src/lib.rs):

```html
<main id="root">
  <p id="count" bind:text="count">0</p>
  <button class="action action-primary" id="more" action="more" bind:text="l10n.com.example.my-app.more">More</button>
</main>
```

```rust
static VIEW: PackagedView = PackagedView::new();

impl Bindings for Model {
    fn get(&self, name: u32) -> Option<Value<'_>> {
        (name == symbol("count")).then_some(Value::Text(self.count.as_str()))
    }
}
// In render_for_viewport:
VIEW.encode(TEMPLATE, &messages::DOMAIN.localized(&model), focus, bytes)
```

Names are numbers at run time: `symbol("count")` is a `const fn`. A press on an
element with `action="more"` arrives as an `Event` with `kind == input::ACTIVATE`
and `action == symbol("more")`.

What to know before you draw the first window:

- **Use what is there.** [`controls.css`](../ui/src/controls.css) applies to every
  view. It has the look of the system for buttons, fields, sliders and switches, and
  classes for the rest: `action`, `action-primary`, `action-toggle`, `toolbar`,
  `menu-bar`, `card`, `panel`, `chip`, `status-bar`, `tab-strip`, `search-box`,
  `list-row`. Your own file is then mostly layout. A password has
  [a field of its own](ui-v1.md#password-field) with an eye that shows it.
- **A button with an icon** has `src`, and `icon-only` when its word is not to be seen.
  Keep the label for people who cannot see the icon, as in
  `<button class="action action-square action-quiet" id="undo" action="undo" src="tint-undo" icon-only>Undo</button>`.
- **Colours** are `theme(name)`, which follows the desktop's palette and accent, or
  hex. Names such as `red` are refused. The usual ones are `text`, `muted`, `soft`,
  `surface`, `content`, `card`, `line`, `selected`, `accent`, `accent-fill` and
  `danger`; [theme.rs](../ui/src/theme.rs) has all.
- **Text sizes** are names too: `text(body)`, `text(note)`, `text(heading)`,
  [and so on](ui-v1.md#text-sizes). They grow when the person wants larger text.
- **Layout** is `display: flex` in rows and columns. `flex-grow: 1` takes what is
  left, `flex-shrink: 1` gives way, `width: fit-content` is as wide as the text.
  There are no margins and no positions; use `gap`, `padding` and empty elements that
  grow. The [list of properties](ui-v1.md#styles-and-layout) is complete. What differs
  most from CSS: `padding` is one number for all sides, and a clear border
  (`border-width: 0 8px; border-color: #00000000`) makes room on some. A height is
  never a percentage; `align-items: stretch` on the row does that. An element that
  grows in a row has no `width` at all. There is no `display: none`: hide with
  `bind:hidden`, also when the window is narrow, by the width that
  `render_for_viewport` gives you. `@media (max-width: 560px)` changes sizes.
- **Text is one line** and is cut where the room ends. With `text-wrap: wrap` and
  `height: auto` a `<p>` gets as many lines as its width needs.
- **Limits**: 256 elements, 24 levels, 8 KiB of text in a view and 256 bytes in one
  element. Of a [long list](#long-lists) only the rows that are seen count.
- **A view beyond a limit is refused as a whole.** The person goes on seeing the last
  good frame, so the window looks dead, and the log says `application.present
  declined`. The [kit](#10-trying-it-on-your-own-computer) ends the test instead.
- **`overflow: auto` draws a scroll bar and moves nothing.** An `input::SCROLL` event
  brings the new position. Remember it, and set `scroll_y` of that node in the bound
  document before the next layout. This needs `Document`, not `PackagedView`.
- **The mouse wheel** presses the control with the action `wheel-up` or
  `wheel-down`, wherever in the window the pointer is. Without such a control it does
  nothing, also over a list. The control has to be seen: when there is no button for
  it, use two pictures of one pixel in the colour behind them, as paint does. With Shift
  it is `wheel-left` or `wheel-right`, with Ctrl the command `zoom-in` or `zoom-out`. A
  step comes without a place.
- **The right button** is an `input::CONTEXT` event of the element with `context-menu`
  under the pointer, with the place in `event.image_position()`. Open a menu there. Give
  the same menu a key, such as Shift+F10. The middle button does nothing.
- **The focus** is yours to remember. An `input::FOCUS` event names the element;
  give it to `encode` as the focus of the next frame. Pressing a control does not move
  it by itself.
- **A slider** has values from 0 to 10000: `Value::Percent(Some(v))` in,
  `event.value` of an `input::VALUE` event out. Nothing says that it was let go, so
  put changes of the same value that follow each other into one step of undo.
- **Choosing a colour**: [`color_field`](../ui/src/color_field.rs) draws the field and
  finds the colour under the pointer. Its comment has the whole code for it.

`PackagedView` is enough for a window without menus and lists. With them, or when you
must know how large an element has become, use
[`osaiku_program::view::View`](../program/src/view.rs): it binds, lays out, and then
lets you look.

### Copy and paste

Fields and text areas do it with plain text themselves. A program that has formatted text
or pictures uses [`Clip`](../program/src/clip.rs):

```rust
// After Ctrl+C or Ctrl+X, or a press on a control with the action `copy` or `cut`
Clip { text, html, picture: Vec::new() }.copy()?;
// After Ctrl+V, or a press on a control with the action `paste` or `paste-special`
let clip = Clip::paste(&[Form::Text, Form::Html])?; // only what the program can use
```

The system allows it once for each press, see [the reference](ui-v1.md#clipboard).

### Lines that are written in

[`Field`](../program/src/field.rs) is a `ui-text-area` of one line with a caret, a
selection and the clipboard. Give it the events of its element, and draw it with
`View::write_field`, which keeps the caret in sight:

```rust
self.name = Field::new(symbol("name"), &old, 64).chosen(); // the whole text is selected

if event.element == self.name.id && self.name.event(event) {
    self.rename(self.name.text()); // the text is another one now
}
view.write_field(&mut w.name, w.focus == w.name.id)?; // after `arrange`
```

`.secret()` shows dots and never copies. What Enter, Escape and Tab do is yours: they
arrive as `input::EDIT` events, and `Field` leaves them alone.

### Long lists

A `ui-virtual-list` has one row in the markup, and the program is asked only for the
rows that are seen. In paint it is the list of lines beside the canvas:

```html
<ui-virtual-list id="lines" source="lines" item-height="32" overscan="2">
  <template>
    <button class="line" id="line" action="line" bind:text="line-name" bind:selected="line-on"></button>
  </template>
</ui-virtual-list>
```

```rust
view.bind(w, m::DOMAIN)?;
view.list(List { id: symbol("lines"), total, scroll, height: None })?;
view.arrange((width, height))?;
let rows = view.rows(symbol("lines"))?; // which ones are seen: get their texts ready
w.scroll = rows.scroll;             // never beyond the end
view.encode(&w.menu, w, w.focus, None, bytes)

impl Items for Window {             // for a row what `Bindings` is for the view
    fn get(&self, source: u32, row: u32, name: u32) -> Option<Value<'_>> { ... }
}
```

- **The order is fixed**: values, length and scroll position, layout, rows, and
  `encode` does the rest: focus, layout again, menus.
- **A row is recognized by its name.** The element `line` of row 7 has the id
  `item_id(symbol("lines"), symbol("line"), 7)`. `Window::go_to` in
  [app.rs](../examples/paint/src/app.rs) finds the row that was pressed. What that row
  means is what the *last frame* showed there, which can be older than your data.
- **Scrolling is yours**: `input::SCROLL` has the new position in pixels, the wheel
  adds a few rows, and `Rows::reveal` brings a chosen row into sight. An element with
  `overflow: auto` that is no list is moved by `View::scroll`.
- **Count the elements** at the height of a large screen. With rows of 32 pixels,
  2160 pixels show about 65 of them, and every element in a row counts each time.
  One or two in a row are safe; with more, make the rows higher or the list shorter
  than the window. A list ends at 1,048,576 pixels, which are 32,768 such rows, so
  set a limit of your own below that.

### Menus and keys

The markup has the titles and one hidden pattern for all menus. The entries come
from the program each time a menu is open: implement `menu::Tree`, keep a
`menu::State`, give it every event first and act on `Outcome::Command`. The model is
[app.rs](../examples/paint/src/app.rs), the reference is
[Menu bar and command keys](ui-v1.md#menu-bar-and-command-keys).

The keys of a command belong to its action. A control or an entry with the action
`undo` gets Ctrl+Z, `save` gets Ctrl+S, also while the menu is closed. The text
given to `keys` is only what the menu shows. An entry that is off (`when(false)`)
takes no key. The names are in `input::COMMANDS`, together with `save`, `save-as`
and `open`. Delete and Ctrl+A belong to `delete-selection` and `select-all` while no
text is being written. A package whose view has menus needs the window protocol 1.3, see
[the package](#11-the-package).

A menu can open at a place instead of a title: `View::encode` takes it as `at`, after an
`input::CONTEXT` event for example. The icon of an entry has the colour of the text when
its name starts with `tint-`, and colours of its own otherwise.

An image with `key-input` gets the keys that nothing else wants, as `input::KEY` events:
see [the reference](ui-v1.md). With `key-input="all"` these include Enter, Page Up, Page
Down and the function keys together with Shift, Ctrl and Alt, and Tab while nothing in the
window has the focus.

## 4. Memory

`osaiku_heap::Heap` as the global allocator gives you `Box`, `Vec` and `String`, on
any thread. `memory_bytes` in the package is a limit: nothing is set aside, and
nothing beyond it is given. When it is reached, `Vec::push` ends the program. Ask
with `try_reserve_exact` for whatever can be large, and tell the person when there
is not enough.

The stack of the window thread has 16 KiB unless the package says `stack_bytes`. A
bound view and its layout do not fit there by value, so keep them in a `Box` or a
static, and ask for 262144 when you put views together as paint does. A worker of a
`TaskPool` has 64 KiB, or what its second number says: `TaskPool<1, MAX_STACK_BYTES>`
has 1 MiB, the most there is. Large arrays belong on the heap:
`vec![0; n].into_boxed_slice()`, since `Box::new([0; n])` may build them on the
stack first.

## 5. Threads

`TaskPool<N>` in a static runs tasks on up to N threads of its own.
`try_submit(&'static data, function)` starts one and **its end wakes the window**,
whose `poll` then looks for the result. For progress, call `own::wake_window()`, end the
task and start the next one, or let the window poll while the work runs.

`try_submit` answers with an error while all threads are busy, and there may be
fewer than N: on a computer with two processors it is one. The work is then still
yours. Ask again a little later through `poll_interval_us`, and never do it on the
window thread instead. `threads` in the package counts the window thread as well.

The hard part is who owns the data. The pattern that needs no locks: the document
belongs to a worker, the window keeps only what a frame needs, and the value travels
between them. That is [`osaiku_program::worker::Worker`](../program/src/worker.rs):

```rust
engine: Worker<Engine>,                       // Worker::new(engine, Engine::work)

if let Some(engine) = self.engine.value() {   // it is here, no task runs
    engine.jobs.append(&mut self.jobs);
    self.refused = !self.engine.start(&POOL); // away until the task ends
}
if self.engine.returned() { ... }             // in poll: once after each task
```

What the person does meanwhile waits in `jobs` at the window. So events are never
lost, and a slow computer shows fewer steps in between.

**A thread that stays.** An engine that is ported with its own state, or that needs more
stack than the window has, can live on an
[`OwnThread`](../runtime/src/threads/own.rs): `start` it once with the size of its stack,
`wake` it when there is work, and let it call `own::sleep()` when there is none and
`own::wake_window()` when the window has something to look at. Between them goes whatever
queue you like. The window never waits for its lock while the engine computes.

**One large picture on several threads.** Inside a task, `for_each_chunk_mut` divides
a slice among the free threads of a pool, of the same one too, and its own:

```rust
// Whole rows, and no fewer than 16 of them for a thread. Returns when all are done.
let done = POOL.for_each_chunk_mut(&mut pixels, width, 16, |first, rows| {
    for (y, row) in (first..).zip(rows.chunks_exact_mut(width)) {
        draw_row(y, row);
    }
});
```

With no thread free it does everything itself, so give the pool a few more than you
have workers, and count them in `threads`. On the window thread it is refused and
nothing has been drawn: the window may not wait for others. The kit refuses it there
too, but does the parts one after the other.

## 6. Pictures

A picture in a view is `<ui-icon src="NAME">`. For built-in pictures, `images()`
gives an `ImageSet` with the same picture at one or more sizes, straight ARGB,
alpha in the top byte. Nothing is scaled when it is drawn. The largest size that
fits into the element is shown in its middle, and when none fits, a plain square. A
picture that is to fill its element therefore has to be made for it: ask
[`View::room`](../program/src/view.rs) after the layout.

**Icons** are made by `tools/icons.py` from SVG files into a Rust table:

```text
python ../sdk/tools/icons.py icons src/icons.rs 20
```

Names that start with `tint-` are drawn in the element's `color` and so follow the
palette. The tool needs `pip install pillow` and `cargo install resvg`. The entries
of menus have a set of their own, `menu::icons::after(&ICONS)` joins both.

A PNG can stand in for an SVG, or the other way round. For example, alongside
`save.png` you can put `save@20.svg` for the 20-pixel version.

**Pictures that change** belong to the window. Keep `images()` for the static
icons and use `pictures()` for your own buffers, which
[`osaiku_program::pictures::Pictures`](../program/src/pictures.rs) keeps by their names.
Call `show(index, size, pixels)` when a worker brings a frame, and `crop` or `fit` when
the window has another size and the new frame is not there yet. The window lends the
pixels to the scene for one frame. It can reuse the previous buffer when `show` gives it
back.

```rust
fn pictures(&self) -> Option<&dyn osaiku_ui::image::PictureSource> {
    Some(&self.window.pictures)
}
```

- A name that starts with `picture-` is for an opaque picture, such as a photo or a
  canvas. Its clear pixels become black. Give a picture with clear parts another name.
- Answer `true` in `prefer_shared_surface` when the picture is most of the window.
- `image_damage` can say which part has changed, for a large picture in which little
  does.
- With `action` and `drag-pointer` the element reports presses and drags with
  positions inside the *element*, `event.image_position()`. The picture stands in its
  middle. Drags can skip points, so draw a line from the last one. `IMAGE_CANCEL`
  ends a drag that must leave no trace.
- An element grows with the person's text size and a picture does not. For a control
  that is a picture, such as `color_field`, put `text-size-adjust: none` on it.

`osaiku-image` reads PNG, JPEG and BMP and writes PNG, row by row, without needing
the whole file in memory. Each decoder has working memory of some hundred KiB:
`Box` it. Other formats have to come with your program.

### Fonts

Controls are drawn with the font of the system. For text that belongs to the person's
work, such as a caption in a picture, there are also the fonts that an administrator
has added in Settings. No permission is needed for them.

```rust
let mut fonts = fonts::Catalogue::EMPTY; // osaiku_runtime::fonts
fonts.refresh(); // again whenever the list opens
for entry in fonts.typefaces() {
    list.push(entry.typeface()); // "Lato", "Lato Light"
}
// On a worker: this waits for the disk.
let entry = fonts.face("Lato", bold, italic).ok_or(Missing)?;
let file = fonts::load(entry)?;
let font = osaiku_font::Font::parse(file.bytes()).ok_or(Damaged)?;
```

- `refresh` returns true only after a complete new list has been read. If reading
  fails or the list keeps changing, you can still use the previous list and try again.
- Family and style lookup ignores case, including Polish letters. Allow
  `fonts::MAX_TYPEFACE_BYTES` bytes of UTF-8 for a name with its variant.
- `face` gives the closest file there is. When `entry.bold()` or `entry.italic()` is not
  what you asked for, make the letters thicker or slanted: `Look` in `osaiku-font` does.
- In a document keep the name, never `entry.id`. A font can be gone the next time: draw
  the text with another one, say so, and keep the name.
- A loaded font stays usable after an administrator has removed it.
- A file can have 32 MiB. Load only what is used, and count it into `memory_bytes`.
  `fonts::read` gives a part, for a program that needs one table of many fonts.
- Letters do not join, so Arabic and Devanagari are not drawn as they should be.
- An editor whose whole text is in such a font does not draw it itself. The
  `osaiku-letters` crate gives the letters to a `ui-text-area`:
  [Letters of another font](ui-v1.md#letters-of-another-font).

For a text in a picture that the program draws itself,
[`osaiku_program::text`](../program/src/text.rs) does all of the above. `Letters` finds a
font of the computer, makes bold and slanted letters where there are none, and has the
letters of the windows for a computer without any fonts. `Layout` breaks the text into
lines, with different letters in it, and knows where its caret and its selection are:

```rust
let mut letters = Letters::default(); // keep it: it remembers what it has drawn
letters.refresh();
let face = letters.face("Lato", 24.0, bold, italic).unwrap_or(Face::system(24));
let layout = Layout::new(&mut letters, text, &[(0, face)], room, Side::Middle);
letters.draw(&mut Picture { pixels, width }, (x, y), &layout, |_byte| 0xff20_2020);
let byte = layout.at(press); // and layout.caret(byte), layout.boxes(chosen)
```

A program that measures and draws its letters in its own way, like GridCraft, still uses
`Layout`: it implements `Measure` for them.

In tests `computer.add_font("Lato", "Bold", &osaiku_testkit::font("Lato", "Bold", 700))`
adds one, and `remove_font` takes it away. A test without a window keeps
`let _running = computer.run();`, so that this computer answers the program.

## 7. Files

There are no paths. The program asks, the system opens Files, the person chooses,
and the program gets a **scope**: a number that means the right to that one file as
long as the window is open. [`osaiku_program::files::Files`](../program/src/files.rs)
does all of the following without blocking; the protocol under it is
[the file picker](application-packages.md#protected-file-picker-a5).

```rust
files: Files::new(64 << 20, "Drawing.png"),  // the largest file, a name without one

self.files.open();                       // or save(scope, name, bytes), save_as(name, bytes)
// in poll:
match self.files.poll(now_ms) {
    Some(Done::Opened { name, bytes, scope }) => ...
    Some(Done::Saved { name, scope }) => ...
    Some(Done::Cancelled) => ...
    Some(Done::Failed(trouble, scope)) => ...
    None => {}                           // also use files.interval_us()
}
```

What it takes care of, and what you must know to change it:

- Pick a file size limit that leaves room for the old document and decoding.
  Paint reads up to 64 MiB per file within a 256 MiB budget. It also checks
  whether the allocation succeeds before it reads the first block.
- Nothing wakes the window after a choice, so it asks ten times a second.
- A scope belongs to a window. Pass every `submitted` on to `window`.
- The scope of a file that was opened or saved is yours to place. Keep it with its
  document: `save` replaces that file and gives the scope back with its answer, also
  with an error. `release` gives up one that is not needed any more.
  **Release an export**: if the document adopts the PNG that was exported from it, the
  next Ctrl+S writes the document over that picture.
- A file on a USB stick is opened and saved like any other. The last part of a longer
  one is answered with BUSY until the system has read the whole file back, about as
  long as it took to write. `Files` sends it again by itself. The stick can be pulled
  out at any time before that, and the old file is still there.
- Some files can only be read: those on NTFS and ext volumes, on a disk where the
  person has not allowed writing, and with the FAT attribute for it. A scope that was
  opened for reading and writing loses the second right there, and the first save has
  to ask for a place.
- The person can choose an existing name for `save_as`. The system asks whether to
  replace it. After the first save the scope is an ordinary one for writing, so the
  next saves need no question.
- Saving is whole or not at all. Until the last part is written everybody sees the
  old file, also after a power cut.
- When someone else has changed the file, the answer is `STALE`. The program must not
  write over it silently; paint asks for a place again.
- `BUSY` means that the store is in use: try the same call again for a while. That is
  safe for every operation.

The numbers in `Reply::status` are those of `packages::status`:

| Status | Name | Meaning here |
|---|---|---|
| 0 | `OK` | done |
| 1 | `BUSY` | still choosing, or in use: ask again |
| 2 | `STALE` | cancelled, changed by someone else, or gone |
| 3 | `DENIED` | the package has no permission, or the file is only for reading |
| 4 | `UNAVAILABLE` | there is no such thing now |
| 5 | `FAILED` | an error of the disk or of the request |
| 6 | `END` | a list has ended |
| 7 | `picker::NO_SPACE` | the disk is full; the old file stays |

To be offered in Files for a kind of file, list the endings under `[opens]` in the
package and answer `host_message`; `Files::host_message` does it. Refuse while there
are changes that would be lost, including work queued or still running. In paint,
New and Open wait for the worker's latest revision before asking about changes.
Only show a successful save while the file contains the current revision.
Keep the file operation busy during decoding, password prompts and encoding,
including the gaps before and after the transfer. Hand the destination scope
to a save before starting the encoder. On failure return it to the document
or release it if the document has closed.

### Addresses

No program starts another one. For an address of the web, such as a link in a
document, there is one way out:

```rust
osaiku_runtime::address::open("https://example.com/a")   // after a press in the window
```

The system shows the address and the browsers, and the person chooses one or takes
it back. They are asked every time, because an address can carry data out of your
program. `Err` means that nobody was asked: it is no address of the web, there is no
browser, or another address is on its way. Offer to copy the address then.

A browser lists `https` under `[opens]` in its package, which stands for `http` as
well. `host_message` gets an `address::Offer`. `take` gives the address once, and
`answer` says whether you open it.

## 8. Data of your own

Settings and safety copies go to the *private data* of the program, which nobody
else reads and which needs no permission: up to 64 files of up to 4 MiB, together
4 MiB unless the package says `private_data_bytes` (up to 256 MiB). Writing replaces
a whole file at once, so a power cut leaves the old or the new one.

```rust
private_data::replace_with(1, b"settings", &bytes, private_data::exchange_patiently)
```

- The calls wait for the disk, so they belong on a worker.
- Only one of them may be under way in the whole program. Let one worker do all.
- Reading a file that is not there answers `UNAVAILABLE`; that is every first start.
  Reading at its end answers `OK` with length 0.
- Files cannot be deleted. Replace one with an empty one to get its room back.
- `BUSY` that stays after `exchange_patiently` means that the limit is reached: too
  many bytes, or a 65th name.

An editor keeps a **safety copy**: two seconds after a change, also while the person
goes on, and not only when they pause. After a normal save it is emptied. At the
start the program looks for one, opens it and says so.
[`osaiku_program::safety`](../program/src/safety.rs) keeps one copy for each document,
and a power cut between two writes does no harm. Its `Keeper` goes into a `Worker`:

- `Task::Look` finds the copies of an earlier run. An empty list means there are none.
  After one retry a failure is `Care::ReadFailed`: show a warning and let the person
  save to a file. The keeper refuses to write until a `Look` works. A single copy that
  cannot be read comes with its error, and does not stop the others.
- `Task::Keep` gets the whole list of documents with unsaved work, each with new bytes
  or `Data::Same`. What is not in the list is dropped, so an empty one means that all
  work is in files. The answer names the documents that have no new copy, for example
  because there was no room. They keep the last one, and the others are safe.

When upgrading an application that used the previous single copy, start with
`Keeper::with_legacy(b"")` for a raw file. For a list written with the former
`append_document`, pass the exact header your application wrote before the first
title. The first successful lookup publishes all documents together before retiring
the old copy. An existing index, even an empty one, takes precedence.

All copies together have up to 252 MiB, and `private_data_bytes` needs room for all of
them, once more for the largest one, and 64 KiB. `Window::protect` in
[app.rs](../examples/paint/src/app.rs) decides when. With several documents a `Shelf`
says which of them have changed since their last copy, and keeps the copies that
nobody has opened yet, such as one with a password.

## 9. Languages

`locales/en.toml` has the texts with a key each, `locales/pl.toml` and the like the
translations. The program has only the English texts in it. The system reads the chosen
language from your package, so every file has to be there as the resource
`locale.<tag>`. A text without a translation is shown in English.
`osaiku_build::languages(id)` makes Rust of the English texts and checks the other
files. A key is one of two things, by its name:

- `msg.save-as` becomes the constant `messages::SAVE_AS` for the program: `.text()`
  is the text now, `.write(&mut out, &[format_args!(...)])` fills `{0}`, `{1}`;
- every other key, such as `menu.file`, is for a view:
  `bind:text="l10n.<package id>.menu.file"`, with
  `messages::DOMAIN.localized(&model)` given to the encoder.

A noun after a number has its forms in one message, `"file|files"`, and
`osaiku_ui::language::count_noun(n, messages::FILES)` takes the right one.
[The languages and their forms](native-runtime.md#following-the-system-language).

A text needed in both places needs two keys. `app.name` is the name of the program
on the desktop. The person can change the language while the window is open. The
runtime asks for a new frame; only texts that you have stored need `language_changed`.

The size of the text changes in the same way. Views follow on their own, and the
window grows with them where the screen has room. `text_size_changed` is for what you
have measured and kept: the lines of a text, or where a list has scrolled to.

The palette changes in the same way, and `theme` tells you when you draw pictures
that should match it.

## 10. Trying it on your own computer

`osaiku-testkit` runs your application without the system: the same code, the same
layout and the same drawing, with a computer around it that a test controls.

```rust
use osaiku_testkit::{Asked, Computer, Desk};

#[test]
fn the_drawing_can_be_saved() {
    let computer = Computer::for_package(include_str!("../package.toml"));
    let mut desk = Desk::<MyApp>::on(&computer, 1000, 720);
    let (x, y) = desk.middle("canvas");
    desk.drag(&[(x - 100, y), (x + 100, y)]);
    desk.command("save");
    assert_eq!(computer.asked(), Some(Asked::Save { name: "Drawing.png".into() }));
    desk.save_as("cat.png");
    assert!(computer.file("cat.png").is_some());
    desk.picture().save("target/window.png"); // look at it
}
```

- **Look at the picture** after every change of the view. It is what a person would
  see, pixel by pixel.
- `click`, `context` (the right button), `drag`, `wheel`, `key`, `command`, `type_text`,
  `choose` (from a menu), `hold` (Shift, Ctrl, Alt), `resize`, `dress` (palette),
  `speak` (language) and `enlarge` (text size) are what a person does.
  `desk.speak(osaiku_testkit::translation("com.example.paint", "pl"))` takes the
  Polish texts from `locales/pl.toml`.
  `text`, `state`, `place`, `shown`, `entries` and `picture` are what they see.
- In a list, `lines[3].line` is the element `line` of the fourth row:
  `desk.click("lines[3].line")`.
- `press`, `move_to` and `release` are for what happens in the middle of a drag, and
  `lose_pointer` takes the pointer away there.
- `choose_file`, `choose_usb_file`, `choose_read_only_file`, `save_as`, `save_on_usb`
  and `cancel_file` answer the Files window. `Computer::asked_address` says which
  address your program wants to have opened, and `hand_over_address` gives one to a
  browser. `hand_over` offers a file from there. It returns false when read
  permission is missing, no scope is free, or the window refuses the file.
- `fill_disk`, a missing permission in the package, `put_file` over a file in use and
  `crash` are the bad days. `crash` returns the computer: open another `Desk` on it
  and see what comes back.
- Time stands still. `advance(ms)` lets it pass.

Run `cargo test --release` as well for the actual worker stack size. Use
[Metered](testkit-services.md) for a shared budget on heap allocations and
private mappings, and script service replies and failures. The kit cannot
show native speed, all process memory charges, `stack_bytes` or GPU drawing.
[Orbit Studio](../examples/orbit) carries a revision per tab through
background work, cancels exports and restores both documents after a restart.
[Run the package in QEMU](qemu-lab.md) for installation and native interaction.

Put the logic that has nothing to do with a window into modules with plain tests, as
[painting.rs](../examples/paint/src/painting.rs) does.

In the system a panic is seen by nobody. Write it to the log as `main.rs` of paint
does. `log_write` is also the way to say why something failed. Never log what the
person has written.

## 11. The package

`package.toml` says what the program is and what it needs. Start from
[the one of paint](../examples/paint/package.toml).

| Field | What to write |
|---|---|
| `id` | your own domain backwards, for ever the same: the private data belong to it and to your key |
| `release` | a number that grows with every package you give away |
| `sdk`, `epoch` | as in the example |
| `memory_bytes` | the most the program may use, with some room; not set aside |
| `io_bytes` | 65536 |
| `stack_bytes` | the stack of the window thread, 16 KiB when left out, at most 1 MiB |
| `private_data_bytes` | 4 MiB when left out |
| `threads` | the window thread and those of your pools, at most 63 |
| `instances` | 1 unless two windows can share the private data |
| `permissions` | the sum of the bits below |

Ask only for what you use: the person sees the list before the installation.

| Bit | Value | Allows |
|---|---|---|
| 0 | 1 | reading files that the person chooses |
| 1 | 2 | writing files that the person chooses |
| 4 | 16 | [drawing with the graphics card](gpu-3d.md); a normal window needs no bit |
| 7 | 128 | the other pictures in the folder of a chosen one |
| 8 | 256 | memory for machine code made at run time |
| 9 | 512 | [asking for connections](network-service-v1.md) to the internet |
| 13, 14 | 8192, 16384 | answering an agent's questions about the window, and taking changes |
| 15 | 32768 | connections without a limit of time, with bit 9 |
| 16 | 65536 | notifications |

The others are for programs that manage the computer;
[`permission`](../package/src/application.rs) has all of them with comments.

`protocols` names the interfaces that the system must have, and an older system then
refuses the package instead of running it wrongly:

| Id | For | Version |
|---|---|---|
| 1 | every program | 1.1 with `stack_bytes` |
| 2 | every window | 1.0; 1.1 with `window_buffer::PrivateBytes`, 1.2 with `ui-ring`, 1.3 with menus, 1.4 with `drag-pointer` on a `ui-text-area`, 1.5 with `context-menu`, `key-input="all"`, `src` on a button, `text-wrap: wrap` and the wheel sideways, 1.6 with Tab in a picture |
| 3 | chosen files | 1.1 with `SIZE`, 1.3 with `END` |
| 7 | private data | 1.1 with files above 4 KiB |
| 10 | the internet | 1.0 |

Nothing checks that this list is complete. A version that is too low only means that a
system from before the feature takes the package and fails later. `NO_SPACE` needs no
entry: a system from before 1.3 says `FAILED` instead.

The icon is an SVG of its own without text, scripts or links. Every language that you
ship is a resource named `locale.<tag>`.

Building and signing, from the SDK's folder. `new-key` is for the first time only: the
[seed](application-packages.md#tools) signs every later version of your program, so
keep it in a safe place outside of every repository, and never give it away.
Choose two different files. The `.osakey` extension is reserved for the public key.

```text
pip install -r tools/requirements-package.txt
python tools/package.py new-key --key /private/publisher.seed --public-key publisher.osakey
cargo build -p osaiku-package --example package-check
python tools/package.py --checker target/debug/examples/package-check pack ../my-app/package.toml --executable ../my-app/target/x86_64-osaiku-user/release/my-app --key /private/publisher.seed --output my-app.osapp
python tools/package.py --checker target/debug/examples/package-check inspect my-app.osapp
```

The person installs it with Package Manager from a file. The first time they also
approve your public key, the `.osakey` file, by comparing its fingerprint with the one
that `new-key` printed and that you publish.

## 12. Before you call it finished

- The window at its smallest and its largest, in both palettes and with large text. It
  opens at 70 % of the screen and can fill it. On a screen of 1024 x 768 it can be made
  as small as 341 x 227 pixels with its title bar, on 1920 x 1080 as 480 x 320. Contents
  of 320 x 180 and of 3840 x 2160 cover all of it.
- Everything with the keyboard alone, and every icon button with a word.
- A file that is damaged, too large, on a USB stick, changed by another program; a
  full disk; the Files window closed without a choice.
- `crash` in the middle of the work, and what comes back.
- `cargo test --release`, `cargo osaiku` without warnings, and `inspect` of the
  package.
- One known trap of this toolchain: a function that stores the result of a comparison
  and also returns it can lose it in an optimized build. Return early instead.

## Where the rest is

For programs with a window:

| Guide | What is in it |
|---|---|
| [ui-v1.md](ui-v1.md) | every element, property, state and event; lists, tabs, trees, text areas, charts |
| [tooltips.md](tooltips.md) | help at an element |
| [application-packages.md](application-packages.md) | the package in every detail, private data, file picker, notifications, questions of an agent |
| [native-runtime.md](native-runtime.md) | the hosted window, languages, memory, threads, libraries in a package |
| [https-downloads.md](https-downloads.md), [network-service-v1.md](network-service-v1.md) | the internet |
| [gpu-3d.md](gpu-3d.md) | scenes drawn by the graphics card |
| [report-contracts.md](report-contracts.md), [report-host.md](report-host.md) | windows made of checked reports |

Modules of `osaiku_runtime` for programs: `hosted`, `packaged`, `threads`, `picker`,
`private_data`, `private_memory`, `image_buffer`, `clipboard`, `pointer`,
`notifications`, `wall_clock`, `language`, `launch`, `opens`, `audio`, `network`,
`questions`, `gpu_3d`, and at the root `monotonic_ms`, `log_write` and
`process_exit`.

Leave alone, unless you write a part of the system: `lifecycle`, `session`,
`surface`, `window`, `files`, `file_browser`, `file_manager`, `package_service`,
`gpu_compositor`, `bcs`, `raw` and the guides on drivers. The kernel refuses their
calls to installed programs, and the hosted window already does what you would look
for there.
