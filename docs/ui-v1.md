# Experimental UI format (wire major 11)

This is the reference of the view format: elements, properties, states and events.
To write a program, begin with [Writing an application](writing-applications.md).

`osaiku-ui` 0.1.0 has no OS-source or third-party dependency. The runtime part is
`no_std` without an allocator. Feature `compiler` adds the parser for build scripts,
which needs `alloc`.

## Authoring

An actionable image may opt in to passive pointer tracking with the boolean
attribute `track-pointer`, for example
`<ui-icon id="drawing" src="bitmap" action="inspect" track-pointer></ui-icon>`.
The focused window receives `IMAGE_ENTER` and `IMAGE_MOVE` positions relative to
the image content through `Event::image_position`. `IMAGE_LEAVE` has no position.
Only consecutive moves to the same target, element and revision coalesce.
Tracking uses the presented hit regions and does not activate the element,
capture the pointer or require repaint. Ordinary images keep the press and
release contract. This optional state bit requires a host with image tracking
support. Older hosts reject a document containing the new bit.

An image can independently opt in to primary-button dragging.

```html
<ui-icon id="drawing" src="bitmap" action="paint" track-pointer drag-pointer></ui-icon>
```

The boolean attribute `drag-pointer` requires both `src` and `action`.
The press starts capture on the image. Handle `IMAGE_PRESS` (12), then
`IMAGE_DRAG` (17) for changed positions while held, and `IMAGE_RELEASE` (13)
for the final position, even if it matches the last motion. Read each position
with `Event::image_position()`. The origin is the top left of the current
content box. Outside the image, coordinates clamp to the nearest visible
content pixel. Crossing other controls leaves the drag on the original image.
Draw between successive positions because consecutive motions can coalesce.
At queue capacity, the terminal event may replace its own trailing motion.

`IMAGE_CANCEL` (18) ends a drag without a position or a release. Drop any
unfinished gesture when the window loses capture. A host calls
`Pointer::cancel_event` for focus loss or interrupted capture, and forwards
the result to the original action if it is still live. The window incarnation,
element, action and drag flag must still match on each update. A removed,
hidden, disabled or replaced target cannot receive a final event. Clear local
gesture state when removing it, changing windows or starting a new press.
Passive `track-pointer` events resume on uncaptured motion. A host predating
`state::DRAG_POINTER` rejects documents carrying that flag.

An image that takes the keyboard, such as a drawing surface or a game, opts in
with the boolean attribute `key-input`. It requires both `src` and `action`.

```html
<ui-icon id="canvas" src="picture" action="canvas" drag-pointer key-input></ui-icon>
```

Keys reach it only after text fields, open menus, focused controls and declared
commands had their turn, so the keyboard works as before everywhere else. The
window receives `KEY` (19) events for the image's action. Decode the value with
`keys::Press::decode`: a typed character, `Chord(c)` for Ctrl with a character
that is no platform command (Shift shows in the case of `c`), an arrow or
Home/End/Delete as a `text_area::edit` value, a platform command nothing
declared, Enter, Escape, Backspace, Page Up and Page Down. There are no key
releases. In a view with such an image the pointer events of every image also
carry the modifiers that were held, so a list drawn beside it can take Ctrl and
Shift: `Event::modifiers()` returns `keys::SHIFT`, `CONTROL` and `ALT`. It is
zero in every other view. A host predating `state::KEY_INPUT` rejects documents
carrying that flag, and `Key::Chord` is only sent by hosts that know it.

`key-input="all"` asks for more: `Press::Held(named, modifiers)` is Enter, Page Up or
Page Down with Shift, Ctrl or Alt, or a function key with or without them. F2, F3,
Shift+F3 and F5 stay commands of the platform, and Shift with Page Up or Page Down is
an edit value as before. They also come while a field of the window has the focus, as
`Chord` does. Without such an image Shift+Enter is Enter and the others do nothing.

Tab and Shift+Tab are `Held(Named::Tab, _)` for it while nothing in the window has the
focus. An open menu or dialog keeps them, and once a control has the focus they go from
control to control as everywhere. Give people a key that leads out of the picture, usually
F6: put the focus on the first control with `Document::set_focus`, and take it away with
0 when they are done there. An earlier system than WINDOW protocol 1.6 moves the focus at
once.

## The secondary button

An element with an `action` and the boolean attribute `context-menu` receives `CONTEXT`
(22) when the secondary button goes down on it:

```html
<ui-icon id="canvas" src="picture" action="canvas" drag-pointer context-menu></ui-icon>
```

`Event::image_position()` is the place in its content box, in the text box of a
`ui-text-area`, and `Event::modifiers()` the keys that were held. The innermost element
under the pointer with the attribute gets the event, so a row of a list can have it.
Open a menu there: `menu::State::toggle` with `show_at`, or `View::encode` with `at`. A
menu that is open already stays until the program shows another one; anywhere else the
button closes it. A popup, a menu entry and a tooltip refuse the attribute. Give the same
menu a key as well, usually Shift+F10.

`wants` of a node says what its element asked for. Installable applications that use
`context-menu` or `key-input="all"` require WINDOW protocol 1.5; an earlier system
refuses the view.

Two controls draw into application-owned ARGB images with `drag-pointer`.
Both use `size = (width, height)` and `position = (x, y)` in image pixels.
Call `render(pixels, size, …)` to paint, `hit(size, position, …)` on press
and `value(size, position, …)` while dragging. A short buffer or an
overflowing area leaves the pixels untouched.

- `color_field` shows saturation, brightness and hue. Pass `Hsv` to `render`.
  Keep the `Part` returned by `hit` until release. Use
  `value(size, position, part, hsv)` to preserve hue through grey and black.
  The gap between its two parts is clear, so its image must not have a name that
  starts with `picture-`.
- `curve_editor` shows the application's tone curve, control points and an
  optional histogram. `Colors` sets the palette. `hit(size, position, points)`
  finds the nearest point within reach. `value(size, position)` returns the
  input and output in 0..=255, measured from the bottom left.

Their element needs `text-size-adjust: none`. Otherwise it grows with the person's
text size while the picture does not, and a press hits another value.

Use [`ui-tooltip`](tooltips.md) for help icons with delayed hover explanations
and keyboard access. Hosted applications opt in with `tooltips() -> true`.

Use `.ui.html` and `.ui.css`. Every element requires a unique stable `id`.
Names use 1–64 ASCII alphanumeric, dash, underscore or dot characters; selectors
use type, `.class`, or `#id` (dots inside IDs are not selectable in initial CSS).
`:focus`, `:disabled`, and SDK `:selected` suffixes may be combined, or used
without a base selector to match any eligible node. Duplicate/unknown state
suffixes, combinators and other pseudo-classes are rejected.
Symbol hashes are window-scoped identities, not authority; collisions are
rejected. Text and bindings are UTF-8. Supported entities: `&amp;`, `&lt;`,
`&gt;`, `&quot;`, `&apos;`. Tags must close. No browser error repair, mixed
text/child content, scripts, URL loading or expressions. HTML comments and CSS
comments between rules are supported.

| Elements | Behavior / role |
| --- | --- |
| main, section, header, footer, div, thead, tbody | Container/group |
| nav | Container/navigation |
| span, p; h1, h2 | Text; heading |
| button | Focusable action/button |
| ui-text-input | Focusable application-owned editable text / textbox |
| ui-text-area | Focusable multi-line text the application edits: caret, selection, position strip |
| table, tr, th, td | Table, row, column header, cell |
| ui-virtual-list, template, ui-list-item | Scroll viewport, single row prototype, selectable row |
| ui-chart | Percent history, timestamped series with missing readings; `axes="none"` draws only the line, its shade and a mark on the latest sample |
| ui-value-bar | Percent meter; unavailable is distinct from zero |
| ui-slider | Percent control; a press or drag sends `VALUE`, `bind:value` places the thumb |
| ui-switch | On/off switch: on while selected (`bind:selected`); with an action a press activates it |
| ui-ring | Percent as an arc round a circular track; a container whose children sit in the hole |
| ui-separator, ui-icon | Separator; decorative square mark, or a host image with `src` |
| ui-popup-menu | Menu above the document at an anchor point (context menu) |
| ui-menu-title, ui-menu-item | Title in a menu bar; entry of a menu with its icon, keys and mark, see [Menu bar](#menu-bar-and-command-keys) |

Tables use explicit column widths shared by header/data-cell classes, not
browser table layout. Containers cannot also contain text. Icons are geometric
marks. `class` admits eight names. Boolean HTML `hidden` and `disabled` are
true by presence, including `disabled="false"`; bindings supply dynamic values.

| Binding | Rust value | Targets |
| --- | --- | --- |
| bind:text | Value::Text | Leaves |
| bind:value | Value::Percent(Option<u16>) | ui-value-bar, ui-slider, ui-ring |
| bind:series | Value::Series | ui-chart |
| bind:hidden / disabled / selected | Value::Bool | Any node |

Percent is 0–10000 basis points; None/10001 is unavailable. A ring or value bar
also takes `osaiku_ui::busy(turn)`, for work that has no measure: three tenths
of the ring with round ends at that turn, or a part of the bar that goes from
one end to the other and back. Nothing moves by itself: the application sends a
new turn (ten-thousandths of a round) with each frame. An observer reads such a
value as unavailable. Series contain at
most 60 points with strictly increasing epoch-relative milliseconds. Gaps need
unavailable samples to break the line; spacing is proportional to elapsed time.
The shared chart paints a 0–100% scale and seconds relative to its latest sample
(`0 s`). Oldest and, when space permits, midpoint labels show negative offsets
with exact millisecond fractions, without assuming a 60-second window. Narrow
charts omit labels that would overlap; short ones keep every grid line but
label only 100%, 50% and 0% (or the ends alone) once 12-pixel labels would
touch. Empty series have no time labels; one
sample has only `0 s`, even if its value is unavailable. Lines and point markers
are clipped to the plot; labels respect the chart and scroll viewport clips.
Two series together fit 120 points. `Bindings` resolves locally; callbacks
never enter encoded content. Data text is literal. `action` names application
behavior, only on buttons/selectable rows/text inputs/text areas/sliders/switches; it grants no system privileges.

`ui-slider` draws a round thumb two thirds as tall as its content box (the
whole box is the press target) on a track a third of the thumb's height,
filled up to the thumb in the element's `color` (the `accent` token by
default, muted while disabled); the thumb is the `text` colour. A
pointer press on it sends `VALUE` with the position under the pointer and the
slider's action; `input::Pointer` keeps the slider until release, follows
motion outside it and repaint revisions of the same window, and sends a new
`VALUE` only when the position changes. `slider::geometry` is shared by paint
and input. The application snaps the value and answers with `bind:value`; an
unavailable value hides the thumb. No key moves a slider yet, so focus
traversal skips it.

`ui-switch` draws a round knob as tall as its content box (44x24 by
default) over a pill track seven tenths as thick: at the left end in the
`muted` colour on the `track` token while off, at the right end in the
element's `color` (the theme `accent` by default) on a translucent tint of it
while on, i.e. while the node is selected. Disabled switches are faded, and one
that the keyboard reached has an accent ring. With an `action` a press or Enter sends
`ACTIVATE`, as for a button, and the application answers with the new
`bind:selected`. Without an action it only shows a state: inside a menu entry
(`ui-list-item` with the action) a press on the switch activates the entry.
`switch::geometry` places the track and both knob positions.

Installable applications that publish `ui-ring` require WINDOW protocol 1.2
or later in the 1.x series. WINDOW 1.1 hosts cannot decode wire kind 18.

`ui-ring` draws the largest circle that fits its content box (120x120 by
default), a tenth of its diameter thick: the whole circle in the `track`
token, then `bind:value` as an arc clockwise from the top in the element's
`color` (the theme `accent` by default, faded while disabled). In a window of
the light theme a ring on a dark ground, its own or one around it, takes both
from the dark theme. An unavailable value shows the track alone. A selected
ring (`bind:selected`) glows in its colour: like a shadow, the glow reaches five thirteenths of the diameter past
the ring and is cut only by a scrolling or clipping ancestor. The ring is a row
that centres its children vertically, so a column inside it (a figure over a caption, with
`text-align: center`) sits in the hole. `ring::geometry` places the circle.

`ui-text-input` renders bounded literal text and participates in focus, clipping
and scrolling. A pointer press sends `FOCUS` without executing the field's
action; Enter sends `ACTIVATE` for applications that submit the edited text.
The application owns its buffer, selection and authenticated
keyboard/command route. `editing::replace_selection`, append and backspace
validate UTF-8 boundaries and capacity before mutation and scrub removed bytes.
They do not grant filesystem access or disclose content to an agent. Document
keeps its existing 32-byte keyboard/save contract when using this control.
A focused field shows a caret after its last character, where those helpers
edit; a text longer than the field then shows its end. While nothing is typed an
application may show a hint in the field and bind `selected` to say so: the
caret stands before the hint. A field with something to act on is a
`.text-field`, 36 px tall with 18 px text. A search is a `.search-box` that holds
a `ui-icon.search-icon` and a `ui-text-input.search-input`. A password is a
`.password-box`, see [below](#password-field).
The text-only `text_model` binder formats bounded labels without a
Document-sized stack temporary. Its `matches` verifier checks a submitted
recipe against a trusted template/model while allowing focus and scroll state.

## Password field

`osaiku_ui::password` has a field for passwords with an eye in it. A press on the
eye shows what has been typed, the next one hides it:

```html
<div class="password-box" id="password-box" bind:selected="password-focused">
  <ui-text-input class="password-input" id="password" action="password" bind:text="password-mask"></ui-text-input>
  <ui-list-item class="password-eye" id="password-eye" action="password-eye">
    <ui-icon class="password-icon" id="password-icon" bind:text="password-icon"></ui-icon>
    <span class="action-name" id="password-eye-name" bind:text="password-eye-name"></span>
  </ui-list-item>
</div>
```

The application keeps a `Password<N>` of at most `N` bytes. `push` and `pop` take
what is typed, `toggle` belongs to the eye, `clear` erases it, as dropping it does.
`mask` writes one dot for each character and `icon` names the picture of the eye.
Its two pictures are `password::ICONS`; `image::join` puts them behind the
application's own. The word for the eye is the application's. After a press on the
eye with the pointer put the focus back into the field, so that the typing goes on.

The view never gets the password, also not a shown one: whoever reads the window,
such as the assistant, gets the dots. Return `Password::revealed` with the id of the
field from `WindowApplication::private_text`. Then the picture of that one field has
the characters. A screenshot shows what is on the screen, so hide the password
again when the field closes; `clear` does it. The picture of a hidden window never
has them: the runtime draws it once more without them, so the window comes back
with dots, whether or not the application watches its window state.

## Multi-line text: `ui-text-area`

The application owns the whole text and sends only the part it shows: whole
lines from its first visible line, each cut to the columns it shows, joined by
`'\n'` (at most `MAX_AREA_TEXT`, 6144 bytes, while every other leaf keeps 256).
`text_area::pack` puts the caret and selection anchor, as offsets into that
part, in `Node::scroll_y`; a caret scrolled out of view is clamped to the
nearer end and not drawn, so a selection still runs to the edge. `Node::value`
is the position strip (0–10000, or 10001 when everything fits and no strip is
drawn). `Document::set_text` fills the node after binding; validation refuses
offsets off the text or off character boundaries, and `overflow` on an area.

Paint draws the lines at `text_area::line_height`, a tab to the next multiple
of four digit widths, the selection behind the text (the `selected` token while
focused, `track` otherwise), a two-pixel caret only while focused, and the
handle of the strip in the scrollbar look. `text_area::boundaries`, `offset_at` and `runs` are the
placement paint and input share. A press on the lines sends `CARET` with the
offset under the pointer; `input::Pointer` keeps the area until release and
sends `SELECT` with each new offset. A press or drag on the strip sends `VALUE`
with the area's action. Editing keys arrive as `EDIT` with a
`text_area::edit` value (arrows, Home, End, PageUp/PageDown, Delete, select
all, with `SHIFT`/`CONTROL`); Enter is `edit::NEWLINE` and Tab `edit::TAB`
for a focused area, Shift+Tab still leaves it. Characters and Backspace are
the usual `TEXT` and `ERASE`. The host never edits the text.

`text_area::compose` turns a whole text, a `Scroll` and a caret into the shown
part for the laid-out text box, moving the scroll to keep the caret in view,
and fills a `Frame`; keep the frame of each submitted revision and map `CARET`
and `SELECT` offsets with `Frame::source`. `text_area::motion` moves a caret
for an `EDIT` value (words, lines with a remembered pixel column, pages).

A focused area also hears how the person leaves it: `edit::ESCAPE` for Escape
while no menu is open, and `edit::AWAY` for a press where nothing takes it. A
press on a control gives only the event of that control. An editor that stays
open ignores both.

### Letters of another font

The lines are drawn in the font of the system. To write in a font of the computer,
give the element `drag-pointer`, load the font on a worker with
`osaiku_letters::Letters::load`, and use it in three places:

1. Measure with `text_area::Type { size, letters }`. Every function above that took a
   text size takes this too, and a plain `u16` still means the font of the system.
2. Return `(id, letters)` from `WindowApplication::letters`. The runtime then draws the
   lines of that area with them.
3. With `drag-pointer` a `CARET` or `SELECT` carries the place in the text box, because
   the system does not know the letters. `Event::area_place` reads it, and
   `Frame::source_at(text, type, place)` gives the offset in the whole text. This works
   for the font of the system as well, so one path is enough.

The height of a line stays `text_area::line_height(size)`, and a character that the font
lacks looks as in the rest of the window. Without `drag-pointer` nothing changes.
Installable applications that use it on a `ui-text-area` require WINDOW protocol 1.4.
Only one area of a window can have letters of its own.

For a text of one line, such as a name or an address, `osaiku_program::field::Field`
does all of it. Below it, keep the bytes and a `Selection`, and pass each event to `osaiku_runtime::text_line::edit`. It types,
erases, moves, selects and uses the clipboard, and answers `None` for what the
program decides: Enter, Tab, Escape and a press elsewhere.
`text_area::line_left` says from which byte to show it, so that the caret stays
in sight; `CARET` and `SELECT` offsets count from there.

For word wrapping, pass `Options { wrap: true, longest: 0 }` to
`text_area::compose_with`. `Frame::numbers` labels only the first visual row
of each source line. For unwrapped text, supply the longest line's column count
and copy `Composed::scroll_x` into `Node::scroll_x` so the horizontal scrollbar
can track the viewport. Use `horizontal_scroll_event_position` to recognize its
`VALUE` events. The vertical scrollbar reports positions from 0 to 10000.
Lay the document out with `Layout::compute_into` in `render_for_viewport` to
know the text box.

## Menu bar and command keys

A program describes its menus as a tree and the SDK does the rest: `menu` in
`osaiku-ui`. The markup has the titles, and one hidden pattern that every open
menu is made from.

```html
<nav class="menu-bar" id="menu-bar">
  <ui-menu-title class="menu-title" id="menu-file" action="menu-file" bind:selected="file-menu-open">Plik</ui-menu-title>
</nav>
<ui-popup-menu class="menu" id="menu" action="menu-close" hidden>
  <ui-menu-item class="menu-item" id="menu-item"></ui-menu-item>
  <ui-separator class="menu-line" id="menu-line"></ui-separator>
</ui-popup-menu>
```

- `menu::Tree` is the program's part. `bar` gives the titles from the left,
  `Menu::named("file")` with the names above. `entries(menu, each)` hands over the
  entries of one menu: `Entry::new(label, action)` with `keys`, `icon`, `when`
  (off) and `on` (checked), `Entry::more(label, menu)` for one with a menu of its
  own, and `Entry::LINE` between groups. A menu is any number but zero, so the
  tree can be as deep as the program needs. Labels are made when they are asked
  for; nothing about closed menus is kept or sent.
- `menu::State` says which menus are open. Give `event` every event first. It
  answers `Taken` for its own ones, true when the window has to be drawn again,
  `Command` with the chosen entry, or `Ignored`. `flag` answers the titles'
  bindings.
- `State::show`, called last on the bound view and its layout, adds the open
  menus and gives the focus to the entry in use. A program whose lists got their
  rows after the layout takes `place` before that and calls `show_at`.
- `State::toggle(menu, element)` opens a menu at any button. It goes below the
  button, above it, or beside it where neither side has the room.

One press on a title opens its menu, also while another one is open. An entry with
a menu of its own opens it beside itself after a press, with the right arrow key,
or when the pointer rests on it for 400 ms. The next level covers the edge of the
one before and turns to the left where the window ends. Escape and the left arrow
close one level, a press outside all of them. Entries move closer together before a
menu is cut; what is cut has marks to press at its ends, or the mouse wheel.

`Entry::icon` names one of `menu::icons` or an image of the program. The icons
reach the painter with the program's images: `menu::icons::after(&OWN)`.

While menus are open, the system reports the pointer on titles and entries as
`POINT`: 1 when it comes and 0 when it leaves. The hosted runtime adds 2 when it
rests. A document without open menus gets none of these.

Installable applications that publish `ui-menu-title` or `ui-menu-item` require
WINDOW protocol 1.3 or later in the 1.x series. WINDOW 1.2 hosts cannot decode
wire kind 19 and roles 15 and 16, so an older system has to refuse the package.

`Key::Shortcut(action)` still reaches the one visible, enabled control with
that action. When none is visible and no menu or dialog is open, a single
enabled item with that action in a closed menu receives `COMMAND` instead:
items keep their accelerators while their menu is closed. `COMMAND` validates
only for such an item. The keyboard maps editing chords to
`input::COMMANDS` (Ctrl+Z `undo`, Ctrl+Y and Ctrl+Shift+Z `redo`, Ctrl+F
`find`, Ctrl+H `replace`, Ctrl+G `go-to-line`, Ctrl+N `new`, Ctrl+W
`close-tab`, Ctrl+Tab and Ctrl+Shift+Tab `next-tab`/`previous-tab`, F3 and
Shift+F3 `find-next`/`find-previous`, F5 `insert-date`, Ctrl+= or Ctrl++,
Ctrl+- and Ctrl+0 `zoom-in`/`zoom-out`/`zoom-reset`), beside the existing
Ctrl+S `save`, Ctrl+Shift+S `save-as` and Ctrl+O `open`. Ctrl+A is
`edit::SELECT_ALL`. Ctrl+Shift with an arrow is an edit value too, for selecting whole
words; where neither a text area nor an image with `key-input` takes it, it resizes the
window.

#### Clipboard

Ctrl+C, Ctrl+X and Ctrl+V are the commands `copy`, `cut` and `paste`; Ctrl+Insert,
Shift+Delete and Shift+Insert do the same. The text that is being written comes
first: a focused `ui-text-area` receives them as `EDIT` (`edit::COPY`, `CUT`,
`PASTE`) and a focused `ui-text-input` as `FIELD`. Otherwise they press the control
or menu item with that action, like any command.

The system keeps one copy for all programs: a text of at most `clipboard::MAX_BYTES`,
and beside it or instead of it the same with its look (HTML, 4 MiB) and a picture (PNG,
16 MiB). A program reads or replaces it only as the answer to such an event, or to a press
on a control with one of these actions (`Event::clipboard`), once for each press and within
five seconds. Anything else is refused. Nobody reads it on the login page, and it is
gone after logout.

`osaiku_program::clip::Clip` copies and pastes all forms at once; without that crate they
are `clipboard::write_forms` and `clipboard::Paste`. Always give the text as well when
there is one, since most programs take only that. What a program pastes was made by
another one: read HTML and pictures as carefully as a file from the internet.

For a copy or a paste in another way, such as the text without its look, give the control
or the menu entry the action `copy-special` or `paste-special`. An image with `key-input`
gets Ctrl+Shift+C and Ctrl+Shift+V for them (`Press::COPY_SPECIAL`, `PASTE_SPECIAL`).

A program with a hosted window names the text of its field in
`WindowApplication::field` and handles `TEXT` and `ERASE` as before: the runtime copies,
pastes and cuts. Other programs call `osaiku_runtime::clipboard::field`. For a text
area use `clipboard::read_lines` and `clipboard::write` with its own selection.

A step of the mouse wheel over the focused window presses the control whose
action is `wheel-up` (away from the person) or `wheel-down`, by the same rule and
wherever in the window the pointer is; the application gets an ordinary
`ACTIVATE`. A page without such a control ignores the wheel. With Shift held the
actions are `wheel-left` and `wheel-right`, with Ctrl `zoom-in` and `zoom-out`, the
commands of Ctrl+Plus and Ctrl+Minus.

Status bars use `.status-bar` with `.status-item` texts. Tabs of documents
or devices are a `.tab-strip`, below; `.tab` is a plain underlined button.

### Tabs

```html
<nav class="tab-strip" id="tabs">
  <ui-list-item class="tab-item" id="tab-0" action="tab-0" bind:selected="tab-0-selected" bind:hidden="tab-0-hidden">
    <ui-icon class="tab-icon" id="tab-0-icon" src="tint-page"></ui-icon>
    <span class="tab-title" id="tab-0-name" bind:text="tab-0-title"></span>
    <button class="tab-close" id="tab-0-close" action="tab-0-close">×</button>
  </ui-list-item>
  <button class="tab-add" id="new-tab" action="new">+</button>
</nav>
<section class="tab-band" id="band"></section>
```

The chosen tab has the colour of the `.tab-band` right below the strip, which
holds what belongs to it: a toolbar, a menu bar, a state. **A tab closes when it
holds a `.tab-close`**; leave it out, or bind its `hidden`, and it stays. The
icon and `.tab-add` are optional too. A tab is 240 px wide and gives way when the
strip is full. `tabs::Tabs::<N>::named("tab")` derives the names above for up to
ten places: `press` turns an action into `Press::Select(i)` or `Press::Close(i)`,
`flag` and `title` answer the bindings, and `tabs::after_closing` says which tab
is chosen next. The application owns the tabs and asks about unsaved work
itself. One that lays its bound view out before it sends it can call `make_room`,
which leaves the closing mark only on the chosen one of very narrow tabs, and
`shorten`, which ends a title without room in an ellipsis. A strip that is
disabled for a while binds `selected` on the title and the icon too: the chosen
one then stays bright. Notepad closes its tabs; Disk Info
has one per disk, which do not close.

Wire major 5 adds TextInput/TextBox. Wire major 7 adds box decoration,
alignment and chart-area opacity (see below). Wire major 9 adds virtual lists.
Wire major 10 adds `outline: none`. Wire major 11 adds `background-image`
with the shared background presets.
Rebuild packaged views and
external SDK applications together with the runtime; earlier wire majors are
rejected.

## Virtual lists and lazy data

```html
<section id="panel" class="panel">
  <h2 id="heading">Processes</h2>
  <ui-virtual-list id="processes" source="process-data" item-height="36" overscan="2">
    <template>
      <ui-list-item id="process" class="virtual-row" action="select" bind:selected="selected">
        <span id="name" bind:text="name"></span>
      </ui-list-item>
    </template>
  </ui-virtual-list>
  <footer id="status">Ready</footer>
</section>
```

The list inherits `width:100%; flex-grow:1; overflow:auto`. Give its parent the
available client-area height (for example `#panel { flex-grow:1; }`). Its left
and right edges follow the parent's inner edges; its top follows the header
and its bottom precedes the footer. Padding, gaps and borders remain effective.
Resizing recomputes the viewport and requested rows; no screen coordinates or
manual repositioning of each item are required. Rows have a fixed height.
When scrolling is needed, rows reserve the scrollbar's eight-pixel gutter;
the last column's text and actions cannot fall underneath its track.

A list with `flex-grow: 0` and no height is as tall as all its rows. Use it in a
part of the window that scrolls (`overflow: auto`) and holds other elements too,
for example something that unfolds between two rows: a list before it and a list
after it. Only the rows in view of the scrolling part are bound. Set the totals
before the first `Layout`, because the height follows from them.

Compile once, bind ordinary application state with `Document::bind_into`, and
set `prepared.lists[prepared.nodes[list_index].value as usize].total` and the
list node's `scroll_y`. Compute `Layout` at the current content size, then call
`virtual_list::requested`. Fetch only that ordinal range from the application's
data provider. Implement `virtual_list::Items::get(source, ordinal, binding)`
over the fetched range and call `virtual_list::realize` into a separate
caller-owned document. Paint and publish that document normally. This is lazy
data retrieval controlled by the application, not an implicit kernel callback.
An asynchronous provider should retain the previous frame until data arrives.

In a window with menus the menus come last, and the focus after `realize`, because the
rows have their IDs only then. [`osaiku_program::view`](../program/src/view.rs) has the
whole order in one place.

The compiler stores one row prototype; realization expands only visible rows
and overscan, and hidden lists make no data requests. Scrollbar size reflects
the entire logical data set. Shared input supports track clicks, thumb dragging
and PageUp/PageDown. The mouse wheel presses `wheel-up` and `wheel-down`, see
[Menu bar and command keys](#menu-bar-and-command-keys).
The prototype has one root; `<template>` receives a generated ID. Its other
elements need explicit IDs. Nested virtual lists and per-item series bindings
are refused. Text, percentages and boolean state can be bound per item.

At most 16 lists share a document's existing 256-node/8-KiB text budget. The
configuration table adds 256 bytes rather than enlarging every node. Row height
is 1–4096 px, overscan 0–8 rows, and total scroll extent at most 1,048,576 px.
Set every list's total and scroll before querying ranges. Visible rows across
all lists are reserved first, then the spare nodes fund overscan in list order.
Planning is identical for range queries and realization. If visible rows exceed the budget,
realization returns `Error::Limit`. Choose a row template whose visible rows fit
the application's supported maximum viewport. Multiple visible lists share
the same budget. Missing data or invalid dimensions refuse publication; never
publish partial scratch after an error. These limits do not grow with item count.

`item_id(list_id, prototype_node_id, absolute_ordinal)` gives stable generated
element IDs. It is not a process or object identity. Resolve events against the
exact presented revision and the original item's stable key (for processes,
PID plus generation), because data may reorder between refreshes. The source
symbol identifies a local provider and conveys no permission. No provider
function pointer enters the wire. Shared `.virtual-row` styling uses the SDK
palette and follows live system themes; application CSS supplies column layout.

## Styles and layout

Scope is one view. Cascade follows CSS specificity: IDs, then classes and
pseudo-classes, then types; equal specificity uses source order per property.
A combined state selector requires every named state. `:disabled` reflects the
control's effective state, including a disabled ancestor. Focus and selection
are local to the node. Color, font size and text-align inherit dynamically from
the resolved parent style; an explicit child property wins over inherited values. `:root` defines 32 `--name`
tokens; `var(--name)` follows at most eight references and rejects missing
values/cycles. Aliases resolve within the view before computing styles. A `theme(name)` value retains its SDK palette reference for runtime painting.

Implemented properties: `display: block|flex`, `flex-direction: row|column`,
`flex-wrap: nowrap|wrap` (a row's), `flex-grow: 0|1`, `flex-shrink: 0|1` (0 unless set), `width: auto|Npx|N%|fit-content`, `height: auto|Npx`, `padding`, `gap`,
`font-size` (`text(name)` or pixels), `text-size-adjust: auto|text|none`, `color` (#RRGGBB), `background-color` (#RRGGBB or #RRGGBBAA),
`background-image` (`none` or `theme(preset)`, below),
`overflow: visible|hidden|auto`, and the box/alignment properties below.
Dimensions: 0–4096; padding/gap: 0–256; font size: 12, 14, 16, 18, 20, 22, 24,
28 or 32 px, or a name (see Text sizes below). Dimensions include padding and border (SDK
border-box default). Zero is not auto. Text is one line, clipped, unless its element
has `text-wrap: wrap`: then lines break at spaces and at `\n`, a word that is wider than
the element breaks inside, and `height: auto` is as high as the lines. The property is
for elements with text, is not inherited, and `nowrap` is its other value. One element
still holds 256 bytes; `osaiku_program::view::part` divides a longer text.

### Text

UI text uses Inter 4.1 Regular (SIL OFL 1.1, `ui/licenses/Inter-OFL.txt`), a
proportional typeface. `ui/src/text_atlas.rs` holds one pre-rasterized,
grid-fitted table per admitted size, generated by the OS repository's
`tools/font/generate-text-atlas.py`; text is never scaled at runtime, so every
size is drawn as sharply as the 16 px default. Only each glyph's inked box is
stored, at 16 coverage levels (two pixels per byte): 56 KiB for all sizes,
which bounds the font's contribution to the application's admitted image. Any other `font-size` is refused
by the compiler with the admitted list, and by document validation on the wire.
A size is the line box: the font's ascender-to-descender span fills exactly
that many rows, so layout heights are unchanged from earlier fonts. A line box
taller than its content box overflows both edges when `vertical-align: middle`
(and the top when `bottom`), as in CSS; the node clip bounds what is drawn.

`font::ui_text_run(text, size)` places a line: pens advance in 1/64 px and each
glyph lands on the nearest whole pixel, so spacing does not drift along a line.
`font::ui_font_text_width` returns the same rounded total. Every adapter (client
band raster, compositor canvas and recipe planners, kernel recipe planner) draws
from this run, so alignment and pixels agree. Kerning is not applied. A
character outside the atlas (Basic Latin, Polish letters, middle dot, en dash,
ellipsis, ×, ←, →, ↑, ↓, ↻, ✓, ▼, ■, ° and ›) is drawn as `?`. The fixed-cell DejaVu Sans Mono atlas
(`font::ui_font_glyph`) remains only for the native cell-grid presentation
path and its pinned hash.

### Text sizes

A style names what a text is for, and a program that measures a text uses the
same name from `osaiku_ui::text_size`:

| CSS | Rust | px | For |
|---|---|---|---|
| `text(body)` | `BODY` | 16 | lists, buttons, fields, paths: nearly everything |
| `text(heading)` | `HEADING` | 18 | titles of windows, cards and dialogs |
| `text(note)` | `NOTE` | 14 | captions, table headings, secondary facts |
| `text(large)` | `LARGE` | 20 | the first heading of a page |
| `text(figure)` | `FIGURE` | 24 | a measured value that is the point of a view |
| `text(sign)` | `SIGN` | 32 | one sign in place of a picture, a code to copy |
| `text(tiny)` | `TINY` | 12 | marks, and views without room for more |

A person who sees poorly may have all of them larger. `text_size::select(level)`
sets one of four `LEVELS` for the process, as `language::select` sets the
language; the host stores and announces it, and the hosted runtime selects it. A view gets its sizes while it is
bound (`text_model::bind_into`, `Document::bind_into`), so bind again after a
change. Heights, widths in pixels, padding, gaps, corners, rows of a virtual list
and the `@media` width grow by the same step, so what fits at the standard level
fits at every other in a window as much larger, and a smaller window changes to
its narrow layout earlier. Percentages and thin lines stay. Pictures are never
scaled: a larger place shows the largest one built that fits it.

What a program places or measures itself follows with `BODY.px()` for a text and
`text_size::length(48)` for a length; `text_size::chosen(size)` is for a size the
person picked, such as an editor's zoom. The other way round, `natural` says how
much a length in pixels is at the standard level, and `covering` finds the place
of a measured text: a layout that chooses by the width of its window works in
these lengths and grows as a whole. Both sides of
`text_model::matches` have to use the same level.

Three ways keep a size as it is:

- `font-size: 18px` never changes, though the place around it grows;
- `text-size-adjust: none` keeps an element and everything in it, texts and
  lengths, as drawn. On `main` that is the whole window. Use it where larger text
  would break the layout; an element inside takes part again with `auto`. A
  rule for narrow windows can say something else than the one for wide windows,
  and what an element inherits is found for each of the two widths on its own.
  The width where a view becomes narrow belongs to all of it: it follows larger
  text unless `main` keeps its size;
- with `text-size-adjust: text` the texts grow and every length stays, for a
  layout whose places the host gives in pixels, such as the frame of a window.

A program that shortens a text by itself finds the end of what fits with
`font::ui_font_text_end(text, size, width)`, in one pass over the text.

The root fills the content viewport. Column flow stacks natural heights;
flexible children share remaining height, preserving navigation/footer around
scrolling content. Row flow shares remaining width among auto-width children
after fixed/percentage widths and gaps. A `fit-content` child is as wide as its
text, or as what it holds, and never wider than its parent: a label's pill, a
button as wide as its words; `align-items` places a row's children
on its vertical axis. With `flex-wrap: wrap` a child without room beside the
ones before it starts the next line; `gap` stands between the lines too, each
line aligns its own children, and a child without a width is as wide as its
content. Only a row wraps, and `flex-grow` does nothing in it. In a row that does
not wrap, children with `flex-shrink: 1` give way once there is no room for all:
each in proportion to its width, while the others keep theirs. Without it a row
runs over. `@media (max-width: Npx)` uses content
width, including equality. One threshold per view, multiple matching rules;
other conditions/nested media are rejected.

Layout is bounded to 256 nodes/depth 24. Scroll is clamped to content extent.
`Scene` borrows an immutable validated Document and owns the layout: paint,
pointer lookup and semantic enumeration share geometry and inherited states.
`Document::set_focus(id)` replaces the focus flag after binding data. It clears
focus for missing/noninteractive targets and targets hidden or disabled by
an ancestor. It bounds malformed parent paths and does not replace full document
validation or viewport clipping. System Manager and `PackagedView` use this same
rule, so an updated paging button or disappearing row cannot publish stale focus.

Focus traversal skips clipped/hidden/disabled actions. Child enablement cannot
override a disabled ancestor. `Scene::from_document` uses the recipe's encoded
per-node scroll offsets. `input::key_event` implements forward/backward focus,
activation and page scrolling. `input::pointer_event` handles actions and
scroll-track presses using the same layout. `input::Pointer` additionally retains
thumb capture through press/move/release/cancel. It preserves the grab offset,
clamps motion outside the track, and follows repaint revisions of the same
window. Changed track geometry or owner/window/incarnation cancels capture.
A scrolling element does not move by itself. The program takes the new position
from an `input::SCROLL` event and writes it to `scroll_y` of the bound node before
the next layout. A scroll bar looks the same in every
list and text area and in the desktop's start menu: only its handle is drawn,
four pixels wide and fully rounded in the middle of the track, in the
translucent `Theme::handle` colour of the active theme. The track itself takes
the pointer but is not seen, and a handle is at least 24 pixels high. A
scrolling node that ends at its parent's inner right edge has the parent's
right padding and border beside it. When there are at least eight pixels from
where its contents end (a virtual list's rows keep clear of the gutter, other
contents run under it) to the edge the parent shows, the track spans them, so
the handle stands as far from the contents as from that edge.
`Scene::scrollbar_clip` is where such a bar is seen and taken.

Backgrounds carry straight ARGB in `Style`; six-digit CSS colors get alpha 255.
`Painter::fill_alpha` receives RGB and independent coverage. Native adapters
compose premultiplied pixels into a transparent content surface above the window
material. Background alpha does not reduce text or child-control opacity.

Selection and disabled decoration are authored with state selectors rather than
forced painter colors. The focus indicator remains a one-pixel border using
the resolved text color; it follows the element's corner radius. Light text, as
on a button filled with the accent, would make a light line: on a light ground
around the element the line is dark instead. `outline: none` omits it (`auto`
restores it); an element without the ring should show focus through its own
`:focus` rule, for example a background.

Only the keyboard draws the ring, in every window alike: Tab brings it, Enter on
the same element leaves it, and a press of the pointer takes it away, so a
pressed button, column heading or tab has none. A text field keeps its ring with
any focus, because it tells where typing goes. The runtime follows the events it
hands out (`osaiku_ui::focus`), and `Document::set_focus` writes
`state::FOCUS_RING` beside `state::FOCUSED`; an application does nothing for it.
The `:focus` selector matches either way. All supported
properties may appear in state rules; state-dependent size/font/overflow/border
changes also affect layout, hit testing and semantic bounds. Arbitrary template
replacement, per-corner radii, configurable outline geometry and hover/pressed
tracking are **not implemented**.

### Box decoration and alignment (wire major 7)

| Property | Values | Applies |
| --- | --- | --- |
| `border-radius` | `Npx`, 0–255 | Background, border, focus ring, `ui-icon` mark, `ui-value-bar` track and value |
| `border-width` | 1–4 CSS values, 0–16 px | Drawn sides share one width (`0 0 2px 0`, `1px`, `2px 0`); mixed non-zero widths are refused |
| `border-color` | `#RRGGBB`, `#RRGGBBAA`, `currentColor` | Undeclared means currentColor, as in CSS |
| `text-align` | `left`, `center`, `right` | Text leaves; inherited |
| `vertical-align` | `top`, `middle`, `bottom` | Text placement inside the leaf's content box |
| `align-items` | `flex-start`/`start`, `center`, `flex-end`/`end`, `stretch` | Children of a flex row; `stretch` fills auto-height children |
| `fill-opacity` | `0`–`1` (three decimals) or `N%` | Area under each `ui-chart` series, in the series color |
| `outline` | `none`, `auto` | Focus indicator; `none` omits it (wire major 10) |
| `background-image` | `none`, `theme(black)`, `theme(lake)`, `theme(waves)`, `theme(paper)`, `theme(tree)`, `theme(hexagons)` | A shared background preset over the background color, in the box shape (wire major 11) |

The radius is clamped to half the shorter side, so a large radius makes a pill
or, on a square box, a circle (status dots, count badges). Borders are part of
the box and inset its content like padding. Inner border corners keep the outer
centres (inner radius = radius − adjacent border width, per axis, as in CSS).
Painting order is background, border, focus ring, content. A translucent
border is blended once per pixel. Text alignment uses
`font::ui_font_text_width`, the same placement every adapter draws with; text
wider than its box keeps its start edge. A column cannot
centre or end-align its children (that needs intrinsic widths); the compiler
names the declaration. Per-corner radii, percentage radii, border shorthands
(`border`, `border-bottom`), border styles and other `align-items` values are
refused with a diagnostic.

A background image is one of `appearance::BACKGROUNDS`, the presets the desktop
background uses: an opaque vertical gradient (solid when its stops match),
painted after the background color as CSS paints an image over it, one row at
a time in the box shape. A photograph preset (`Background::photo`) paints its
approximating gradient here; the photograph itself (`appearance::photo`, a
built-in JPEG) is decoded only by the kernel for the desktop, and a view that
shows it uses pre-scaled host images. `paint::vertical_gradient` interpolates each channel
with rounding; hosts painting a preset elsewhere use it too. Like a palette
token, a decoration stores only the preset's number, which keeps a retained
recipe within its 32 KiB; there are no literal gradients.

A styled `ui-value-bar` background is its track; without one the built-in
track remains. The chart area spans consecutive available samples down to the
0 % line; an unavailable sample breaks the area as it breaks the line, and an
isolated sample has none. The area is painted over the grid and under the
series line and point markers.

Decorations are interned like state styles: `Style`
carries `text_align` and a `decoration` index into `Document::decorations`
(at most 32 distinct entries per view; exhausting the table is a source
diagnostic). Unstyled zero decorations add no entry. Native controls obtain their defaults
from the SDK stylesheet even when the application supplies no CSS.

`Painter::fill_rounded` and `Painter::stroke_rounded` draw these shapes. Their
default methods emit bounded `fill_alpha` rectangles with 8×8-sampled
anti-aliased arcs, in integer arithmetic, so every existing adapter (client
band raster, compositor canvas and recipe planners) shows identical pixels
without changes. An adapter may override them only with identical coverage.
They cut the box at every edge where coverage may change: a cell no arc
crosses becomes one rectangle, and a cell an arc crosses goes to
`Painter::fill_shape(area, shape, color, clip)`. Its default emits one
rectangle per run of equal alpha. A recipe planner with a fixed primitive
budget can override it to keep one primitive per cell and evaluate
`RoundedShape::alpha(x, y)` while composing (`RoundedShape::translated` moves
the shape to the planner's origin); the pixels are the same. The OSAIKU kernel
and compositor planners do this, so a rounded box costs at most a few
primitives for each corner instead of one per anti-aliased run.

The compiler resolves eight state combinations for wide/narrow layouts, interns
changed styles into at most 128 shared palette entries, and retains per-node
inheritance flags. Runtime state changes require no parsing or heap allocation.
Exhausting the palette is an explicit source diagnostic. Unmatched declarations
are validated too, including rules for states which are currently inactive.

### Images

`<ui-icon id="logo" src="osaiku"></ui-icon>` names an image; the name (1–64
ASCII letters, digits, `-`, `_`, `.`) becomes the icon's text, so the wire
format is unchanged and a host without the image draws the square mark. An
icon with `src` takes no other text.

By default, an icon with an `action` receives `input::IMAGE_PRESS` and
`input::IMAGE_RELEASE` for a primary click. `Event::image_position()` returns
the pixel coordinates within the icon's content box. A release must hit the
same element and action in the same window incarnation. Dragging six pixels, cancelling
the gesture or leaving the image discards the pending click. An icon without
an action remains decorative.

Painting never decodes or scales an image. For icons, `tools/icons.py` rasterizes
each source, preferably SVG (each size drawn from the vector by resvg), else PNG
(Lanczos on premultiplied alpha), at a fixed set of sizes. A program can also put
pixels of its own there and change them between two frames, see
[Pictures](writing-applications.md#6-pictures). Both have the form
`image::ImageSet { name, images }`, each `image::Image` straight ARGB with alpha
in the top byte. The host passes its sets with `Scene::with_images`; painting
picks the largest size that fits the icon's content box, centred. An unknown
name, or a box smaller than every size, keeps the square mark. A set without
images draws nothing: the application knows the name, but its picture is not
ready yet.
`Painter::image(at, image, clip)` receives exactly the image's size; its
default emits one `fill_alpha` per run of equal pixels, rows alike together, skipping
transparent ones, and a recipe planner may keep the image as one primitive and
compose its pixels later with the same result.

A text binding can also provide `mask8:` followed by exactly 16 hexadecimal
digits for a bounded monochrome thumbnail. Bit `y * 8 + x` selects the cell at
column x, row y; the 8×8 grid is centred in the icon box and uses its foreground
colour. This path emits at most 64 fills, has no image decoder or allocation,
and carries no resource pointer. Invalid masks keep the ordinary square mark.
This is a text-binding representation, not a `src` image name.

Under the light palette (`Theme::Light`) a set named `NAME.light`, when the
host has one, is drawn in place of `NAME`. A one-colour glyph (an arrow, a
chevron) keeps its contrast on paper without the application knowing the
theme: the document and the kernel's text verification name only `NAME`.
An application that rasterizes its own surface passes its own images to the
runtime (`HostedRaster::publish_with_images`).

A set whose name starts with `tint-` (`image::TINT_PREFIX`) is a mask: only
its alpha counts, drawn in the icon's CSS `color` through
`Painter::tinted_image` (default `image::tinted_runs`, one `fill_alpha` per
run of equal alpha). One table then follows every theme and accent, and the
application colours each icon with a rule such as
`.badge-icon { color: theme(accent); }`. `tools/icons.py` keeps only
the coverage of such sources.

A set whose name starts with `picture-` (`image::PICTURE_PREFIX`) is a picture,
such as a photo or a scene that another card has drawn. Its pixels replace what
is behind them, and their alpha in the window's surface is 254
(`image::PICTURE_ALPHA`). Their colours stop at 254 too, because the system
refuses a frame with a channel above its pixel's alpha. The compositor lets the desktop show through pixels
with the colour of the window's background. The mark keeps it from doing that
with dark parts of a picture. A system that does not know the mark shows the
picture as any other image. The CPU raster writes the mark itself. A window
drawn by the GPU keeps it in strips where every pixel already has it, so an
application that can draw this way passes its pixels through `image::marked`.

## Popup menus

```html
<ui-popup-menu id="context-menu" action="context-close" bind:hidden="closed">
  <ui-list-item id="copy" action="copy"><span id="copy-label">Kopiuj</span></ui-list-item>
</ui-popup-menu>
```

A popup is a container drawn above the rest of the document, the way a
desktop context menu is drawn over the item it was opened on. It takes no
space in its parent's flow and is placed at its anchor
(`Node::set_popup_anchor(x, y)`, document pixels; the wire carries it in the
node's `value` and `scroll_y`): to the right of and below the point, or to the
left of / above it when that side has no room, always inside the viewport and
never cut by an ancestor's overflow. Its width is the CSS width (240 px when
auto), its height its content's. It cannot scroll or live in a list row.
Paint draws the document, then each open popup with a soft shadow.

While a popup with an action is open it holds input like a menu: a press on
it reaches only its items (its padding activates nothing), a press anywhere
else activates the popup itself, whose action closes it, and nothing beneath
starts a scroll or activates. Escape (`input::Key::Cancel`) sends the same
action, and focus cycles among its items. `input::context_event` hit-tests
beneath open popups, so a second secondary click on another item can move the
menu there; `input::popup_dismiss` builds the closing activation. A popup
without an action is a non-modal overlay. Hosts verify the anchor like any
other recipe field.

A part of the window that can be left without a popup gives its button for that,
such as Cancel, the action `escape`. While it is visible and enabled, Escape
presses it. An open popup comes first.

Text models (`text_model::Model`) may also bind `ui-value-bar` values through
`Model::value` (0..10000 basis points, `Some(None)` for unavailable); a model
without values still refuses `bind:value`.

## Encoding and ownership

Explicit little-endian stream: OSUI magic, wire major, node/text/point counts,
component records, UTF-8 bytes, points and a bounded state-style palette.
Wire major 4 retains the u16 palette count in the header, 14 palette indices and 16
inheritance flags after each node's scroll offset, and serialized palette styles
after the points. A 255 index means the base style; other indices must refer to
an admitted palette entry. The two highest bits of a node's role byte are its `wants`:
an older reader finds no such role and refuses the view. Wire major 7 adds a u16 decoration count after the
palette count, two bytes after each style (`text_align`, `decoration`; 255 is
none) and, after the palette styles, one 11-byte record per decoration: radius,
border width, border sides (bit 0 top, 1 right, 2 bottom, 3 left), vertical
align, align-items, fill opacity, currentColor flag, then the ARGB border color.
Entries must be canonical (no color without a border) and never empty. Background colors now encode explicit ARGB coverage;
earlier majors are refused rather than reinterpreted. Major 8 adds two u8
token IDs after each style background (`color_token`, `background_token`) and
one u8 after each decoration border color (`border_token`, a 12-byte record).
Major 10 appends one u8 flag to each decoration (`outline_none`, a 13-byte
record); values other than 0 and 1 are refused. Major 11 appends one u8
background image (`background_image`, a 14-byte record): zero is none, `n` is
`appearance::BACKGROUNDS[n - 1]`; larger values are refused.
Zero selects the literal color; the IDs from 1 to `theme::TOKEN_COUNT` select the bounded SDK palette.
Unknown IDs are rejected before layout/paint.
No native struct layout, Rust enum ABI,
padding, process pointer or callback. Unknown versions/kinds/roles, trailing
bytes, invalid parents, duplicate IDs, bad ranges/styles are refused.
Limits: wire 64 KiB, nodes 256, depth 24, text 8 KiB, leaf text 256 bytes, points 120;
source markup 32 KiB, styles 16 KiB, rules 112, declarations/rule 16.

`decode`/`bind` are convenience APIs with Document-sized stack temporaries.
Freestanding callers use `decode_into`/`bind_into` with separately admitted
scratch storage and publish only after success. Scratch is unspecified after
failure; the previous view stays intact. The OS adapter must account retained
and preparation allocations. Runtime methods hide no heap allocation.

`Action::validate` checks owner/window/incarnation/revision and element/action
against the **presented** recipe, including ancestor states. The caller must
authenticate its sender and supply the actual presented identity. This crate
provides `input::Queue` with sixteen entries, coalescing of consecutive absolute
scroll offsets for the same target/element, explicit full refusal otherwise, and
revalidation on delivery against an exact retained `(Identity, Document)` source.
The OS retains the current and one preceding presented recipe so a periodic
refresh cannot erase input already admitted against the preceding picture.
The event keeps its original revision; its IDs are never rebound to the new
document. The application must retain the matching data bindings. Missing
source revisions are refused. Window/geometry replacement and close revoke
queued events and release the preceding recipe.
`Identity` and `Action` have integer-only C layouts; an identity is not an
authority token. The host assigns the revision to an exact published recipe,
not merely to the application's data counter. `wire_hash` hashes the exact
encoded bytes; validate a private copy before admission.

This crate has no system calls and no window: [`osaiku-runtime`](native-runtime.md)
has them, and `osaiku-testkit` runs a window on the developer's computer. Semantics
expose full text and clipped bounds; whoever passes them on has to respect what is
private or covered.

## Build and compatibility

From an SDK-only checkout:

```text
cargo test --features osaiku-ui/compiler
cargo run -p osaiku-ui-hello
cargo run -p osaiku-ui --features compiler --bin osaiku-ui-compile -- view.ui.html view.ui.css view.ui.bin
```

In OSAIKU add `--manifest-path sdk/Cargo.toml`. The hello program runs on the
developer's computer and only shows that the crate depends on nothing else. A
program for the system is [window-hello](../examples/window-hello).

OSAIKU pins this repository as a Git submodule. Initialize with
`git submodule update --init sdk` and use that same checkout for development.
Experimental 0.1.0 is not a qualified release. Reject unknown wire majors;
before stabilizing format 1, complete state-style, transport/input and native
application integration and record paired OS/SDK revisions.


The native event record is `input::Event` (56 bytes): presented identity,
element, kind, signed value, action. The constants of
[input.rs](../ui/src/input.rs) are all kinds, each with a comment on what it carries:
ACTIVATE, FOCUS, SCROLL, TEXT, ERASE and VALUE for ordinary controls, others for text
areas, images, keys and menus. SCROLL carries an absolute clamped vertical offset
(0..1048576), not wheel units. VALUE carries 0..10000 basis points and the
slider's action; consecutive SCROLL or VALUE events for one element coalesce. Queue capacity is 16 with explicit overflow refusal. Delivery validates
the presented identity and ancestor states again. Host adapters authenticate
the caller and take only events for that window owner. The 48-byte
`Action` remains an activation helper; it is not the native receive buffer.


## Host-owned composition slots

The reusable [native frame and CPU effects](window-decoration.md) build on these
slots. The same SDK source now owns the frame template, resize geometry, corners,
shadow and glass; the OS retains ownership/publication and device integration.

`Layout::in_slots` / `Scene::in_slots` accept a complete slice of `HostSlot`
records for the document root's direct children. Each stable node ID occurs
exactly once; unknown, duplicate, missing and out-of-viewport slots are rejected
before layout is returned. Nested elements use normal CSS layout and inherit
hidden/disabled state. The host slot clips descendants even with visible
CSS overflow. Painting, hit testing and semantics use that same layout.
This is a trusted host placement adapter, not markup geometry or a new wire
format, and grants no lifecycle or device authority.

`Scene::with_text_binding` borrows up to eight literal text replacements for
existing text bindings (each at most `MAX_LEAF_TEXT` bytes). It rejects missing
or duplicate bindings. Paint and semantic labels see the same borrowed text;
the compiled Document remains unchanged. This is suitable for fixed single-line
host slots whose metrics do not depend on text. Use ordinary `Document::bind`
for data-driven application layouts. Text never becomes markup. Semantic
records now expose the stable parent node ID as well as clipped geometry.


Compositor epochs (UI wire version 6): `Identity` is 40 bytes, ordered as
`epoch, owner, window, incarnation, revision` (five u64 words). Pixels carry the
same epoch in `surface::Target`; frozen layout and semantic records accompany
that sealed frame. Actions, scrolling captures and preceding-revision queues
must reject a different epoch even if all other identity words match. Rebuild
OS and SDK clients together. A restart retains the application's document and
session, requests a fresh render, and accepts a new seal before remapping the
window. A retained pre-restart bitmap is not a recovery publication.

## Shared native controls and live system themes

`compiler::compile` always applies `src/controls.css` first. The System Manager
is the reference: 32px buttons with 14px centered text, 8px radius and 1px border;
12px card/panel corners, 16px padding; 36px table rows; 8px value bars.
The common classes include `tab`, `card`, `panel`, `caption`, `table-head`,
`toolbar`, `list-row`, `muted`, `danger`, `warning` and `secondary`.

A `column-heading` is a button without a box that orders a list by its column.
The application keeps the order, because only it has the whole list. Compare
names with `osaiku_runtime::order::names` and end the heading of the chosen
column with `order::arrow`. Leave room for the arrow, 14 px, in its width:

```html
<button class="column-heading" id="sort-name" action="sort-name" bind:text="name-heading"></button>
```

`chip` is a filled pill as wide as its words: something granted, a state, a
count. It is 32 px tall with 16 px text in the accent; `chip-small` is 24 px
tall, for a row or a heading. `chip-neutral` is quiet, and filled with the
accent while it is selected; `chip-success`, `chip-warning` and `chip-error` say
how something stands. It is a text, or a row that holds one beside a dot or an
icon. `chips` holds any number of them in lines 8 px apart:

```html
<section class="chips">
  <p class="chip">Read selected files</p>
  <p class="chip chip-neutral">GPU</p>
</section>
```

`action` is a button on a card or beside one: 36 px tall, as wide as its
words, without a border. `action-toggle` is filled with the accent while it is
selected, `action-primary` always, for the one thing the window is about, and
`action-quiet` only while it has the focus, for tools that stand in a row.

A `button` can have a mark: `src` names an image as for `ui-icon`, and stands before the
words. With `icon-only` the words are not drawn, but who reads the window without seeing
it still gets them:

```html
<button id="open" class="action" action="open" src="tint-open" bind:text="open"></button>
<button id="stop" class="action action-square" action="stop" src="tint-stop" icon-only bind:text="stop"></button>
```

It is one element, and the mark is as high as 5/4 of the font size: 20 px beside
`text(body)`. A name that starts with `tint-` takes the button's colour, also while it is
chosen or disabled; another image keeps its own. `Node::set_icon` changes it in a bound
document. This needs WINDOW protocol 1.5.

Older views build the same from three elements, a list item of the class `action-line`:

```html
<ui-list-item id="stop" class="action action-line action-square" action="stop">
  <ui-icon id="stop-icon" class="action-icon" src="tint-stop"></ui-icon>
  <span id="stop-name" class="action-name" bind:text="stop"></span>
</ui-list-item>
```

There the mark is 20 px and takes the button's colour, so neither it nor the word gets
one of its own. `action-square` has room for a mark alone, 36 px each way, and
`action-round` is a circle of 52 px for what the window does most, with a mark
of 28 px, `action-icon-large`. A button cannot carry a hint of its own
([`ui-tooltip`](tooltips.md) is a separate help icon): only a mark that everybody
knows stands without its word. `action-name` keeps that word for who reads the
window without seeing it, such as the assistant, in one pixel of the button's
clear edge. While such a toggle is disabled bind `selected` false: its mark is
dimmed, but the accent under it is not.

`Layout::shorten` ends any text wider than its place in an ellipsis, by the
layout of the bound view.
`text_model::fitting` does it for a text whose width is known before the layout,
such as a name in a row that shares its room with others.

Application CSS normally describes layout. It remains a higher cascade origin
than SDK defaults, independently of selector specificity. Overrides are per
property, including state and responsive rules. A smaller native button needs
only `button { height:24px; font-size:text(tiny); }`; its remaining native skin survives.
A literal color intentionally stays unchanged across themes. To customize a
semantic color while following system preferences, use `color:theme(secondary)`
or `:root { --series:theme(secondary); }` with `color:var(--series)`.
The 112-rule/16KiB source limit applies to application CSS; SDK defaults are
separate. Rules never leak from one view into another.

Palette names: `text`, `muted`, `surface`, `card`, `line`, `track`, `selected`,
`accent`, `secondary`, `danger`, `warning`, `input`, `input-focus`, `grid`,
`accent-fill`, `content`, `soft`, `accent-text`, `pane`, `row`, `row-lit`,
`button`, `button-dim`, `rule`, `field`, `field-edge`. `content` is a window's content pane, the
list and the details beside it, set deeper than the `surface` of its toolbars
and sidebar. `soft` is text beside the main one, such as a row's other columns:
quieter than `text`, but meant to be read (Files uses it). `accent-text` is small
text in the accent's hue, such as what the current step is doing. The eight
after it are the start menu's layers for a window built like it (Files): a
`pane` holds a group under its heading and `rule`, `row`s and `button`s stand
on it, a picked row is `row-lit`, a button with nothing to act on `button-dim`,
and a search box is a `field` with a `field-edge`. On the dark base they are
translucent, so they keep the hue of what lies below. A document
naming one of them needs a system with this palette: an older one refuses the
unknown token. So does an older host with a busy value, a `fit-content` width, a
row that wraps or a child that shrinks.
`Theme::Dark` preserves the current System Manager palette. `Theme::Contrast`
is the system contrast profile. Tokens are resolved once per painted node,
not per pixel. There is no runtime CSS parser, global mutable stylesheet or
second themed copy of the document. Layout, bindings and input identities are
independent of palette selection.

`appearance` holds the desktop presets as data: Dark and Light chrome colors,
four accent sets (shell fill, `accent` and `selected` per base), four
background gradients and the taskbar transparency steps. The window
decoration constants, the OSAIKU shell recipes and the Dark palette's
surface, accent and selected tokens read their values from it.

The native host puts the selected palette in `GeometryOffer.theme`.
Surface records retain `VERSION = 7`; producer requests use
`REQUEST_VERSION = 8` to opt into `Theme::id_with_accent` (palette in the low
byte, accent + 1 in the next). `HostedRaster` uses both for the publication.
The kernel continues accepting v7 requests from installed older applications,
returning only palette IDs 0, 1 or 2. They retain their built-in accent.
BEGIN, SEAL and display admission compare the same negotiated palette view
and keep all window, resize, layout and armed-request identity checks.
An ordinary application package may outlive a system update; new palette
semantics must never be sent to an older producer without this opt-in.
`Theme::Contrast` remains available to SDK hosts.

Host-owned frame/panel/power recipes use `compile_unstyled` because their
explicit placement and decoration policy differ from application controls.
Custom canvas authors can also use this API; it does not bypass host permissions
or permit changing other windows. Native applications should use `compile`.


### Host-owned virtual grids

`virtual_grid::Config` plans fixed cells in a bounded row cache using the same
range planner as `virtual_list`. Supply column count, row stride, gap and total
items; `range(scroll, viewport_height, capacity)` clamps the offset and returns
the first item, item count and total extent. Bind only those items into recycled
cells and use `cell` for their full positions. Clip both painting and input to
the viewport. Keep stable item identity and the presented revision alongside
each cell; a recycled slot alone must never authorize an operation. Host-owned
grids can expose the existing SDK scrollbar by setting the container's content
height and scroll offset. I/O belongs to the provider's continuation; pointer
movement only updates/coalesces the requested range.

## Bounded tree view (Rust SDK)

`tree_view::Tree<N>` is an allocation-free reusable tree component over stable,
nonzero `u64` keys. Insert a parent before its children with `push(key, parent,
branch)`; parent 0 denotes a root. Capacity, duplicate keys, non-branch parents
and the shared maximum depth are checked. `visible()` yields preorder rows with
key, source index, depth, expanded and selected state. Children need not be
contiguous in the input. Bind only the visible range to ordinary SDK buttons.

`set_expanded`, `select` and `navigate(Navigation::...)` retain selection by key.
Collapsing an ancestor selects it. Refresh with `begin_refresh`, rebuild nodes,
then `finish_refresh`; surviving expansion/selection is retained and missing
keys are discarded. Hosts translate their input to the navigation API. Device
Manager uses disclosure/row actions, existing Tab/Enter, PageUp/PageDown and
scrollbars; this adds no new wire tag or keyboard protocol.

`tree_view::Geometry` supplies the bounded virtual range and disclosure/label
rectangles. Paint, input and clipping must share those rectangles. Stable tree
keys are UI identities, not capabilities: hosts must resolve a click against
its exact presented revision and recheck device/package authority themselves.
The Osaiku Device Manager is a concrete host-slot integration (`abi/src/devices_ui.rs`).

`text_model::bind_in_place` can bind a decoded trusted wire template in existing
Document storage with an 8 KiB text scratch buffer. It preserves static labels
and rejects missing bindings; discard partial output on error. It avoids keeping
a second full Document. `bind_into` retains its existing interface and shares
the binding implementation. Document wire major remains 11.
