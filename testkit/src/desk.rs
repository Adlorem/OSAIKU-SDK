//! One window and the person in front of it.
use crate::{
    computer::{Place, Running},
    Computer, Picture,
};
use osaiku_runtime::{
    host,
    hosted::{
        attention::{Attention, PASTE_BYTES},
        fits, WindowApplication, STATE_BYTES,
    },
    launch::{Context, FIRST_DYNAMIC_APPLICATION, PACKAGE},
    process::{ProcessEndpoint, ProcessId},
    unsaved,
};
use osaiku_ui::{
    input::{self, Event, ImageHover, Key, Pointer, PointerPhase, Queue},
    language,
    layout::{Layout, Rect},
    paint::Scene,
    symbol,
    text_size::{self, Level},
    theme::Theme,
    tooltip,
    virtual_list::item_id,
    Document, Identity, Kind, MAX_WIRE,
};
use std::{
    boxed::Box,
    sync::atomic::{AtomicU64, Ordering},
    vec,
    vec::Vec,
};

/// A window that is still busy after so many frames or tasks never stops.
const TURNS: usize = 10_000;
/// How far `settle` moves the clock for an application that waits for something.
const PATIENCE_MS: u64 = 300;
/// An application that asks to be polled less often only looks at the time.
const WAITS_MS: u64 = 100;
/// The loop of the runtime looks at the clock at least this often.
const LOOK_MS: u64 = 200;

/// The window of the application `A`. One is open at a time in a process, as in
/// the system: a second test that opens one waits until the first is done.
///
/// A place is given in pixels from the upper left corner of the content, and an
/// element by its `id`. An element in a row of a virtual list is `LIST[ROW].ID`,
/// such as `lines[3].line-name` for the fourth row, counted from the start of the
/// list and not from the first row that is seen. An element that cannot be seen
/// cannot be pressed: the test ends with its name.
pub struct Desk<A: WindowApplication> {
    app: Option<Box<A>>,
    memory: crate::Memory,
    computer: Computer,
    attention: Box<Attention>,
    paste: Box<[u8; PASTE_BYTES]>,
    view: Box<Document>,
    wire: Vec<u8>,
    size: (u32, u32),
    theme: (Theme, Option<usize>),
    language: u64,
    text: Level,
    identity: Identity,
    pointer: Pointer,
    over: ImageHover,
    hover: tooltip::Hover,
    modifiers: u8,
    _running: Running,
}

impl Computer {
    /// Simulate Files sending an open request, without rendering a frame
    /// or polling the application. This lets a test interleave file transfers
    /// and worker completions. Call `opened` and `submitted` with the same window.
    pub fn offer_file(&self, app: &mut impl WindowApplication, name: &str) -> bool {
        let Some(scope) = self.hand_over(name) else {
            return false;
        };
        let sender = ProcessEndpoint::new(ProcessId(1), 1);
        let mut reply = [0; 256];
        let length = {
            let _scope = self.memory().enter();
            app.host_message(sender, &scope.encode(), &mut reply)
        };
        let accepted = length
            .and_then(|n| reply.get(..n))
            .is_some_and(|bytes| scope.accepted(bytes));
        if !accepted {
            self.revoke(scope.token);
        }
        accepted
    }
}

impl<A: WindowApplication> Desk<A> {
    /// Open the window on a new computer, with a content of this size.
    pub fn open(width: u32, height: u32) -> Self {
        Self::on(&Computer::new(), width, height)
    }
    /// Open the window on `computer`, which may know the application already.
    pub fn on(computer: &Computer, width: u32, height: u32) -> Self {
        static WINDOWS: AtomicU64 = AtomicU64::new(1);
        let turn = Computer::turn();
        assert!(
            fits::<A>(),
            "the application has {} bytes and may have {STATE_BYTES}: keep the rest in a Box",
            size_of::<A>()
        );
        let owner = ProcessEndpoint::new(ProcessId(100), 1);
        let identity = Identity {
            owner: owner.encode(),
            window: 3,
            incarnation: WINDOWS.fetch_add(1, Ordering::Relaxed),
            epoch: 1,
            revision: 0,
        };
        computer.opened(identity);
        let running = computer.start(turn);
        let mut context = Context {
            source: PACKAGE,
            application: FIRST_DYNAMIC_APPLICATION,
            generation: 1,
            release: 1,
            policy_epoch: 1,
            permissions: computer.permissions(),
            owner: owner.encode(),
            publisher: [1; 32],
            digest: [2; 32],
            ..Context::EMPTY
        };
        let package = b"com.example.testkit";
        context.package[..package.len()].copy_from_slice(package);
        let mut desk = Self {
            app: Some(Box::new(computer.memory().run(|| A::launched(&context)))),
            memory: computer.memory(),
            computer: computer.clone(),
            attention: Box::new(Attention::EMPTY),
            paste: Box::new([0; PASTE_BYTES]),
            view: Box::new(Document::EMPTY),
            wire: vec![0; MAX_WIRE],
            size: (width, height),
            theme: (Theme::Dark, None),
            language: language::current(),
            text: text_size::level(),
            identity,
            pointer: Pointer::EMPTY,
            over: ImageHover::EMPTY,
            hover: tooltip::Hover::EMPTY,
            modifiers: 0,
            _running: running,
        };
        desk.draw();
        desk.settle();
        desk
    }
    /// The application itself, for what the window does not show.
    pub fn app(&mut self) -> &mut A {
        self.app.as_mut().expect("the window is open")
    }
    pub fn computer(&self) -> &Computer {
        &self.computer
    }

    // Time and work

    /// Lay out and hand over a frame, as after every change of the window.
    fn draw(&mut self) {
        let (width, height) = self.size;
        let _scope = self.memory.enter();
        let app = self.app.as_mut().expect("the window is open");
        if self.language != language::current() {
            self.language = language::current();
            app.language_changed(self.language);
        }
        if self.text != text_size::level() {
            self.text = text_size::level();
            app.text_size_changed(self.text);
        }
        app.theme(self.theme.0, self.theme.1);
        let length = app
            .render_for_viewport(width, height, &mut self.wire)
            .unwrap_or_else(|error| panic!("the view is refused: {error:?}"));
        Document::decode_into(&self.wire[..length], &mut self.view)
            .unwrap_or_else(|error| panic!("the system refuses this view: {error:?}"));
        if app.tooltips() && self.attention.tooltip.active() {
            let scroll = self.view.nodes.each_ref().map(|node| node.scroll_y);
            let layout = Layout::compute(&self.view, width, height, &scroll).expect("a layout");
            self.attention.tooltip.apply(&mut self.view, &layout);
        }
        app.before_submit();
        self.identity.revision += 1;
        app.submitted(self.identity);
    }
    /// One turn of the window: what is new, and a frame if anything is.
    fn turn(&mut self) -> bool {
        let now = Some(self.computer.now_ms());
        let _scope = self.memory.enter();
        let app = self.app.as_mut().expect("the window is open");
        let changed = app.poll() | self.attention.tick(&mut **app, self.identity, now);
        if changed {
            self.draw();
        }
        changed
    }
    /// Until no worker runs and nothing more changes. The clock stands still.
    /// True when anything happened.
    fn rest(&mut self) -> bool {
        for turn in 0..TURNS {
            let (_, ended) = host::work();
            if !self.turn() && !host::wait(ended) {
                return turn != 0;
            }
        }
        panic!("the window never comes to rest");
    }
    /// Wait until the window has come to rest: no worker runs and nothing more
    /// changes. Where the application asks to be polled ten times a second or
    /// more, up to 0.3 seconds pass.
    ///
    /// Everything a person does here is followed by it, except for `press`,
    /// `move_to` and `release`.
    pub fn settle(&mut self) {
        self.rest();
        let mut passed = 0;
        for _ in 0..TURNS {
            let step = {
                let _scope = self.memory.enter();
                self.app().poll_interval_us().map(|us| us.div_ceil(1000))
            };
            let Some(step) = step.filter(|ms| *ms <= WAITS_MS && passed < PATIENCE_MS) else {
                return;
            };
            let step = step.max(1);
            self.computer.advance(step);
            passed = if self.rest() { 0 } else { passed + step };
        }
        panic!("the window never comes to rest");
    }
    /// Let time pass, and with it whatever the application does after a while.
    pub fn advance(&mut self, ms: u64) {
        let end = self.computer.now_ms() + ms;
        loop {
            self.rest();
            let left = end - self.computer.now_ms();
            if left == 0 {
                break;
            }
            let step = {
                let _scope = self.memory.enter();
                self.app().poll_interval_us().map(|us| us.div_ceil(1000))
            };
            let step = step.unwrap_or(LOOK_MS).clamp(1, LOOK_MS);
            self.computer.advance(left.min(step));
        }
    }

    // The person

    fn deliver(&mut self, event: Event) -> bool {
        event
            .validate(self.identity, &self.view)
            .unwrap_or_else(|error| panic!("the system refuses {event:?}: {error:?}"));
        let now = Some(self.computer.now_ms());
        let _scope = self.memory.enter();
        let app = self.app.as_mut().expect("the window is open");
        let changed = self
            .attention
            .event(&mut **app, event, now, &mut self.paste);
        if changed {
            self.draw();
        }
        changed
    }
    fn phase(&mut self, phase: PointerPhase, x: i32, y: i32) {
        let mut pointer = core::mem::replace(&mut self.pointer, Pointer::EMPTY);
        let event = pointer.event(&self.view, &self.scene(), self.identity, phase, x, y);
        self.pointer = pointer;
        if let Some(event) = event {
            self.deliver(event.with_modifiers(&self.view, self.modifiers));
        }
    }
    /// Move the pointer to a place, press the button and keep it down. No worker
    /// is waited for.
    pub fn press(&mut self, x: i32, y: i32) {
        self.move_to(x, y);
        self.phase(PointerPhase::Press, x, y);
    }
    /// Move the pointer, with the button down or not.
    pub fn move_to(&mut self, x: i32, y: i32) {
        if self.pointer.captured() {
            return self.phase(PointerPhase::Move, x, y);
        }
        // As the system does: pictures that follow the pointer, then help and
        // the entries of an open menu.
        let mut queue = Queue::EMPTY;
        let mut over = core::mem::replace(&mut self.over, ImageHover::EMPTY);
        let mut hover = self.hover;
        let scene = self.scene();
        over.motion(&self.view, &scene, self.identity, x, y, &mut queue)
            .expect("room for one movement");
        let rests = hover.event(&self.view, scene.layout(), self.identity, Some((x, y)));
        (self.over, self.hover) = (over, hover);
        self.pass_on(queue, rests);
    }
    /// What a movement of the pointer means for pictures, and then for help.
    fn pass_on(&mut self, mut queue: Queue, rests: Option<Event>) {
        let mut next = || queue.take_event(&[(self.identity, &self.view)]);
        // It can leave one picture and enter another.
        for event in [next(), next(), rests].into_iter().flatten() {
            let event = event.with_modifiers(&self.view, self.modifiers);
            // The one before can have changed the view.
            self.deliver(Event {
                target: self.identity,
                ..event
            });
        }
    }
    pub fn release(&mut self, x: i32, y: i32) {
        self.phase(PointerPhase::Release, x, y);
    }
    /// The window loses the pointer, as when another window comes to the front
    /// while the button is down. What was dragged is cancelled.
    pub fn lose_pointer(&mut self) {
        self.phase(PointerPhase::Cancel, 0, 0);
        let mut queue = Queue::EMPTY;
        self.over
            .leave(&self.view, self.identity, &mut queue)
            .expect("room for one movement");
        let rests = self.hover.leave(&self.view, self.identity);
        self.pass_on(queue, rests);
        self.settle();
    }
    /// Move the pointer to a place and leave it there.
    pub fn hover(&mut self, x: i32, y: i32) {
        self.move_to(x, y);
        self.settle();
    }
    /// Press at the first point, go through the others and release at the last.
    pub fn drag(&mut self, points: &[(i32, i32)]) {
        let (first, last) = (points[0], points[points.len() - 1]);
        self.press(first.0, first.1);
        self.settle();
        for (x, y) in &points[1..] {
            self.move_to(*x, *y);
            self.settle();
        }
        self.release(last.0, last.1);
        self.settle();
    }
    pub fn click_at(&mut self, x: i32, y: i32) {
        self.drag(&[(x, y)]);
    }
    /// Press and release in the middle of an element.
    pub fn click(&mut self, id: &str) {
        let (x, y) = self.middle(id);
        self.click_at(x, y);
    }
    /// Choose from the open menu by the words of an entry. With a submenu open
    /// that is the last one.
    pub fn choose(&mut self, words: &str) {
        let nodes = &self.view.nodes;
        let items = self.items();
        let menu = items.last().map(|i| nodes[*i].parent);
        let found = items
            .into_iter()
            .filter(|i| Some(nodes[*i].parent) == menu)
            .find(|i| label(&self.view, *i).contains(words))
            .unwrap_or_else(|| panic!("no entry {words:?} in {:?}", self.entries()));
        let (x, y) = middle(self.scene().layout().nodes[found].clip, words);
        self.click_at(x, y);
    }
    /// Press the secondary button there. False when nothing in the window takes it,
    /// not even an open menu, which it closes.
    pub fn context_at(&mut self, x: i32, y: i32) -> bool {
        self.move_to(x, y);
        let event = input::secondary_event(&self.view, &self.scene(), self.identity, x, y);
        let taken = event.is_some();
        if let Some(event) = event {
            self.deliver(event.with_modifiers(&self.view, self.modifiers));
        }
        self.settle();
        taken
    }
    /// Press it in the middle of an element.
    pub fn context(&mut self, id: &str) -> bool {
        let (x, y) = self.middle(id);
        self.context_at(x, y)
    }
    /// Turn the mouse wheel by one step, away from the person or towards them, with
    /// the keys that [`Self::hold`] holds.
    pub fn wheel(&mut self, up: bool) {
        let phase = if up {
            PointerPhase::WheelUp
        } else {
            PointerPhase::WheelDown
        };
        let event = input::wheel_event(
            &self.view,
            &self.scene(),
            self.identity,
            phase,
            self.modifiers,
        );
        if let Some(event) = event {
            self.deliver(event);
        }
        self.settle();
    }
    /// Press a key. False when nothing in the window takes it.
    pub fn key(&mut self, key: Key) -> bool {
        let event = input::key_event(&self.view, &self.scene(), self.identity, key);
        let taken = event.is_some();
        if let Some(event) = event {
            self.deliver(event);
        }
        self.settle();
        taken
    }
    /// Press the keys of a command: `save`, `save-as`, `open`, or one of
    /// [`input::COMMANDS`], such as `undo`, `copy` and `paste`. Delete and Ctrl+A
    /// are keys: `Key::Edit(edit::DELETE)` with `osaiku_ui::text_area::edit`.
    ///
    /// False when nothing takes it. An image with `key-input` takes every command
    /// that no control and no menu entry has.
    pub fn command(&mut self, name: &str) -> bool {
        let known = ["save", "save-as", "open"].contains(&name) || input::COMMANDS.contains(&name);
        assert!(known, "{name} is no command of the keyboard");
        self.key(Key::Shortcut(symbol(name)))
    }
    /// Type into whatever has the focus.
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            assert!(self.key(Key::Character(c)), "nothing takes {c:?}");
        }
    }
    /// Hold these keys from now on: `input::keys::SHIFT`, `CONTROL`, `ALT`.
    pub fn hold(&mut self, modifiers: u8) {
        self.modifiers = modifiers;
    }

    // Files

    /// Choose this file of the computer for the application.
    pub fn choose_file(&mut self, name: &str) {
        self.computer.choose(name, Place::Disk);
        self.settle();
    }
    /// The same with a file on a USB stick. The last part of a longer file that is
    /// saved there counts only when it was sent several times.
    pub fn choose_usb_file(&mut self, name: &str) {
        self.computer.choose(name, Place::Stick);
        self.settle();
    }
    /// The same with a file that can only be read, such as one on a disk with NTFS.
    pub fn choose_read_only_file(&mut self, name: &str) {
        self.computer.choose(name, Place::ReadOnly);
        self.settle();
    }
    /// Save under this name, if need be in place of the file that has it.
    pub fn save_as(&mut self, name: &str) {
        self.computer.save_as(name, Place::Disk);
        self.settle();
    }
    /// The same in a folder of a USB stick.
    pub fn save_on_usb(&mut self, name: &str) {
        self.computer.save_as(name, Place::Stick);
        self.settle();
    }
    /// Close the Files window without a choice.
    pub fn cancel_file(&mut self) {
        self.computer.cancel();
        self.settle();
    }
    /// Open a file in Files with this application. False when it does not take
    /// the file.
    pub fn hand_over(&mut self, name: &str) -> bool {
        let accepted = self.computer.clone().offer_file(self.app(), name);
        self.settle();
        accepted
    }
    /// Give this browser an address that a person has chosen it for. False when it does
    /// not take the address.
    pub fn hand_over_address(&mut self, address: &str) -> bool {
        let computer = self.computer.clone();
        let offer = computer.hand_over_address(address);
        let sender = ProcessEndpoint::new(ProcessId(1), 1);
        let mut reply = [0; 256];
        let length = {
            let _scope = computer.memory().enter();
            self.app().host_message(sender, &offer.encode(), &mut reply)
        };
        self.settle();
        length
            .and_then(|n| reply.get(..n))
            .is_some_and(|bytes| offer.0.accepted(bytes))
    }

    // The desktop

    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = (width, height);
        self.draw();
        self.settle();
    }
    /// Change the palette of the desktop and its accent.
    pub fn dress(&mut self, theme: Theme, accent: Option<usize>) {
        self.theme = (theme, accent);
        self.draw();
        self.settle();
    }
    /// Change the language of the desktop: `language::EN`, or a [`translation`]
    /// of the program. It stays for the tests that follow in this process, so change
    /// it back.
    ///
    /// [`translation`]: crate::translation
    pub fn speak(&mut self, language: u64) {
        assert!(
            language::current() == language || language::select(language),
            "no such language here"
        );
        self.draw();
        self.settle();
    }
    /// Change the size of the text, such as `Level::Largest`. The system makes the
    /// window larger by the same step where the screen has room for that, so ask for
    /// `resize` too. It stays for the tests that follow in this process, as a
    /// language does.
    pub fn enlarge(&mut self, level: Level) {
        text_size::select(level);
        self.draw();
        self.settle();
    }
    /// The window closes, see `press_close` for the button. In the system the
    /// process ends here, and the application may not get a turn at all: see `crash`.
    pub fn close(mut self) -> Computer {
        let _scope = self.memory.enter();
        self.app().closing();
        self.crash()
    }
    /// The process ends without a word, as after a failure or a power cut. Its
    /// workers finish the task they are at.
    pub fn crash(self) -> Computer {
        self.computer.clone()
    }
    /// The person presses the close button. True when the window closes, because the
    /// application has no unsaved work. Otherwise it was asked, and the window stays:
    /// see `has_closed`.
    pub fn press_close(&mut self) -> bool {
        let unsaved = {
            let _scope = self.memory.enter();
            let app = self.app();
            let unsaved = app.unsaved();
            if unsaved {
                app.asked_to_close();
            }
            unsaved
        };
        if unsaved {
            self.draw();
            self.settle();
        }
        !unsaved
    }
    /// Whether the application is done with its window, which then closes.
    pub fn has_closed(&mut self) -> bool {
        let _scope = self.memory.enter();
        self.app().closes()
    }
    /// The computer is about to stop, or the person logs out. As the system does,
    /// this asks an application with unsaved work for five seconds. True when that
    /// can go on.
    pub fn may_shut_down(&mut self) -> bool {
        let end = self.computer.now_ms() + unsaved::LIMIT_MS;
        loop {
            let ready = {
                let _scope = self.memory.enter();
                let app = self.app();
                !app.unsaved() || app.prepare_shutdown()
            };
            if ready {
                return true;
            }
            self.draw();
            if self.computer.now_ms() >= end {
                return false;
            }
            self.advance(LOOK_MS);
        }
    }

    // What there is to see

    /// The window as it is painted, with its layout.
    pub fn scene(&self) -> Scene<'_> {
        let app = self.app.as_ref().expect("the window is open");
        let scene = Scene::from_document(&self.view, self.size.0, self.size.1)
            .expect("the last frame has a layout")
            .with_theme(self.theme.0)
            .with_accent(self.theme.1)
            .with_images(app.images())
            .with_pictures(app.pictures());
        let scene = match app.letters() {
            Some((element, letters)) => scene.with_letters(element, letters),
            None => scene,
        };
        match app.private_text() {
            Some((element, text)) => scene.with_private_text(element, text),
            None => scene,
        }
    }
    pub fn picture(&self) -> Picture {
        Picture::of(&self.scene(), self.size.0, self.size.1)
    }
    pub fn view(&self) -> &Document {
        &self.view
    }
    /// The number of frames so far, to see whether something draws too often.
    pub fn frames(&self) -> u64 {
        self.identity.revision
    }
    fn index(&self, id: &str) -> Option<usize> {
        let wanted = match id.split_once('[') {
            None => symbol(id),
            Some((list, rest)) => {
                let (row, id) = rest.split_once("].").expect("LIST[ROW].ID");
                let row = row.parse().expect("the number of a row");
                item_id(symbol(list), symbol(id), row)
            }
        };
        let nodes = &self.view.nodes[..self.view.len as usize];
        nodes.iter().position(|n| n.id == wanted)
    }
    fn known(&self, id: &str) -> usize {
        self.index(id).unwrap_or_else(|| panic!("no element {id}"))
    }
    /// The part of an element that can be seen, empty when nothing can.
    pub fn place(&self, id: &str) -> Rect {
        let node = self.scene().layout().nodes[self.known(id)];
        if node.hidden {
            Rect::default()
        } else {
            node.clip
        }
    }
    pub fn middle(&self, id: &str) -> (i32, i32) {
        middle(self.place(id), id)
    }
    /// Whether there is such an element and some of it can be seen.
    pub fn shown(&self, id: &str) -> bool {
        self.index(id).is_some() && {
            let place = self.place(id);
            place.width != 0 && place.height != 0
        }
    }
    pub fn text(&self, id: &str) -> &str {
        self.view.text_of(self.known(id))
    }
    /// The flags of an element, such as `osaiku_ui::state::DISABLED`.
    pub fn state(&self, id: &str) -> u8 {
        self.view.nodes[self.known(id)].state
    }
    /// The words of the open menus' entries, in their order.
    pub fn entries(&self) -> Vec<&str> {
        let items = self.items().into_iter();
        items.map(|i| label(&self.view, i)).collect()
    }
    fn items(&self) -> Vec<usize> {
        let scene = self.scene();
        let shown = |i: &usize| {
            self.view.nodes[*i].kind == Kind::MenuItem && !scene.layout().nodes[*i].hidden
        };
        (0..self.view.len as usize).filter(shown).collect()
    }
}
impl<A: WindowApplication> Drop for Desk<A> {
    fn drop(&mut self) {
        // The next window must not meet the workers of this one.
        loop {
            let (running, ended) = host::work();
            if running == 0 || !host::wait(ended) {
                break;
            }
        }
        self.app = None;
    }
}

/// The words of a menu entry, without its keys.
fn label(view: &Document, index: usize) -> &str {
    view.text_of(index).split('\t').next().unwrap_or("")
}
fn middle(place: Rect, name: &str) -> (i32, i32) {
    assert!(
        place.width != 0 && place.height != 0,
        "{name} cannot be seen"
    );
    (
        place.x + place.width as i32 / 2,
        place.y + place.height as i32 / 2,
    )
}
