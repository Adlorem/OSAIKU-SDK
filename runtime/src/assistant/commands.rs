//! What the small model answers after it was taught for this system: one command
//! of a closed list, or words if only words are wanted. A command only names
//! what the person has asked for. The window decides what becomes of it, and
//! everything that is not on the list is a question for another model.
use super::{facts::Fact, subjects::Subject};

/// The file of that model is this long. The window goes by it before anything
/// is loaded; the model program compares the digest of the whole file.
pub const MODEL_BYTES: u64 = 639_446_848;
/// The longest answer in bytes.
pub const ANSWER: usize = 1024;
/// The longest name of a program in a command.
const NAME: usize = 64;

/// Which answer a question is to get.
#[repr(u64)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    /// A command.
    Command = 1,
    /// Words, whatever the question is about. They are never a command.
    Words = 2,
}
impl Wanted {
    pub const fn decode(number: u64) -> Option<Self> {
        match number {
            1 => Some(Self::Command),
            2 => Some(Self::Words),
            _ => None,
        }
    }
    /// How long the service lets the model compute. A person waits.
    pub const fn limit_ms(self) -> u64 {
        match self {
            Self::Command => 12_000,
            Self::Words => 30_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Memory,
    Programs,
    Errors,
    Disk,
    Battery,
    Network,
    Updates,
    Processor,
    Time,
}
impl Show {
    /// What the service or the desktop answers already.
    pub const fn fact(self) -> Option<Fact> {
        match self {
            Self::Memory => Some(Fact::Resources),
            Self::Programs => Some(Fact::Programs),
            Self::Errors => Some(Fact::Errors),
            _ => None,
        }
    }
}
/// The questions about the system that it answers in its own words, which people
/// have written: this model only finds the question.
pub const TOPICS: [&str; 35] = [
    "osaiku",
    "aki",
    "abilities",
    "privacy",
    "kernel",
    "lock",
    "screenshot",
    "report",
    "report-usb",
    "sign-in",
    "users",
    "administrator",
    "formats",
    "drives",
    "video",
    "pictures",
    "photo-edit",
    "browser",
    "install",
    "uninstall",
    "update",
    "banks",
    "notifications",
    "mute",
    "brightness",
    "text-size",
    "layouts",
    "latin",
    "trash",
    "try",
    "models",
    "consent",
    "insert",
    "wifi",
    "shortcuts",
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Topic(u8);
impl Topic {
    pub fn of(name: &str) -> Option<Self> {
        let at = TOPICS.iter().position(|topic| *topic == name)?;
        Some(Self(at as u8))
    }
    pub fn name(self) -> &'static str {
        TOPICS[usize::from(self.0)]
    }
}
/// A page of the system's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Language,
    Time,
    Keyboard,
    Programs,
    Theme,
    Pointer,
    Sound,
    Accounts,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    Show(Show),
    /// About the program with this name.
    Program(&'a str),
    Open(&'a str),
    Close(&'a str),
    Settings(Page),
    /// Off, again, locked or signed out: only a person does that.
    Power,
    /// What the system is or how something is done with it.
    Help(Topic),
    /// Not about the system, or not clearly.
    Ask,
    /// An answer in words, and never a command.
    Words(&'a str),
}
impl<'a> Command<'a> {
    pub fn parse(answer: &'a str) -> Self {
        let answer = answer.trim();
        let (command, rest) = answer.split_once(' ').unwrap_or((answer, ""));
        let rest = rest.trim();
        let name = Some(rest)
            .filter(|n| (1..=NAME).contains(&n.len()) && !n.chars().any(char::is_control));
        let known = match command {
            "/show" => match rest {
                "memory" => Some(Show::Memory),
                "programs" => Some(Show::Programs),
                "errors" => Some(Show::Errors),
                "disk" => Some(Show::Disk),
                "battery" => Some(Show::Battery),
                "network" => Some(Show::Network),
                "updates" => Some(Show::Updates),
                "processor" => Some(Show::Processor),
                "time" => Some(Show::Time),
                _ => None,
            }
            .map(Self::Show),
            "/program" => name.map(Self::Program),
            "/open" => name.map(Self::Open),
            "/close" => name.map(Self::Close),
            "/settings" => match rest {
                "language" => Some(Page::Language),
                "time" => Some(Page::Time),
                "keyboard" => Some(Page::Keyboard),
                "programs" => Some(Page::Programs),
                "theme" => Some(Page::Theme),
                "pointer" => Some(Page::Pointer),
                "sound" => Some(Page::Sound),
                "accounts" => Some(Page::Accounts),
                _ => None,
            }
            .map(Self::Settings),
            "/power" => ["off", "restart", "lock", "logout"]
                .contains(&rest)
                .then_some(Self::Power),
            "/help" => Topic::of(rest).map(Self::Help),
            _ => None,
        };
        known.unwrap_or(Self::Ask)
    }
    /// For the log, which never has a word of the question or the answer.
    pub const fn number(self) -> u64 {
        match self {
            Self::Ask => 0,
            Self::Show(what) => 16 + what as u64,
            Self::Program(_) => 1,
            Self::Open(_) => 2,
            Self::Close(_) => 3,
            Self::Settings(page) => 32 + page as u64,
            Self::Power => 4,
            Self::Words(_) => 5,
            Self::Help(topic) => 64 + topic.0 as u64,
        }
    }
}
impl Subject {
    /// The same in words of this list, from the model that only sorts.
    pub const fn command(self) -> &'static str {
        match self {
            Self::Other => "/ask",
            Self::Resources => "/show memory",
            Self::Programs => "/show programs",
            Self::Errors => "/show errors",
        }
    }
}
