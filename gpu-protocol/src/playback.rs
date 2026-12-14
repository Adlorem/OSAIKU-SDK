//! Optional playback samples. Numeric fields only, shared by CPU and GPU players.
//! These are observations by a client, never proof of device access.
use core::fmt::{self, Write};

pub const PREFIX: &str = "sdk-playback:v1;";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    /// Local, nonzero counter. Change when replacing the media or seeking.
    pub epoch: u32,
    pub position_ms: u64,
    pub buffered_ms: u32,
    pub width: u16,
    pub height: u16,
    /// 0..=4, from no data to enough for uninterrupted playback.
    pub ready: u8,
    pub decoded: u64,
    pub presented: u64,
    pub dropped: u64,
}

struct Line<'a>(&'a mut [u8], usize);
impl Write for Line<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.1 + s.len();
        self.0
            .get_mut(self.1..end)
            .ok_or(fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.1 = end;
        Ok(())
    }
}

impl Sample {
    fn valid(self) -> bool {
        self.epoch != 0 && self.width != 0 && self.height != 0 && self.ready <= 4
    }
    pub fn encode(self, dst: &mut [u8]) -> Option<&str> {
        if !self.valid() {
            return None;
        }
        let mut line = Line(dst, 0);
        writeln!(
            line,
            "{PREFIX}{};{};{};{};{};{};{};{};{}",
            self.epoch,
            self.position_ms,
            self.buffered_ms,
            self.width,
            self.height,
            self.ready,
            self.decoded,
            self.presented,
            self.dropped
        )
        .ok()?;
        core::str::from_utf8(&line.0[..line.1]).ok()
    }
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > 160 {
            return None;
        }
        let mut fields = core::str::from_utf8(bytes)
            .ok()?
            .strip_prefix(PREFIX)?
            .strip_suffix('\n')?
            .split(';');
        let mut next = || {
            fields
                .next()
                .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        };
        let value = Self {
            epoch: next()?.parse().ok()?,
            position_ms: next()?.parse().ok()?,
            buffered_ms: next()?.parse().ok()?,
            width: next()?.parse().ok()?,
            height: next()?.parse().ok()?,
            ready: next()?.parse().ok()?,
            decoded: next()?.parse().ok()?,
            presented: next()?.parse().ok()?,
            dropped: next()?.parse().ok()?,
        };
        (value.valid() && fields.next().is_none()).then_some(value)
    }
}

/// Opt-in extension. Fixed width, lower-case hexadecimal, no pointers or
/// strings. One log record carries the sample AND its counters (159 bytes).
/// v1 clients continue using Sample::encode without the extra fields.
pub const DELIVERY_PREFIX: &str = "sdk-flow:v1;";

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Delivery {
    /// Source-side counts, followed by delivery into the hosted window.
    pub changes: u16,
    pub merged: u16,
    pub draws: u16,
    pub retained: u16,
    pub taken: u16,
    pub stale: u16,
    pub late: u16,
    pub wait_ms: u16,
    pub prepared: u16,
    /// Host requests, requests folded into an existing one, GPU results.
    pub notices: u16,
    pub folded: u16,
    pub published: u16,
    pub sealed: u16,
    pub deferred: u16,
}

impl Delivery {
    pub fn encode(self, s: Sample, dst: &mut [u8]) -> Option<&str> {
        if !s.valid() {
            return None;
        }
        let mut line = Line(dst, 0);
        write!(
            line,
            "{DELIVERY_PREFIX}{:08x}{:016x}{:08x}{:04x}{:04x}{:02x}{:016x}{:016x}{:016x}",
            s.epoch,
            s.position_ms,
            s.buffered_ms,
            s.width,
            s.height,
            s.ready,
            s.decoded,
            s.presented,
            s.dropped,
        )
        .ok()?;
        for v in [
            self.changes,
            self.merged,
            self.draws,
            self.retained,
            self.taken,
            self.stale,
            self.late,
            self.wait_ms,
            self.prepared,
            self.notices,
            self.folded,
            self.published,
            self.sealed,
            self.deferred,
        ] {
            write!(line, "{v:04x}").ok()?;
        }
        line.write_str("\n").ok()?;
        core::str::from_utf8(&line.0[..line.1]).ok()
    }

    pub fn parse(bytes: &[u8]) -> Option<(Sample, Self)> {
        let mut remaining = bytes
            .strip_prefix(DELIVERY_PREFIX.as_bytes())?
            .strip_suffix(b"\n")?;
        if remaining.len() != 146 {
            return None;
        }
        let mut field = |width: usize| {
            let (digits, rest) = remaining.split_at_checked(width)?;
            remaining = rest;
            digits.iter().try_fold(0u64, |v, &c| {
                let d = match c {
                    b'0'..=b'9' => c - b'0',
                    b'a'..=b'f' => c - b'a' + 10,
                    _ => return None,
                };
                Some((v << 4) | u64::from(d))
            })
        };
        let sample = Sample {
            epoch: field(8)? as u32,
            position_ms: field(16)?,
            buffered_ms: field(8)? as u32,
            width: field(4)? as u16,
            height: field(4)? as u16,
            ready: field(2)? as u8,
            decoded: field(16)?,
            presented: field(16)?,
            dropped: field(16)?,
        };
        let mut counter = || field(4).map(|v| v as u16);
        let counters = Self {
            changes: counter()?,
            merged: counter()?,
            draws: counter()?,
            retained: counter()?,
            taken: counter()?,
            stale: counter()?,
            late: counter()?,
            wait_ms: counter()?,
            prepared: counter()?,
            notices: counter()?,
            folded: counter()?,
            published: counter()?,
            sealed: counter()?,
            deferred: counter()?,
        };
        (remaining.is_empty() && sample.valid()).then_some((sample, counters))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivery_round_trip_and_strict_bounds() {
        let s = Sample {
            epoch: u32::MAX,
            position_ms: u64::MAX,
            buffered_ms: u32::MAX,
            width: u16::MAX,
            height: 1,
            ready: 4,
            decoded: u64::MAX,
            presented: 123,
            dropped: 7,
        };
        let d = Delivery {
            changes: u16::MAX,
            merged: 1,
            draws: 2,
            retained: 3,
            taken: 4,
            stale: 5,
            late: 6,
            wait_ms: 7,
            prepared: 8,
            notices: 9,
            folded: 10,
            published: 11,
            sealed: 12,
            deferred: 13,
        };
        let mut buf = [0; 160];
        let text = d.encode(s, &mut buf).unwrap().as_bytes();
        assert_eq!(text.len(), 159);
        assert_eq!(Delivery::parse(text), Some((s, d)));
        assert!(Sample::parse(text).is_none());
        for len in 0..159 {
            assert!(Delivery::parse(&text[..len]).is_none());
        }
        assert!(Delivery::parse(&buf).is_none());
        for idx in 0..159 {
            let mut bad = buf;
            bad[idx] = b'+';
            assert!(Delivery::parse(&bad[..159]).is_none());
        }
        assert!(d.encode(s, &mut buf[..158]).is_none());
        assert!(d.encode(Sample { ready: 5, ..s }, &mut buf).is_none());
    }
    #[test]
    fn bounded_numeric_round_trip() {
        let v = Sample {
            epoch: u32::MAX,
            position_ms: u64::MAX,
            buffered_ms: u32::MAX,
            width: u16::MAX,
            height: u16::MAX,
            ready: 4,
            decoded: u64::MAX,
            presented: u64::MAX,
            dropped: u64::MAX,
        };
        let mut buf = [0; 160];
        let text = v.encode(&mut buf).unwrap();
        assert_eq!(Sample::parse(text.as_bytes()), Some(v));
        assert!(Sample::parse(&text.as_bytes()[..text.len() - 1]).is_none());
        assert!(v.encode(&mut buf[..48]).is_none());
        assert!(Sample::default().encode(&mut buf).is_none());
        for line in [
            "sdk-playback:v1;0;0;0;1;1;0;0;0;0\n",
            "sdk-playback:v1;1;0;0;1;1;5;0;0;0\n",
            "sdk-playback:v1;1;0;0;1;1;4;0;0;0;url\n",
            "sdk-playback:v1;1;0;0;1;1;4;0;0;+1\n",
        ] {
            assert!(Sample::parse(line.as_bytes()).is_none());
        }
    }
}
