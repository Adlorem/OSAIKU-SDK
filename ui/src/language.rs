//! Process-local UI language and compile-time message catalogs.
//! The native window runtime synchronizes the selection on presentation.
use core::fmt::{self, Write};
use core::sync::atomic::{AtomicU64, Ordering};

pub mod pack;
pub mod plural;

pub const EN: u64 = u16::from_le_bytes(*b"en") as u64;
pub const PL: u64 = u16::from_le_bytes(*b"pl") as u64;
static ACTIVE: AtomicU64 = AtomicU64::new(EN);

pub fn current() -> u64 {
    ACTIVE.load(Ordering::Acquire)
}
/// Update this process's snapshot. A system preference is committed by the desktop.
pub fn select(tag: u64) -> bool {
    current() != tag
        && (matches!(tag, EN | PL) || pack::installed(tag).is_some())
        && ACTIVE.swap(tag, Ordering::AcqRel) != tag
}
pub fn is_polish(tag: u64) -> bool {
    tag == PL || (tag != EN && pack::installed(tag).is_some_and(|p| p.tag == pack::Tag::PL))
}
/// A label owned by this application. Runtime data is supplied separately.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Message(&'static str, &'static str, u32, u32);
impl Message {
    pub const EMPTY: Self = Self("", "", 0, 0);
    pub const fn new(english: &'static str, polish: &'static str) -> Self {
        Self(english, polish, 0, 0)
    }
    pub const fn keyed(id: u32, english: &'static str, polish: &'static str) -> Self {
        Self(english, polish, id, crate::symbol(english))
    }
    pub fn text(self) -> &'static str {
        self.for_tag(current())
    }
    pub fn for_tag(self, tag: u64) -> &'static str {
        if tag == PL {
            self.1
        } else if tag != EN {
            pack::installed(tag).map_or(self.0, |p| {
                let fallback = if p.tag == pack::Tag::PL {
                    self.1
                } else {
                    self.0
                };
                if self.2 == 0 {
                    fallback
                } else {
                    p.text(self.2, self.3).unwrap_or(fallback)
                }
            })
        } else {
            self.0
        }
    }
    pub fn with<'a>(self, args: &'a [fmt::Arguments<'a>]) -> Formatted<'a> {
        Formatted(self, args)
    }
    pub fn write(self, out: &mut impl Write, args: &[fmt::Arguments<'_>]) -> fmt::Result {
        format::render(self.text(), out, args)
    }
}

/// The language in which this process shows its text.
pub fn tag() -> pack::Tag {
    match current() {
        EN => pack::Tag::EN,
        PL => pack::Tag::PL,
        handle => pack::installed(handle).map_or(pack::Tag::EN, |p| p.tag),
    }
}

/// Decimal punctuation for quantities displayed by an application.
pub fn decimal_separator() -> char {
    let tag = tag();
    match tag.as_str().split('-').next() {
        Some("en" | "he" | "hi" | "ja" | "ko" | "th" | "zh") => '.',
        _ => ',',
    }
}

/// The noun that stands with this number. The message holds all its forms, in
/// the order of `plural::form` and separated by `|`.
pub fn count_noun(n: u64, forms: Message) -> &'static str {
    let text = forms.text();
    // A message that a translation lacks comes in English, with its forms.
    let tag = if core::ptr::eq(text, forms.0) {
        pack::Tag::EN
    } else {
        tag()
    };
    plural::choose(text, tag.as_str(), n)
}

pub struct Formatted<'a>(Message, &'a [fmt::Arguments<'a>]);
impl fmt::Display for Formatted<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.write(out, self.1)
    }
}
#[derive(Clone, Copy)]
pub struct Domain(&'static [(u32, Message)]);
#[derive(Clone, Copy)]
pub struct Catalog(Domain, u64);
impl Domain {
    /// A compiler-generated table, strictly sorted by binding symbol.
    pub const fn from_sorted(entries: &'static [(u32, Message)]) -> Self {
        let mut i = 1;
        while i < entries.len() {
            assert!(entries[i - 1].0 < entries[i].0);
            i += 1;
        }
        Self(entries)
    }
    pub fn current(self) -> Catalog {
        Catalog(self, current())
    }
    pub fn for_tag(self, tag: u64) -> Catalog {
        Catalog(self, tag)
    }
    pub fn localized<M>(self, model: &M) -> Localized<'_, M> {
        Localized(self.current(), model)
    }
}
impl Catalog {
    pub fn text(self, key: u32) -> Option<&'static str> {
        let entries = self.0 .0;
        let i = entries.binary_search_by_key(&key, |(id, _)| *id).ok()?;
        Some(entries[i].1.for_tag(self.1))
    }
}
pub struct Localized<'a, M>(pub Catalog, pub &'a M);
impl<M: crate::text_model::Model> crate::text_model::Model for Localized<'_, M> {
    fn text(&self, key: u32, out: &mut crate::text_model::Text) -> core::fmt::Result {
        use core::fmt::Write;
        match self.0.text(key) {
            Some(label) => out.write_str(label),
            None => self.1.text(key, out),
        }
    }
    fn flag(&self, key: u32) -> Option<bool> {
        self.1.flag(key)
    }
    fn value(&self, key: u32) -> Option<Option<u16>> {
        self.1.value(key)
    }
}
impl<M: crate::Bindings> crate::Bindings for Localized<'_, M> {
    fn get(&self, key: u32) -> Option<crate::Value<'_>> {
        self.0
            .text(key)
            .map(crate::Value::Text)
            .or_else(|| self.1.get(key))
    }
}

pub mod format;
