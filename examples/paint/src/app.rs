//! The window: what the person does becomes jobs for the workers, and what they
//! bring back becomes the next frame. Nothing here takes long.
use crate::{
    engine::{Engine, Facts, Job, Made},
    icons, messages as m,
    painting::{History, WHITE},
};
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use osaiku_image::Error as FileError;
use osaiku_program::{
    files::{Done, Files, Scope, Trouble},
    pictures::Pictures,
    safety::{Care, Copy, Data, Keeper, Task},
    view::{List, Rows, View},
    worker::Worker,
};
use osaiku_runtime::{
    hosted::WindowApplication, log_write, monotonic_ms, process::ProcessEndpoint, threads::TaskPool,
};
use osaiku_ui::{
    image::ImageSet,
    input::{self, Event},
    language::Message,
    layout::Rect,
    menu::{self, Entry, Menu, Outcome, Tree},
    symbol,
    text_model::Text,
    text_size::length,
    virtual_list::{item_id, Items},
    Bindings, Error, Identity, Value,
};

/// One thread for the drawing and one for the safety copy.
static POOL: TaskPool<2> = TaskPool::new();
static TEMPLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/paint.ui.bin"));

/// A new drawing.
const SIZE: (u32, u32) = (760, 560);
/// The colours of the buttons from the left: the action, the binding for the
/// chosen one, and the colour, which is in the style sheet too.
const COLORS: [(u32, u32, u32); 8] = [
    (symbol("color-0"), symbol("color-0-on"), 0xff1f_2937),
    (symbol("color-1"), symbol("color-1-on"), 0xffdc_2626),
    (symbol("color-2"), symbol("color-2-on"), 0xffea_580c),
    (symbol("color-3"), symbol("color-3-on"), 0xffea_b308),
    (symbol("color-4"), symbol("color-4-on"), 0xff16_a34a),
    (symbol("color-5"), symbol("color-5-on"), 0xff25_63eb),
    (symbol("color-6"), symbol("color-6-on"), 0xff7c_3aed),
    (symbol("color-7"), symbol("color-7-on"), 0xffdb_2777),
];
const BAR: [Menu; 2] = [Menu::named("file"), Menu::named("edit")];
/// The list of lines and a row of it.
const LINES: u32 = symbol("lines");
const LINE: u32 = symbol("line");
const MAX_BRUSH: u32 = 64;
/// A change is in the safety copy after this time, also while painting goes on.
const SAFE_AFTER_MS: u64 = 2_000;
/// Leave most of the 256 MiB of the package for both drawings, their history, the
/// buffers of the workers, the safety copy and the window.
const MAX_FILE: u64 = 64 << 20;
/// The canvas is the only picture that changes.
const CANVAS: usize = 0;

/// The runtime keeps this value in a page of 4 KiB, so it only points to the rest.
pub struct Paint {
    view: View,
    window: Box<Window>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Brush,
    Eraser,
}
/// One file at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filing {
    No,
    Opening,
    /// With the revision that is in the file, once the engine has made it.
    Saving(Option<u64>),
}
/// The list of the lines as the last frame has it.
#[derive(Default)]
struct Lines {
    scroll: u32,
    rows: Rows,
    /// The texts of these rows.
    names: Vec<String>,
    history: History,
}
struct Window {
    engine: Worker<Engine>,
    /// For the engine, as soon as it is back.
    jobs: Vec<Job>,
    keeper: Worker<Keeper>,
    keeper_due: bool,
    /// All threads were busy, so ask again soon.
    refused: bool,

    facts: Facts,
    pictures: Pictures,
    /// The place for the canvas, and how much smaller than itself the drawing is.
    room: Rect,
    shrink: u32,

    menu: menu::State,
    focus: u32,
    tool: Tool,
    color: usize,
    brush: u32,
    /// The button is down on the canvas.
    painting: bool,
    /// The window has room for the list beside the canvas.
    is_wide: bool,
    lines: Lines,
    /// The command that waits for the answer whether the changes may be lost.
    question: Option<u32>,
    /// The person has given the changes up, and the window closes.
    leaves: bool,
    /// A destructive command waits for the revision of earlier edits.
    pending: Option<u32>,
    /// What the last command came to, and whether that is bad news.
    note: Option<(Message, bool)>,

    files: Files,
    /// The file of the drawing, which `save` replaces.
    home: Option<Scope>,
    filing: Filing,
    save_as: bool,
    /// The file that the engine reads now.
    opening: Option<(String, Scope)>,
    /// The name of the file of the drawing, empty for none.
    name: String,
    /// The revision that is in the file. A new drawing needs none.
    saved: u64,

    /// Whether the look for a safety copy of the last run is over.
    ready: bool,
    recovery_failed: bool,
    /// The revision in the safety copy.
    kept: Option<u64>,
    copying: bool,
    /// The work is in a file, and the keeper drops the copy.
    forgetting: bool,
    /// Since when there is a change that is not in the safety copy.
    unsafe_since: Option<u64>,
    /// Failed cleanup must wait before another attempt.
    retry_forget_at: Option<u64>,

    /// The texts with numbers, which the view borrows.
    brush_text: Text,
    size_text: Text,
}

impl Window {
    fn new() -> Self {
        let engine = Engine::new(SIZE.0, SIZE.1);
        let mut window = Self {
            facts: engine.facts,
            engine: Worker::new(engine, Engine::work),
            jobs: Vec::new(),
            keeper: Worker::new(Keeper::with_legacy(b""), Keeper::work),
            keeper_due: true,
            refused: false,
            // The second one is never shown: it is what the wheel presses.
            pictures: Pictures::new(&["picture-canvas", "picture-none"]),
            room: Rect::default(),
            shrink: 1,
            menu: menu::State::CLOSED,
            focus: 0,
            tool: Tool::Brush,
            color: 0,
            brush: 8,
            painting: false,
            is_wide: true,
            lines: Lines::default(),
            question: None,
            leaves: false,
            pending: None,
            note: None,
            files: Files::new(MAX_FILE, "drawing.png"),
            home: None,
            filing: Filing::No,
            save_as: false,
            opening: None,
            name: String::new(),
            saved: 0,
            ready: false,
            recovery_failed: false,
            kept: None,
            copying: false,
            forgetting: false,
            unsafe_since: None,
            retry_forget_at: None,
            brush_text: Text::EMPTY,
            size_text: Text::EMPTY,
        };
        window.send();
        window
    }
    fn is_unsaved(&self) -> bool {
        self.facts.revision != self.saved
    }
    fn caught_up(&self) -> bool {
        self.jobs.is_empty() && self.engine.is_home()
    }
    fn accepts_commands(&self) -> bool {
        self.ready && self.question.is_none() && self.pending.is_none()
    }
    /// The drawing is in a file or in the safety copy, all of it.
    fn is_safe(&self) -> bool {
        self.ready
            && self.caught_up()
            && (!self.is_unsaved() || self.kept == Some(self.facts.revision))
    }

    // What the person does

    fn event(&mut self, event: &Event) -> bool {
        let mut menu = self.menu;
        let outcome = menu.event(self, event);
        self.menu = menu;
        match outcome {
            Outcome::Taken(changed) => return changed,
            Outcome::Command(choice) => self.command(choice.action),
            Outcome::Ignored => match event.kind {
                input::FOCUS => self.focus = event.element,
                input::ACTIVATE if event.action == LINE => self.go_to(event.element),
                input::ACTIVATE => self.press(event.action),
                input::SCROLL => self.lines.scroll = event.value as u32,
                input::VALUE => self.brush = 1 + event.value as u32 * (MAX_BRUSH - 1) / 10_000,
                _ => {
                    // The new picture comes with the worker.
                    self.paint(event);
                    return false;
                }
            },
        }
        true
    }
    fn press(&mut self, action: u32) {
        let is = |name| action == symbol(name);
        if let Some(color) = COLORS.iter().position(|color| color.0 == action) {
            (self.color, self.tool) = (color, Tool::Brush);
        } else if is("brush") {
            self.tool = Tool::Brush;
        } else if is("eraser") {
            self.tool = Tool::Eraser;
        } else if action == input::WHEEL_UP {
            self.lines.scroll = self.lines.scroll.saturating_sub(3 * self.lines.rows.row);
        } else if action == input::WHEEL_DOWN {
            // The view knows where the list ends.
            self.lines.scroll += 3 * self.lines.rows.row;
        } else if is("discard") {
            if let Some(command) = self.question.take() {
                self.carry_out(command);
            }
        } else if is("stay") {
            self.question = None;
        } else {
            self.command(action);
        }
    }
    /// A row was pressed. Its name says which one it is in the list, and what that
    /// means is what the frame said that the person has seen.
    fn go_to(&mut self, row: u32) {
        // Tab and Enter go on from here. A press alone does not move the focus.
        self.focus = row;
        let Lines { rows, history, .. } = &self.lines;
        let pressed = |i: &u32| item_id(LINES, LINE, *i) == row;
        if let Some(i) = rows.range.clone().find(pressed) {
            if self.accepts_commands() && self.filing != Filing::Opening {
                self.jobs.push(Job::GoTo(history.fixed + i));
            }
        }
    }
    /// From a menu, a button or the keyboard.
    fn command(&mut self, action: u32) {
        let loses = [symbol("new"), symbol("open"), symbol("close")].contains(&action);
        if !self.accepts_commands() {
            return;
        }
        if loses {
            if self.filing != Filing::No {
                return;
            }
            if self.painting {
                self.painting = false;
                self.jobs.push(Job::Release);
            }
            if !self.caught_up() {
                self.pending = Some(action);
                return;
            }
            if self.is_unsaved() {
                self.question = Some(action);
                return;
            }
        }
        self.carry_out(action);
    }
    fn carry_out(&mut self, action: u32) {
        let is = |name| action == symbol(name);
        self.note = None;
        if is("undo") {
            self.jobs.push(Job::Undo);
        } else if is("redo") {
            self.jobs.push(Job::Redo);
        } else if self.filing != Filing::No {
            // The entries for files are off until this one is done.
        } else if is("new") {
            self.jobs.push(Job::New);
        } else if is("close") {
            (self.saved, self.leaves) = (self.facts.revision, true);
        } else if is("open") {
            self.filing = Filing::Opening;
            self.files.open();
        } else if is("save") || is("save-as") {
            self.filing = Filing::Saving(None);
            self.save_as = is("save-as");
            self.jobs.push(Job::Png);
        }
    }
    fn paint(&mut self, event: &Event) {
        let place = event.image_position().map(|(x, y)| {
            // The picture stands in the middle of its place.
            let (width, height) = self.pictures.size(CANVAS);
            let shrink = self.shrink as i32;
            // A partial block at the right or bottom has its own centre.
            // Coordinates in the margin must stay outside the drawing.
            let on = |at: u32, room: u32, length: u32, full: u32| {
                let index = at as i32 - (room as i32 - length as i32) / 2;
                let start = index * shrink;
                start + (full as i32 - start).clamp(0, shrink) / 2
            };
            (
                on(x, self.room.width, width, self.facts.size.0),
                on(y, self.room.height, height, self.facts.size.1),
            )
        });
        // Another drawing is on its way: what is painted now would be lost.
        let free = self.accepts_commands() && self.filing != Filing::Opening;
        match (event.kind, place) {
            (input::IMAGE_PRESS, Some(at)) if free => {
                self.painting = true;
                self.jobs.push(Job::Press {
                    at,
                    color: match self.tool {
                        Tool::Brush => COLORS[self.color].2,
                        Tool::Eraser => WHITE,
                    },
                    size: self.brush,
                });
            }
            (input::IMAGE_DRAG, Some(at)) if self.painting => self.jobs.push(Job::Drag(at)),
            (input::IMAGE_RELEASE, Some(at)) if self.painting => {
                self.painting = false;
                self.jobs.extend([Job::Drag(at), Job::Release]);
            }
            (input::IMAGE_CANCEL, _) if self.painting => {
                self.painting = false;
                self.jobs.push(Job::Cancel);
            }
            _ => {}
        }
    }

    // What the workers and the system bring

    fn poll(&mut self) -> bool {
        let now = monotonic_ms().unwrap_or(0);
        let mut changed = false;
        if self.keeper.returned() {
            self.take_from_keeper(now);
            changed = true;
        }
        if self.engine.returned() {
            self.take_from_engine();
            changed = true;
        }
        if let Some(done) = self.files.poll(now) {
            self.filed(done);
            changed = true;
        }
        if self.caught_up() {
            if let Some(action) = self.pending.take() {
                self.command(action);
                changed = true;
            }
        }
        self.leaves &= !self.is_unsaved();
        self.protect(now);
        self.send();
        changed
    }
    /// Start what waits for a worker, if the worker is here.
    fn send(&mut self) {
        if self.keeper_due && self.keeper.is_home() {
            self.keeper_due = !self.keeper.start(&POOL);
        }
        self.refused = self.keeper_due && self.keeper.is_home();
        let room = (self.room.width, self.room.height);
        if let Some(engine) = self.engine.value() {
            engine.jobs.append(&mut self.jobs);
            if !engine.jobs.is_empty() || engine.room != room {
                let previous = core::mem::replace(&mut engine.room, room);
                if !self.engine.start(&POOL) {
                    // A refused start leaves these edits in the queue, not
                    // in an idle worker that would look caught up.
                    let engine = self.engine.value().expect("a refused task stays here");
                    engine.room = previous;
                    self.jobs = core::mem::take(&mut engine.jobs);
                    self.refused = true;
                }
            }
        }
    }
    fn take_from_engine(&mut self) {
        let Some(engine) = self.engine.value() else {
            return;
        };
        if self.facts.history != engine.facts.history {
            // The line that was painted, undone or chosen last stays in sight.
            self.lines.scroll = self.lines.rows.reveal(engine.facts.history.done);
        }
        if self.facts.revision != engine.facts.revision
            && self.note.is_some_and(|(_, error)| !error)
        {
            self.note = None;
        }
        self.facts = engine.facts;
        if engine.is_new {
            let frame = &mut engine.frame;
            self.shrink = frame.shrink;
            let pixels = core::mem::take(&mut frame.pixels);
            // The old picture is the memory for the next one.
            let size = (frame.width.into(), frame.height.into());
            frame.pixels = self.pictures.show(CANVAS, size, pixels);
        }
        for made in core::mem::take(&mut engine.made) {
            match made {
                Made::New(revision) => {
                    self.saved = revision;
                    self.belongs_to(None);
                    self.name.clear();
                }
                Made::Opened(result) => self.opened(result),
                Made::Restored(revision) => {
                    if revision.is_some() {
                        self.kept = revision;
                        self.note = Some((m::RESTORED, false));
                    }
                }
                Made::Png(file, revision) => {
                    self.filing = Filing::Saving(Some(revision));
                    let name = self.proposal();
                    if self.save_as {
                        self.files.save_as(&name, file);
                    } else {
                        self.files.save(self.home.take(), &name, file);
                    }
                }
                Made::Copy(copy, revision) => {
                    if let Some(keeper) = self.keeper.value() {
                        // There is one drawing, so its number does not matter.
                        let copy = Copy {
                            key: 0,
                            title: String::new(),
                            data: Data::New(copy),
                        };
                        keeper.task = Task::Keep(vec![copy], revision);
                        self.keeper_due = true;
                    }
                }
            }
        }
    }
    fn take_from_keeper(&mut self, now: u64) {
        let Some(keeper) = self.keeper.value() else {
            return;
        };
        match core::mem::replace(&mut keeper.done, Care::Nothing) {
            Care::Found(copies) if copies.iter().all(|c| c.data.is_ok()) => {
                self.ready = true;
                self.recovery_failed = false;
                let copies = copies.into_iter().filter_map(|c| c.data.ok());
                self.jobs.extend(copies.map(Job::Restore));
            }
            Care::Found(_) | Care::ReadFailed(_) => {
                // Keep manual saves available without replacing the old copy.
                self.ready = true;
                self.recovery_failed = true;
                self.note = Some((m::READ_FAILED, true));
            }
            Care::Kept { result, .. } if self.forgetting => {
                (self.copying, self.forgetting) = (false, false);
                if result.is_ok() {
                    self.kept = None;
                    if self.note == Some((m::FORGET_FAILED, true)) {
                        self.note = None;
                    }
                } else {
                    // The old record may still be active. Retry after a delay.
                    self.retry_forget_at = Some(now.saturating_add(SAFE_AFTER_MS));
                    self.note = Some((m::FORGET_FAILED, true));
                }
            }
            Care::Kept {
                revision, result, ..
            } => {
                self.copying = false;
                match result {
                    Ok(missing) if missing.is_empty() => {
                        self.kept = Some(revision);
                        if matches!(self.note, Some((m::UNSAFE | m::FORGET_FAILED, true))) {
                            self.note = None;
                        }
                    }
                    result => {
                        let mut line = Text::EMPTY;
                        let words = format_args!("sdk-paint: safety copy: {result:?}\n");
                        let _ = core::fmt::write(&mut line, words);
                        log_write(line.as_str());
                        self.note = Some((m::UNSAFE, true));
                    }
                }
            }
            Care::Nothing => {}
        }
    }
    /// The drawing is that of this file from now on.
    fn belongs_to(&mut self, home: Option<Scope>) {
        if let Some(old) = core::mem::replace(&mut self.home, home) {
            self.files.release(old);
        }
    }
    fn filed(&mut self, done: Done) {
        let filing = core::mem::replace(&mut self.filing, Filing::No);
        match done {
            Done::Opened { name, bytes, scope } => {
                self.filing = Filing::Opening;
                self.opening = Some((name, scope));
                self.jobs.push(Job::Open(bytes));
            }
            Done::Saved { name, scope } => {
                self.belongs_to(Some(scope));
                if let Filing::Saving(Some(revision)) = filing {
                    self.saved = revision;
                }
                self.name = name;
                self.note = (!self.is_unsaved()).then_some((m::SAVED, false));
            }
            Done::Cancelled => {}
            Done::Failed(trouble, scope) => {
                if scope.is_some() {
                    self.home = scope;
                }
                let text = match trouble {
                    Trouble::Denied => m::DENIED,
                    Trouble::Changed => m::CHANGED,
                    Trouble::NoSpace => m::NO_SPACE,
                    Trouble::TooLarge => m::FILE_TOO_LARGE,
                    Trouble::NoMemory => m::NO_MEMORY,
                    Trouble::Failed => m::FAILED,
                };
                self.note = Some((text, true));
            }
        }
    }
    fn opened(&mut self, result: Result<u64, FileError>) {
        self.filing = Filing::No;
        let Some((name, scope)) = self.opening.take() else {
            return;
        };
        match result {
            Ok(revision) => {
                self.saved = revision;
                self.belongs_to(None);
                // Save writes PNG. It must not end up in a file of another kind.
                if name.to_ascii_lowercase().ends_with(".png") {
                    self.home = Some(scope);
                } else {
                    self.files.release(scope);
                }
                self.name = name;
            }
            Err(error) => {
                // The last drawing is still here, and so is its file.
                self.files.release(scope);
                let text = match error {
                    FileError::Size => m::TOO_LARGE,
                    FileError::Sink => m::NO_MEMORY,
                    _ => m::NO_PICTURE,
                };
                self.note = Some((text, true));
            }
        }
    }
    /// Keep a safety copy of what is in no file, and none of what is in one.
    fn protect(&mut self, now: u64) {
        if !self.ready || self.recovery_failed || self.copying {
            return;
        }
        if self.is_unsaved() {
            self.retry_forget_at = None;
        }
        if self.is_unsaved() && self.kept != Some(self.facts.revision) {
            let since = *self.unsafe_since.get_or_insert(now);
            if now - since >= SAFE_AFTER_MS {
                self.copy_now();
            }
            return;
        }
        self.unsafe_since = None;
        if !self.is_unsaved() && self.kept.is_some() {
            if self.retry_forget_at.is_some_and(|due| now < due) {
                return;
            }
            if let Some(keeper) = self.keeper.value() {
                self.retry_forget_at = None;
                keeper.task = Task::Keep(Vec::new(), 0);
                self.keeper_due = true;
                (self.copying, self.forgetting) = (true, true);
            }
        }
    }
    fn copy_now(&mut self) {
        if self.ready && !self.recovery_failed && !self.copying {
            self.copying = true;
            self.unsafe_since = None;
            self.jobs.push(Job::Copy);
        }
    }
    /// A name for the PNG file, of at most 64 bytes.
    fn proposal(&self) -> String {
        let stem = match self.name.rsplit_once('.') {
            Some((stem, _)) => stem,
            None if self.name.is_empty() => m::UNTITLED.text(),
            None => &self.name,
        };
        let mut end = stem.len().min(60);
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}.png", &stem[..end])
    }
}

impl Tree for Window {
    fn bar(&self) -> &[Menu] {
        &BAR
    }
    fn entries(&self, menu: u32, each: &mut dyn FnMut(Entry<'_>)) {
        let entry = |label: Message, action| Entry::new(label.text(), symbol(action)).icon(action);
        let calm = self.accepts_commands();
        let free = calm && self.filing == Filing::No;
        if menu == BAR[0].menu {
            each(entry(m::NEW, "new").keys("Ctrl+N").when(free));
            each(entry(m::OPEN, "open").keys("Ctrl+O").when(free));
            each(Entry::LINE);
            each(entry(m::SAVE, "save").keys("Ctrl+S").when(free));
            each(entry(m::SAVE_AS, "save-as").keys("Ctrl+Shift+S").when(free));
        } else if menu == BAR[1].menu {
            let History { done, undone, .. } = self.facts.history;
            let (undo, redo) = (calm && done != 0, calm && undone != 0);
            each(entry(m::UNDO, "undo").keys("Ctrl+Z").when(undo));
            each(entry(m::REDO, "redo").keys("Ctrl+Y").when(redo));
        }
    }
}
/// The rows of the list. The view asks only for those in `Rows::range`.
impl Items for Window {
    fn get(&self, _: u32, row: u32, name: u32) -> Option<Value<'_>> {
        if name == symbol("line-on") {
            return Some(Value::Bool(row == self.lines.history.done));
        }
        let at = row.checked_sub(self.lines.rows.range.start)?;
        Some(Value::Text(self.lines.names.get(at as usize)?))
    }
}
impl Bindings for Window {
    fn get(&self, name: u32) -> Option<Value<'_>> {
        let is = |text| name == symbol(text);
        if let Some(open) = self.menu.flag(&BAR, name) {
            return Some(Value::Bool(open));
        }
        if let Some(color) = COLORS.iter().position(|color| color.1 == name) {
            let on = self.tool == Tool::Brush && self.color == color;
            return Some(Value::Bool(on));
        }
        Some(if is("brush-on") {
            Value::Bool(self.tool == Tool::Brush)
        } else if is("eraser-on") {
            Value::Bool(self.tool == Tool::Eraser)
        } else if is("brush-size") {
            Value::Percent(Some(((self.brush - 1) * 10_000 / (MAX_BRUSH - 1)) as u16))
        } else if is("brush-text") {
            Value::Text(self.brush_text.as_str())
        } else if is("no-side") {
            Value::Bool(!self.is_wide)
        } else if is("no-question") {
            Value::Bool(self.question.is_none())
        } else if is("name") {
            Value::Text(match self.name.as_str() {
                "" => m::UNTITLED.text(),
                name => name,
            })
        } else if is("note") {
            let state = if self.is_unsaved() {
                m::UNSAVED
            } else {
                m::NOTHING
            };
            Value::Text(self.note.map_or(state, |note| note.0).text())
        } else if is("note-bad") {
            Value::Bool(self.note.is_some_and(|note| note.1))
        } else if is("size") {
            Value::Text(self.size_text.as_str())
        } else {
            return None;
        })
    }
}

/// The icons of this application and those of the menus.
static IMAGES: [ImageSet; icons::ICONS.len() + menu::icons::ICONS.len()] =
    menu::icons::after(&icons::ICONS);

impl WindowApplication for Paint {
    fn new() -> Self {
        Self {
            view: View::new(TEMPLATE),
            window: Box::new(Window::new()),
        }
    }
    fn event(&mut self, event: &Event) -> bool {
        let changed = self.window.event(event);
        self.window.send();
        changed
    }
    fn poll(&mut self) -> bool {
        self.window.poll()
    }
    /// The end of a task wakes the window. Everything else has to be asked for.
    fn poll_interval_us(&self) -> Option<u64> {
        let w = &self.window;
        let again = w.refused.then_some(10_000);
        let clock = w.unsafe_since.or(w.retry_forget_at).map(|_| 200_000);
        [again, clock, w.files.interval_us()]
            .into_iter()
            .flatten()
            .min()
    }
    fn render(&mut self, bytes: &mut [u8]) -> Result<usize, Error> {
        self.render_for_viewport(1000, 720, bytes)
    }
    fn render_for_viewport(
        &mut self,
        width: u32,
        height: u32,
        bytes: &mut [u8],
    ) -> Result<usize, Error> {
        let (view, w) = (&mut self.view, &mut *self.window);
        (w.brush_text, w.size_text) = (Text::EMPTY, Text::EMPTY);
        // A text that is too long is only cut.
        let _ = m::PIXELS.write(&mut w.brush_text, &[format_args!("{}", w.brush)]);
        let size = [
            format_args!("{}", w.facts.size.0),
            format_args!("{}", w.facts.size.1),
        ];
        let _ = m::SIZE.write(&mut w.size_text, &size);
        // A style can only make it narrow. `length` grows with the person's text.
        w.is_wide = width >= length(720);
        // The first row is the drawing before the first of these lines.
        let history = w.facts.history;
        let lines = List {
            id: LINES,
            total: 1 + history.done + history.undone,
            scroll: w.lines.scroll,
            height: None,
        };
        view.bind(w, m::DOMAIN)?;
        view.list(lines)?;
        view.arrange((width, height))?;
        let rows = view.rows(LINES)?;
        w.lines.names.clear();
        for row in rows.range.clone() {
            let mut name = String::new();
            if row == 0 {
                name.push_str(m::START.text());
            } else {
                let _ = m::LINE.write(&mut name, &[format_args!("{}", history.fixed + row)]);
            }
            w.lines.names.push(name);
        }
        if w.is_wide {
            w.lines.scroll = rows.scroll;
        }
        (w.lines.rows, w.lines.history) = (rows, history);
        w.room = view.room(symbol("canvas"));
        // A picture for this place comes from the engine.
        w.pictures.crop(CANVAS, (w.room.width, w.room.height));
        w.send();
        view.encode(&w.menu, w, w.focus, None, bytes)
    }
    fn submitted(&mut self, window: Identity) {
        self.window.files.window(window);
    }
    fn images(&self) -> &'static [ImageSet] {
        &IMAGES
    }
    fn pictures(&self) -> Option<&dyn osaiku_ui::image::PictureSource> {
        Some(&self.window.pictures)
    }
    /// The canvas is most of the window, and it is not drawn by the GPU.
    fn prefer_shared_surface(&self) -> bool {
        true
    }
    /// A double click on a picture in Files, see `opens` in `package.toml`.
    fn host_message(
        &mut self,
        _: ProcessEndpoint,
        message: &[u8],
        reply: &mut [u8],
    ) -> Option<usize> {
        let w = &mut *self.window;
        let free = w.accepts_commands()
            && !w.painting
            && w.caught_up()
            && w.filing == Filing::No
            && !w.is_unsaved();
        let length = w.files.host_message(free, message, reply)?;
        if w.files.is_busy() && w.filing == Filing::No {
            w.filing = Filing::Opening;
        }
        Some(length)
    }
    fn unsaved(&self) -> bool {
        self.window.is_unsaved()
    }
    /// The same question as before a new drawing.
    fn asked_to_close(&mut self) {
        self.window.question = None;
        self.window.command(symbol("close"));
    }
    /// Not before the safety copy is gone: nobody wants it back.
    fn closes(&self) -> bool {
        let w = &self.window;
        w.leaves && !w.is_unsaved() && w.kept.is_none() && !w.copying
    }
    /// The answer may be no: the safety copy follows at once.
    fn prepare_shutdown(&mut self) -> bool {
        let w = &mut *self.window;
        if !w.is_safe() {
            w.copy_now();
            w.send();
        }
        w.is_safe()
    }
}
