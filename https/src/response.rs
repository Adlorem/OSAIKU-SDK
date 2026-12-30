//! One answer to one request for a range of bytes. Anything a plain file server
//! does not send for such a request is refused.
use crate::Error;
use alloc::vec::Vec;

const HEAD: usize = 8 * 1024;

pub(crate) struct Response {
    head: Vec<u8>,
    from: u64,
    asked: u64,
    /// A caller may opt in to a server cap. Strict by default.
    pub(crate) minimum: u64,
    /// Size reported in an earlier range of this download.
    pub(crate) expected: Option<u64>,
    /// Known once the head is complete.
    total: Option<u64>,
    left: u64,
}
impl Response {
    pub(crate) fn new(from: u64, asked: u64) -> Self {
        Self {
            head: Vec::new(),
            from,
            asked,
            minimum: asked,
            expected: None,
            total: None,
            left: 0,
        }
    }
    pub(crate) fn total(&self) -> Option<u64> {
        self.total
    }
    pub(crate) fn is_done(&self) -> bool {
        self.total.is_some() && self.left == 0
    }
    pub(crate) fn push(
        &mut self,
        mut bytes: &[u8],
        body: &mut dyn FnMut(&[u8]),
    ) -> Result<(), Error> {
        if self.total.is_none() {
            // The common case is a complete header and the first body bytes
            // in one record. Parse the borrowed bytes without copying either.
            let (consumed, (total, length)) = if self.head.is_empty() {
                let prefix = &bytes[..bytes.len().min(HEAD)];
                let Some(end) = end_of_head(prefix) else {
                    if prefix.len() == HEAD {
                        return Err(Error::Answer);
                    }
                    self.head.extend_from_slice(prefix);
                    return Ok(());
                };
                (
                    end,
                    head(&prefix[..end - 2], self.from, self.asked, self.minimum)?,
                )
            } else {
                // Check the previous three bytes too when the separator splits.
                let before = self.head.len();
                let room = HEAD - before;
                self.head.extend_from_slice(&bytes[..bytes.len().min(room)]);
                let search = before.saturating_sub(3);
                let Some(end) = end_of_head(&self.head[search..]) else {
                    return if bytes.len() < room {
                        Ok(())
                    } else {
                        Err(Error::Answer)
                    };
                };
                let end = search + end;
                (
                    end - before,
                    head(&self.head[..end - 2], self.from, self.asked, self.minimum)?,
                )
            };
            if self.expected.is_some_and(|expected| expected != total) {
                return Err(Error::Answer);
            }
            self.total = Some(total);
            self.left = length;
            self.head = Vec::new();
            bytes = &bytes[consumed..];
        }
        if bytes.is_empty() {
            return Ok(());
        }
        self.left = self
            .left
            .checked_sub(bytes.len() as u64)
            .ok_or(Error::Answer)?;
        body(bytes);
        Ok(())
    }
}

fn end_of_head(bytes: &[u8]) -> Option<usize> {
    bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
}

/// The whole length of the file and the length of this part.
fn head(head: &[u8], from: u64, asked: u64, minimum: u64) -> Result<(u64, u64), Error> {
    let head = core::str::from_utf8(head).map_err(|_| Error::Answer)?;
    let mut lines = head.split_terminator("\r\n");
    let clean = |line: &str| !line.bytes().any(|b| (b < 32 && b != b'\t') || b == 127);
    let status = lines
        .next()
        .filter(|line| clean(line))
        .and_then(|line| line.strip_prefix("HTTP/1.1 "))
        .and_then(|rest| rest.split_once(' '))
        .map(|(code, _)| code)
        .filter(|code| code.len() == 3)
        .and_then(number)
        .ok_or(Error::Answer)?;
    if status != 206 {
        return Err(Error::Status(status as u16));
    }
    let (mut length, mut range) = (None, None);
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(Error::Answer)?;
        if name.is_empty()
            || !clean(value)
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_|~\x60".contains(&b))
        {
            return Err(Error::Answer);
        }
        let value = value.trim_matches([' ', '\t']);
        let slot = if name.eq_ignore_ascii_case("content-length") {
            &mut length
        } else if name.eq_ignore_ascii_case("content-range") {
            &mut range
        } else if name.eq_ignore_ascii_case("transfer-encoding")
            || name.eq_ignore_ascii_case("content-encoding")
        {
            // The bytes would not be those of the file.
            return Err(Error::Answer);
        } else {
            continue;
        };
        if slot.replace(value).is_some() {
            return Err(Error::Answer);
        }
    }
    let length = length.and_then(number).ok_or(Error::Answer)?;
    let (span, total) = range
        .and_then(|range| range.strip_prefix("bytes "))
        .and_then(|range| range.split_once('/'))
        .ok_or(Error::Answer)?;
    let (first, last) = span.split_once('-').ok_or(Error::Answer)?;
    let (Some(first), Some(last), Some(total)) = (number(first), number(last), number(total))
    else {
        return Err(Error::Answer);
    };
    // A cap can shorten the range, never move it or change its declared size.
    let expected = total
        .checked_sub(from)
        .map(|left| left.min(asked))
        .filter(|expected| *expected != 0)
        .ok_or(Error::Answer)?;
    if first != from
        || !(minimum.min(expected)..=expected).contains(&length)
        || last != from + length - 1
    {
        return Err(Error::Answer);
    }
    Ok((total, length))
}
fn number(text: &str) -> Option<u64> {
    text.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| text.parse().ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{format, string::String, vec, vec::Vec};

    fn answer(extra: &str) -> String {
        format!("HTTP/1.1 206 Partial Content\r\nServer: any\r\n{extra}\r\n\r\n")
    }
    /// 3 bytes from offset 10 were asked.
    fn read(text: &[u8], step: usize) -> Result<(Vec<u8>, Response), Error> {
        let mut response = Response::new(10, 3);
        let mut out = vec![];
        for part in text.chunks(step) {
            response.push(part, &mut |bytes| out.extend_from_slice(bytes))?;
        }
        Ok((out, response))
    }

    #[test]
    fn a_part_is_the_same_however_its_bytes_arrive() {
        let text = answer("content-LENGTH: 3\r\nContent-Range:bytes 10-12/99") + "abc";
        for step in 1..=text.len() {
            let (out, response) = read(text.as_bytes(), step).unwrap();
            assert_eq!(out, b"abc");
            assert_eq!(response.total(), Some(99));
            assert!(response.is_done());
        }
        let (_, short) = read(&text.as_bytes()[..text.len() - 1], 7).unwrap();
        assert!(!short.is_done());
    }
    #[test]
    fn a_server_cap_is_opt_in_and_must_match_both_length_fields() {
        let text = answer("Content-Length: 2\r\nContent-Range: bytes 10-11/99") + "ab";
        assert!(read(text.as_bytes(), 1).is_err());
        for step in 1..=text.len() {
            let mut r = Response::new(10, 3);
            r.minimum = 2;
            r.expected = Some(99);
            let mut body = vec![];
            for bytes in text.as_bytes().chunks(step) {
                r.push(bytes, &mut |b| body.extend_from_slice(b)).unwrap();
            }
            assert!(r.is_done());
            assert_eq!(body, b"ab");
            assert_eq!(r.total(), Some(99));
        }
        for (length, span) in [
            (0, "10-10/99"),
            (1, "10-10/99"),
            (2, "11-12/99"),
            (2, "10-12/99"),
            (2, "10-11/100"),
            (4, "10-13/99"),
        ] {
            let mut r = Response::new(10, 3);
            r.minimum = 2;
            r.expected = Some(99);
            let text = answer(&format!(
                "Content-Length: {length}\r\nContent-Range: bytes {span}"
            ));
            assert_eq!(
                r.push(text.as_bytes(), &mut |_| panic!()),
                Err(Error::Answer)
            );
        }
        let mut tail = Response::new(98, 3);
        tail.minimum = 2;
        let last = answer("Content-Length: 1\r\nContent-Range: bytes 98-98/99") + "z";
        tail.push(last.as_bytes(), &mut |b| assert_eq!(b, b"z"))
            .unwrap();
        assert!(tail.is_done());
    }
    #[test]
    fn a_changed_file_length_stops_the_part_before_delivering_bytes() {
        let text = answer("Content-Length: 3\r\nContent-Range: bytes 10-12/100") + "abc";
        for step in 1..=text.len() {
            let mut response = Response::new(10, 3);
            response.expected = Some(99);
            let result = text.as_bytes().chunks(step).try_for_each(|part| {
                response.push(part, &mut |_| panic!("delivered a changed file"))
            });
            assert_eq!(result, Err(Error::Answer));
            assert!(!response.is_done());
        }
    }

    #[test]
    fn the_last_part_ends_with_the_file() {
        let text = answer("Content-Length: 2\r\nContent-Range: bytes 10-11/12") + "ab";
        assert!(read(text.as_bytes(), 64).unwrap().1.is_done());
    }
    #[test]
    fn only_a_complete_status_code_and_unambiguous_headers_are_accepted() {
        let ok = answer("Content-Length: 3\r\nContent-Range: bytes 10-12/99") + "abc";
        for bad in [
            ok.replace("206 ", "2060 "),
            ok.replace("206 ", "206"),
            ok.replace("Server: any", "Transfer-Encoding : chunked"),
            ok.replace("Server: any", "Server: a\nb"),
            ok.replace("Server: any", " Server: any"),
        ] {
            for step in [1, 7, bad.len()] {
                assert_eq!(read(bad.as_bytes(), step).err(), Some(Error::Answer));
            }
        }
    }

    #[test]
    fn other_answers_are_refused() {
        for extra in [
            "Content-Length: 3",
            "Content-Range: bytes 10-12/99",
            "Content-Length: 3\r\nContent-Length: 3\r\nContent-Range: bytes 10-12/99",
            "Content-Length: 4\r\nContent-Range: bytes 10-12/99",
            "Content-Length: 3\r\nContent-Range: bytes 9-11/99",
            "Content-Length: 3\r\nContent-Range: bytes 10-13/99",
            "Content-Length: 2\r\nContent-Range: bytes 10-11/99",
            "Content-Length: 3\r\nContent-Range: bytes 10-12/12",
            "Content-Length: 3\r\nContent-Range: bytes 10-12/*",
            "Content-Length: 3\r\nContent-Range: bytes +10-12/99",
            "Content-Length: 0\r\nContent-Range: bytes 10-9/10",
            "Content-Length: 3\r\nContent-Range: bytes 10-12/99\r\nTransfer-Encoding: chunked",
            "Content-Length: 3\r\nContent-Range: bytes 10-12/99\r\nContent-Encoding: gzip",
            "Content-Length: 3\r\nContent-Range: bytes 10-12/99999999999999999999",
            "no colon",
        ] {
            assert_eq!(
                read(answer(extra).as_bytes(), 64).err(),
                Some(Error::Answer),
                "{extra}"
            );
        }
        let long = answer("Content-Length: 3\r\nContent-Range: bytes 10-12/99") + "abcd";
        assert_eq!(read(long.as_bytes(), 512).err(), Some(Error::Answer));
        assert_eq!(read(&vec![b'a'; HEAD + 1], 512).err(), Some(Error::Answer));
        for (text, status) in [
            ("HTTP/1.1 200 OK\r\n\r\n", 200),
            (
                "HTTP/1.1 302 Found\r\nLocation: https://other/a\r\n\r\n",
                302,
            ),
            ("HTTP/1.1 404 Not Found\r\n\r\n", 404),
        ] {
            assert_eq!(read(text.as_bytes(), 5).err(), Some(Error::Status(status)));
        }
        assert_eq!(
            read(b"HTTP/1.0 206 Old\r\n\r\n", 5).err(),
            Some(Error::Answer)
        );
    }
}
