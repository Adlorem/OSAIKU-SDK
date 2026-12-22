//! Shared native-control palette. Compiled views retain token IDs, so selecting
//! a theme changes pixels without recompiling CSS or changing application data.
use crate::appearance;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum Theme {
    #[default]
    Dark = 0,
    Contrast = 1,
    /// Warm paper with brown ink: `appearance::Base::Light`.
    Light = 2,
}

impl Theme {
    pub const fn from_id(id: u32) -> Option<Self> {
        match id {
            0 => Some(Self::Dark),
            1 => Some(Self::Contrast),
            2 => Some(Self::Light),
            _ => None,
        }
    }
    /// The palette of a desktop base theme.
    pub const fn for_base(base: appearance::Base) -> Self {
        match base {
            appearance::Base::Dark => Self::Dark,
            appearance::Base::Light => Self::Light,
        }
    }
    /// The palette with accent `accent` (an `appearance::ACCENTS` index) in
    /// place of the one its base theme comes with; `None` keeps that one.
    /// The high-contrast palette keeps its own.
    pub fn accented(self, token: u8, literal: u32, accent: Option<usize>) -> u32 {
        let base = match self {
            Self::Dark => 0,
            Self::Light => 1,
            Self::Contrast => return self.color(token, literal),
        };
        match (accent.and_then(|a| appearance::ACCENTS.get(a)), token) {
            (Some(a), SELECTED) => OPAQUE | a.selected[base],
            (Some(a), ACCENT) => OPAQUE | a.token[base],
            (Some(a), ACCENT_FILL) => OPAQUE | a.fill,
            (Some(a), ACCENT_TEXT) => OPAQUE | a.text(base),
            _ => self.color(token, literal),
        }
    }
    /// The id a host transports: the palette in the low byte, the chosen
    /// accent + 1 in the next (0: the base theme's own).
    pub const fn id_with_accent(self, accent: Option<usize>) -> u32 {
        let accent = match accent {
            Some(a) if a < appearance::ACCENTS.len() => a as u32 + 1,
            _ => 0,
        };
        self as u32 | accent << 8
    }
    /// A transported id: the palette and the accent, if one is chosen.
    pub const fn decode(id: u32) -> Option<(Self, Option<usize>)> {
        let Some(theme) = Self::from_id(id & 0xff) else {
            return None;
        };
        let accent = (id >> 8) as usize;
        if id >> 16 != 0 || accent > appearance::ACCENTS.len() {
            return None;
        }
        Some((theme, if accent == 0 { None } else { Some(accent - 1) }))
    }
    /// Straight ARGB; text consumers discard alpha. Zero means a literal color.
    pub fn color(self, token: u8, literal: u32) -> u32 {
        if token == 0 || token > TOKEN_COUNT {
            return literal;
        }
        let palette = match self {
            Self::Dark => &DARK,
            Self::Contrast => &CONTRAST,
            Self::Light => &LIGHT,
        };
        palette[usize::from(token - 1)]
    }
    /// The handle of every scroll bar, the start menu's included: straight
    /// ARGB, translucent over whatever it scrolls. It has no track.
    pub const fn handle(self) -> u32 {
        match self {
            Self::Dark => 0x6eff_ffff,
            Self::Contrast => 0xffff_ffff,
            Self::Light => 0x5900_0000,
        }
    }
}

pub const TOKEN_COUNT: u8 = 26;
pub const TEXT: u8 = 1;
pub const SURFACE: u8 = 3;
pub const CARD: u8 = 4;
pub const LINE: u8 = 5;
pub const MUTED: u8 = 2;
pub const TRACK: u8 = 6;
pub const SELECTED: u8 = 7;
pub const ACCENT: u8 = 8;
pub const GRID: u8 = 14;
/// The accent's own fill, under white text: the shell's buttons and marks.
pub const ACCENT_FILL: u8 = 15;
/// A window's content pane (the list, the details beside it): deeper than
/// the `surface` of its toolbars and sidebar, so the content reads as one
/// field framed by the chrome.
pub const CONTENT: u8 = 16;
/// Text beside the main one, a row's other columns: quieter than `text`, but
/// meant to be read, unlike `muted`.
pub const SOFT: u8 = 17;
/// Small text in the accent's hue, such as what the current step is doing:
/// lighter than `accent` on the dark base, where small type needs it.
pub const ACCENT_TEXT: u8 = 18;
// The start menu's layers, for a window built like it: on the window's ground
// a `pane` holds a group under its heading and `rule`; on it stand `row`s,
// a picked one `row-lit`, and `button`s, `button-dim` with nothing to act on;
// a search `field` has a `field-edge`. Translucent on the dark base, so they
// keep the hue of what is below; the light base has its own.
pub const PANE: u8 = 19;
pub const ROW: u8 = 20;
pub const ROW_LIT: u8 = 21;
pub const BUTTON: u8 = 22;
pub const BUTTON_DIM: u8 = 23;
pub const RULE: u8 = 24;
pub const FIELD: u8 = 25;
pub const FIELD_EDGE: u8 = 26;
const OPAQUE: u32 = 0xff00_0000;
const DARK: [u32; TOKEN_COUNT as usize] = [
    OPAQUE | appearance::DARK.text,
    0xffa9b4bf,
    OPAQUE | appearance::DARK.surface,
    0xff1e2832,
    0x14ffffff,
    0x1fffffff,
    OPAQUE | appearance::ACCENTS[1].selected[0],
    OPAQUE | appearance::ACCENTS[1].token[0],
    0xff7aa7ff,
    0xffff9f9f,
    0xffffd66c,
    0xff19232d,
    0xff26323e,
    0xff394551,
    OPAQUE | appearance::ACCENTS[1].fill,
    0xff0f1821,
    0xffc6d1dd,
    OPAQUE | appearance::ACCENTS[1].text(0),
    // The start menu's white tints, cooled to how they look over the desktop.
    0x1cdcf4ff,
    0x29e8f6ff,
    0x4de8f6ff,
    0x25e8f6ff,
    0x12e8f6ff,
    0x59ffffff,
    0x99141e28,
    0x33ffffff,
];
/// The accent that the light theme comes with.
pub(crate) const LIGHT_ACCENT: usize = 3;
const LIGHT: [u32; TOKEN_COUNT as usize] = [
    OPAQUE | appearance::LIGHT.text,
    0xff7b6e64,
    OPAQUE | appearance::LIGHT.surface,
    0xfffffdfa,
    0x24382818,
    0x1f382818,
    OPAQUE | appearance::ACCENTS[LIGHT_ACCENT].selected[1],
    OPAQUE | appearance::ACCENTS[LIGHT_ACCENT].token[1],
    0xff2f6db5,
    0xffc23b2e,
    0xffa86a00,
    0xfffffdfa,
    0xffffffff,
    0xffe2d6ca,
    OPAQUE | appearance::ACCENTS[LIGHT_ACCENT].fill,
    0xfff3eee7,
    0xff5a4c42,
    OPAQUE | appearance::ACCENTS[LIGHT_ACCENT].text(1),
    // Beige panes under white rows and buttons, as the light start menu has.
    0x0f3a2a1a,
    0xa6ffffff,
    0x243a2a1a,
    0xa6ffffff,
    0x59ffffff,
    0x333a2a1a,
    0xccffffff,
    0x243a2a1a,
];
const CONTRAST: [u32; TOKEN_COUNT as usize] = [
    0xffffffff, 0xffcccccc, 0xff101010, 0xff000000, 0xffffffff, 0xff555555, 0xff274e91, 0xffffff00,
    0xff80dfff, 0xffff8080, 0xffffe080, 0xff000000, 0xff202020, 0xff999999, 0xff274e91, 0xff000000,
    0xffe6e6e6, 0xffffff00, 0xff000000, 0xff202020, 0xff3a3a3a, 0xff202020, 0xff101010, 0xffffffff,
    0xff000000, 0xffffffff,
];

#[cfg(feature = "compiler")]
pub(crate) fn token(value: &str) -> Option<u8> {
    let name = value.strip_prefix("theme(")?.strip_suffix(')')?.trim();
    [
        "text",
        "muted",
        "surface",
        "card",
        "line",
        "track",
        "selected",
        "accent",
        "secondary",
        "danger",
        "warning",
        "input",
        "input-focus",
        "grid",
        "accent-fill",
        "content",
        "soft",
        "accent-text",
        "pane",
        "row",
        "row-lit",
        "button",
        "button-dim",
        "rule",
        "field",
        "field-edge",
    ]
    .iter()
    .position(|candidate| *candidate == name)
    .map(|i| i as u8 + 1)
}

/// SDK origin: application rules override these defaults regardless of their
/// specificity. The System Manager is the reference for native control metrics.
#[cfg(feature = "compiler")]
pub(crate) const CONTROLS: &str = include_str!("controls.css");
