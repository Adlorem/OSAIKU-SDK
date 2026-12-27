//! Where a model is loaded. Only a number: it names no file and grants nothing.
/// Models that can be loaded at the same time.
pub const SLOTS: usize = 2;
/// Each slot has its own memory, supervision and retirement, so a fault or a
/// replacement in one leaves the other alone.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The model that writes answers. It computes on a graphics card if it can.
    Main = 0,
    /// A small model beside it, always on the processor.
    Small = 1,
}
/// The context of the small model, in tokens. One instruction and one question
/// fit in it, and its memory is a quarter of what the shortest context of the
/// main model takes.
pub const SMALL_CONTEXT: u64 = 512;
impl Slot {
    pub const ALL: [Self; SLOTS] = [Self::Main, Self::Small];
    pub const fn index(self) -> usize {
        self as usize
    }
    pub const fn decode(value: u64) -> Option<Self> {
        match value {
            0 => Some(Self::Main),
            1 => Some(Self::Small),
            _ => None,
        }
    }
    /// Whether a model can be loaded here with a context of so many tokens.
    pub const fn takes(self, context: u64) -> bool {
        match self {
            Self::Main => matches!(context, 2048 | 4096),
            Self::Small => context == SMALL_CONTEXT,
        }
    }
}
