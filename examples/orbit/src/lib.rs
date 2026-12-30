//! Two Julia-set documents. Background jobs always carry the document and
//! revision they started from. Switching tabs never retargets a job.
#![cfg_attr(target_os = "none", no_std)]
extern crate alloc;
mod art;
mod model;
mod session;
// Use the very same generic helpers as Paint. When copying the example,
// copy these two source files into src/ and remove their path attributes.
#[allow(dead_code)]
#[path = "../../paint/src/files.rs"]
mod files;
#[path = "../../paint/src/worker.rs"]
mod worker;

#[allow(dead_code)]
mod m {
    include!(concat!(env!("OUT_DIR"), "/messages.rs"));
}

use alloc::{boxed::Box, string::String, vec::Vec};
use art::{Export, Failure, Preview, Size, Stop};
use files::{Done, Files, Trouble};
use model::{Document, Recipe, Ticket, START};
use osaiku_runtime::{
    hosted::WindowApplication, monotonic_ms, packaged::PackagedView, threads::TaskPool,
};
use osaiku_ui::{
    image::{FrameImage, PictureSource},
    input::{self, Event},
    language::Message,
    symbol, Bindings, Error, Identity, Value,
};
use session::Session;
use worker::Worker;

static POOL: TaskPool<3> = TaskPool::new();
static VIEW: PackagedView = PackagedView::new();
static TEMPLATE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/orbit.ui.bin"));

pub struct Orbit(Box<Studio>);
struct Studio {
    docs: [Document; 2],
    tab: usize,
    focus: u32,
    preview: Worker<Preview>,
    drawing: Option<(Ticket, Size)>,
    shown: Option<(Ticket, Size)>,
    size: Size,
    pixels: Vec<u32>,
    render: Worker<Export>,
    rendering: Option<(Ticket, Stop)>,
    files: Files,
    writing: Option<Ticket>,
    session: Worker<Session>,
    ready: bool,
    failed: bool,
    saved: [Recipe; 2],
    retry: bool,
    note: Message,
    settings: String,
}
impl Studio {
    fn recipes(&self) -> [Recipe; 2] {
        self.docs.each_ref().map(|d| d.recipe)
    }
    fn current(&self) -> Ticket {
        self.docs[self.tab].ticket(self.tab)
    }
    fn needs_save(&self) -> bool {
        self.recipes() != self.saved
    }
    fn uncommitted(&self) -> bool {
        !self.session.is_home() || self.needs_save()
    }
    fn start(&mut self) {
        self.retry = false;
        if !self.failed && self.session.is_home() && (!self.ready || self.needs_save()) {
            let job = if self.ready {
                Session::Save(self.recipes())
            } else {
                Session::Load
            };
            *self.session.value().unwrap() = job;
            self.retry = !self.session.start(&POOL);
        }
        if !self.ready {
            return;
        }
        if let Some((ticket, _)) = &self.rendering {
            if let Some(job) = self.render.value() {
                job.doc = self.docs[ticket.tab].recipe;
                self.retry |= !self.render.start(&POOL);
            }
        }
        let needed = (self.current(), self.size);
        if self.size.0 > 0 && self.shown != Some(needed) && self.preview.is_home() {
            self.preview.value().unwrap().input = Some((self.docs[self.tab].recipe, self.size));
            if self.preview.start(&POOL) {
                self.drawing = Some(needed)
            } else {
                self.retry = true
            }
        }
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        if self.session.returned() {
            changed = true;
            match *self.session.value().unwrap() {
                Session::Loaded(Ok(snapshot)) => {
                    if let Some(recipes) = snapshot {
                        self.saved = recipes;
                        self.docs = recipes.map(Document::new);
                        self.note = m::RESTORED;
                    }
                    self.ready = true;
                }
                Session::Saved(recipes, true) => self.saved = recipes,
                _ => self.failed = true,
            }
        }
        if self.preview.returned() {
            changed = true;
            let key = self.drawing.take().unwrap();
            if key == (self.current(), self.size) {
                let result = self.preview.value().unwrap();
                self.shown = Some(key);
                if result.failed {
                    self.note = m::MEMORY;
                    self.pixels.clear();
                } else {
                    core::mem::swap(&mut self.pixels, &mut result.pixels);
                }
            }
        }
        if self.render.returned() {
            changed = true;
            let (ticket, stop) = self.rendering.take().unwrap();
            let job = self.render.value().unwrap();
            let result = core::mem::replace(&mut job.result, Err(Failure::Cancelled));
            self.note = if !ticket.valid(&self.docs) {
                m::STALE
            } else if stop.check().is_err() {
                // Cancel also wins when the worker just finished but the
                // window has not yet started a file transaction.
                m::CANCELLED
            } else {
                match result {
                    Ok(bytes) => {
                        self.writing = Some(ticket);
                        self.files
                            .save_as(["Lagoon.png", "Ember.png"][ticket.tab], bytes);
                        m::WRITING
                    }
                    Err(Failure::Memory) => m::MEMORY,
                    Err(Failure::Cancelled) => m::CANCELLED,
                }
            };
        }
        if let Some(done) = self.files.poll(monotonic_ms().unwrap_or(0)) {
            changed = true;
            let source = self.writing.take().unwrap();
            self.note = match done {
                Done::Saved { scope, .. } => {
                    self.files.release(scope);
                    if source.valid(&self.docs) {
                        m::DONE
                    } else {
                        m::OLD
                    }
                }
                Done::Failed(Trouble::NoSpace) => m::FULL,
                Done::Cancelled => m::CANCELLED,
                _ => m::FAILED,
            };
        }
        self.start();
        changed
    }
    fn event(&mut self, event: &Event) -> bool {
        if event.kind == input::FOCUS {
            self.focus = event.element;
            return true;
        }
        if event.kind != input::ACTIVATE {
            return false;
        }
        let a = event.action;
        self.focus = event.element;
        if a == symbol("retry") && self.failed {
            self.failed = false;
            return true;
        }
        if !self.ready {
            return false;
        }
        if a == symbol("lagoon") || a == symbol("ember") {
            self.tab = usize::from(a == symbol("ember"));
            return true;
        }
        if a == symbol("cancel") {
            if let Some((_, stop)) = &self.rendering {
                stop.request();
            }
            return true;
        }
        if a == symbol("export") {
            if self.rendering.is_some() || self.writing.is_some() {
                return false;
            }
            let stop = Stop::default();
            self.render.value().unwrap().stop = stop.clone();
            self.rendering = Some((self.current(), stop));
            return true;
        }
        let doc = &mut self.docs[self.tab];
        let mut recipe = doc.recipe;
        if a == symbol("shape") {
            recipe.shape = (recipe.shape + 1) % 4;
        } else if a == symbol("color") {
            recipe.palette = (recipe.palette + 1) % 3;
        } else if a == symbol("zoom") {
            recipe.zoom = (recipe.zoom + 1) % 5;
        } else if a == symbol("undo") {
            let Some(previous) = doc.previous else {
                return false;
            };
            recipe = previous;
        } else {
            return false;
        }
        doc.edit(recipe);
        if let Some((ticket, stop)) = &self.rendering {
            if !ticket.valid(&self.docs) {
                stop.request();
            }
        }
        self.note = m::SAFE;
        true
    }
    fn report(&self) -> Message {
        if self.failed {
            return if self.ready { m::UNSAFE } else { m::BLOCKED };
        }
        if !self.ready {
            return m::LOADING;
        }
        if self.uncommitted() {
            return m::SAVING;
        }
        if self.rendering.is_some() {
            return m::RENDER;
        }
        if self.writing.is_some() {
            return m::WRITING;
        }
        self.note
    }
}
impl Bindings for Studio {
    fn get(&self, key: u32) -> Option<Value<'_>> {
        let yes = if key == symbol("locked") {
            !self.ready
        } else if key == symbol("busy") {
            !self.ready || self.rendering.is_some() || self.writing.is_some()
        } else if key == symbol("idle") {
            self.rendering.is_none()
        } else if key == symbol("healthy") {
            !self.failed
        } else if key == symbol("first") {
            self.tab == 0
        } else if key == symbol("second") {
            self.tab == 1
        } else if key == symbol("no-undo") {
            self.docs[self.tab].previous.is_none()
        } else if key == symbol("settings") {
            return Some(Value::Text(&self.settings));
        } else if key == symbol("report") {
            return Some(Value::Text(self.report().text()));
        } else {
            return None;
        };
        Some(Value::Bool(yes))
    }
}
impl PictureSource for Studio {
    fn picture(&self, name: &str) -> Option<FrameImage<'_>> {
        if name != "picture-orbit" {
            return None;
        }
        let (width, height) = self
            .shown
            .filter(|(t, s)| t.tab == self.tab && *s == self.size && !self.pixels.is_empty())
            .map_or((0, 0), |(_, size)| size);
        Some(FrameImage {
            width,
            height,
            pixels: &self.pixels[..width as usize * height as usize],
        })
    }
}
impl WindowApplication for Orbit {
    fn new() -> Self {
        let mut app = Self(Box::new(Studio {
            docs: START.map(Document::new),
            tab: 0,
            focus: 0,
            preview: Worker::new(Preview::default(), Preview::work),
            drawing: None,
            shown: None,
            size: (0, 0),
            pixels: Vec::new(),
            render: Worker::new(
                Export {
                    doc: START[0],
                    stop: Stop::default(),
                    result: Err(Failure::Cancelled),
                },
                Export::work,
            ),
            rendering: None,
            files: Files::new(),
            writing: None,
            session: Worker::new(Session::Load, Session::work),
            ready: false,
            failed: false,
            saved: START,
            retry: false,
            note: m::READY,
            settings: String::new(),
        }));
        app.0.start();
        app
    }
    fn submitted(&mut self, id: Identity) {
        self.0.files.window(id)
    }
    fn event(&mut self, event: &Event) -> bool {
        let changed = self.0.event(event);
        self.0.start();
        changed
    }
    fn poll(&mut self) -> bool {
        self.0.poll()
    }
    fn poll_interval_us(&self) -> Option<u64> {
        if self.0.retry {
            Some(10_000)
        } else {
            self.0.files.interval_us()
        }
    }
    fn render(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        self.render_for_viewport(800, 600, out)
    }
    fn render_for_viewport(
        &mut self,
        width: u32,
        height: u32,
        out: &mut [u8],
    ) -> Result<usize, Error> {
        let s = &mut *self.0;
        let space = height.saturating_sub(if width <= 560 { 258 } else { 204 });
        let unit = (width.saturating_sub(28) / 16).min(space / 9).min(60) as u16;
        s.size = (16 * unit, 9 * unit);
        s.start();
        let r = s.docs[s.tab].recipe;
        s.settings.clear();
        let _ = m::SETTINGS.write(
            &mut s.settings,
            &[
                format_args!("{}", r.shape + 1),
                format_args!("{}", r.palette + 1),
                format_args!("{}", r.zoom + 1),
            ],
        );
        VIEW.encode(TEMPLATE, &m::DOMAIN.localized(s), s.focus, out)
    }
    fn pictures(&self) -> Option<&dyn PictureSource> {
        Some(&*self.0)
    }
    fn closing(&mut self) {
        if let Some((_, stop)) = &self.0.rendering {
            stop.request()
        }
    }
    fn prepare_shutdown(&mut self) -> bool {
        self.0.ready
            && !self.0.failed
            && !self.0.uncommitted()
            && self.0.rendering.is_none()
            && self.0.writing.is_none()
    }
}
