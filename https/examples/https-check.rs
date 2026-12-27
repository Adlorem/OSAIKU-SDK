//! Downloads one file for `tools/test_https.py`, over the host's own sockets.
use osaiku_https::{Client, Error};
use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::atomic::{AtomicU64, Ordering},
    time::{Instant, SystemTime},
};

static AHEAD: AtomicU64 = AtomicU64::new(0);
fn now() -> Option<u64> {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?;
    match AHEAD.load(Ordering::Relaxed) {
        u64::MAX => None,
        ahead => Some(now.as_secs() + ahead),
    }
}
fn download(client: &Client, a: &[String], bytes: u64) -> Result<Vec<u8>, Error> {
    let mut file = Vec::new();
    let mut total = None;
    loop {
        let mut part = client.part(&a[1], file.len() as u64, bytes)?;
        if let Some(size) = total {
            part.expect_total(size);
        }
        let mut stream = TcpStream::connect(&a[2]).map_err(|_| Error::Ended)?;
        while !part.is_done() {
            while !part.outgoing().is_empty() {
                let sent = stream.write(part.outgoing()).map_err(|_| Error::Ended)?;
                part.sent(sent);
            }
            let count = stream.read(part.room()).map_err(|_| Error::Ended)?;
            if count == 0 {
                return Err(Error::Ended);
            }
            part.received(count, &mut |body| file.extend_from_slice(body))?;
        }
        total = part.total();
        if total == Some(file.len() as u64) {
            return Ok(file);
        }
    }
}
/// root.der, url, address:port, bytes of one part, seconds ahead, output file
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    AHEAD.store(a[4].parse().unwrap(), Ordering::Relaxed);
    let root = std::fs::read(&a[0]).unwrap();
    let begin = Instant::now();
    let result =
        Client::new(&[&root], now).and_then(|client| download(&client, &a, a[3].parse().unwrap()));
    match result {
        Ok(file) => {
            println!("ok {} {}", file.len(), begin.elapsed().as_millis());
            std::fs::write(&a[5], file).unwrap();
        }
        Err(error) => println!("error {error:?}"),
    }
}
