//! What the worker with the drawing does. The window collects jobs while the
//! worker is away and gives them all at once the next time.
use crate::painting::{Frame, History, Painting};
use alloc::vec::Vec;
use osaiku_image::Error;

pub enum Job {
    Press {
        at: (i32, i32),
        color: u32,
        size: u32,
    },
    Drag((i32, i32)),
    Release,
    Cancel,
    Undo,
    Redo,
    /// The drawing after so many lines.
    GoTo(u32),
    New,
    Open(Vec<u8>),
    /// From the safety copy.
    Restore(Vec<u8>),
    /// Make a file of the drawing.
    Png,
    /// Make a safety copy of it.
    Copy,
}
/// Each with the revision of the drawing that it is about.
pub enum Made {
    New(u64),
    Opened(Result<u64, Error>),
    Restored(Option<u64>),
    Png(Vec<u8>, u64),
    Copy(Vec<u8>, u64),
}
/// What the window has to know about the drawing.
#[derive(Clone, Copy)]
pub struct Facts {
    pub revision: u64,
    pub size: (u32, u32),
    pub history: History,
}
impl Facts {
    fn of(painting: &Painting) -> Self {
        Self {
            revision: painting.revision,
            size: painting.size(),
            history: painting.history(),
        }
    }
}
pub struct Engine {
    painting: Painting,
    // In
    pub jobs: Vec<Job>,
    pub room: (u32, u32),
    // Out
    pub made: Vec<Made>,
    pub facts: Facts,
    /// The new picture of the canvas, or an old one to be painted over.
    pub frame: Frame,
    pub is_new: bool,
    drawn: Option<(u64, (u32, u32))>,
}
impl Engine {
    pub fn new(width: u32, height: u32) -> Self {
        let painting = Painting::new(width, height);
        Self {
            facts: Facts::of(&painting),
            painting,
            jobs: Vec::new(),
            room: (0, 0),
            made: Vec::new(),
            frame: Frame::default(),
            is_new: false,
            drawn: None,
        }
    }
    /// The task of the worker.
    pub fn work(&mut self) {
        for job in core::mem::take(&mut self.jobs) {
            self.carry_out(job);
        }
        self.facts = Facts::of(&self.painting);
        let wanted = Some((self.painting.revision, self.room));
        self.is_new = self.drawn != wanted && self.room.0 != 0 && self.room.1 != 0;
        if self.is_new {
            self.drawn = wanted;
            let memory = core::mem::take(&mut self.frame.pixels);
            self.frame = self.painting.draw(self.room, memory);
        }
    }
    fn carry_out(&mut self, job: Job) {
        let painting = &mut self.painting;
        match job {
            Job::Press { at, color, size } => painting.press(at, color, size),
            Job::Drag(to) => painting.line_to(to),
            Job::Release => painting.release(),
            Job::Cancel => painting.cancel(),
            Job::Undo => painting.undo(),
            Job::Redo => painting.redo(),
            Job::GoTo(line) => painting.go_to(line),
            Job::New => {
                let (width, height) = painting.size();
                let made = Made::New(self.replace(Painting::new(width, height)));
                self.made.push(made);
            }
            Job::Open(file) => {
                let opened = Painting::from_file(&file).map(|new| self.replace(new));
                self.made.push(Made::Opened(opened));
            }
            Job::Restore(copy) => {
                let restored = Painting::from_copy(&copy).map(|new| self.replace(new));
                self.made.push(Made::Restored(restored));
            }
            Job::Png => {
                let made = Made::Png(painting.to_png(), painting.revision);
                self.made.push(made);
            }
            Job::Copy => {
                let made = Made::Copy(painting.to_copy(), painting.revision);
                self.made.push(made);
            }
        }
    }
    /// Another drawing goes on counting, so that a revision never comes twice.
    fn replace(&mut self, mut new: Painting) -> u64 {
        new.revision = self.painting.revision + 1;
        self.painting = new;
        self.painting.revision
    }
}
