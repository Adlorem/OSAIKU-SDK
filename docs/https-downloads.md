# HTTPS downloads (experimental)

`osaiku-https` downloads a file over HTTPS. It does no I/O, so the same code
runs in an OSAIKU program over the [network service](network-service-v1.md) and
on a development computer over its sockets.

```rust
let client = Client::new(&[root_der], now)?;
let mut part = client.part("https://packages.example/hello.osapp", from, bytes)?;
// Send all of part.outgoing(), report it with part.sent(n), receive into
// part.room() and report that with part.received(n, &mut |body| ...),
// until part.is_done().
```

## What it guarantees

- Only TLS 1.3, with X25519, ChaCha20-Poly1305 and ECDSA certificates on the
  curves P-256 and P-384. RSA certificates are refused.
- The certificate must name the server and come from a root the program gave.
  There is no list of public authorities. Without a known time there is no
  connection.
- Nothing about the wanted file is sent before the certificate is accepted.
- By default `body` gets exactly the requested range up to the end of the file.
  A redirect, a compressed or chunked answer, a different start offset and a
  connection that ends early are errors.

TLS says who the server is and that nobody on the way read or changed the
bytes. It never says that a package may be installed: the signature and the
digest from the repository index decide that, as for a file from a USB drive.

## What the server needs

Any static file server that speaks TLS 1.3 on port 443 and answers `Range`
requests with `206 Partial Content`. Addresses follow the
[repository rules](application-packages.md#repository-authoring): a DNS name and
a plain path. A private server can have a certificate from its own root.

A file comes in parts because one network permission carries at most 8 MiB and
60 seconds. Pass the first `part.total()` to `part.expect_total(size)` before receiving
any subsequent part. The client rejects a different length before delivering
any of that part. Check the digest of the whole file at the end.

Some servers limit the number of bytes in one response. To accept a shorter
range, call `part.allow_shorter_range(minimum_bytes)` before receiving it.
The response must still start at the requested offset, fit in the requested
range and have matching `Content-Length` and `Content-Range`. Choose a minimum
to bound the number of requests. The final range can be smaller if it reaches
the end of the file. Count the bytes delivered to `body` and use the next
offset for the following request. With this option, `part.is_done()` means
the response is complete. Compare the next offset with `part.total()` to
find out whether the file is complete.

## What the program needs

A global allocator with about 1 MiB, `stack_bytes = 262144` and the internet
permission (512) in `package.toml`. The processor must have `RDRAND`.
[HTTPS Download](../examples/https-download/README.md) is a complete example.

Build it with its own `cargo build -p`. Cargo joins the features of everything
built by one command, and the TLS libraries turn on `alloc` in libraries that
programs without an allocator use too; those then fail with "no global memory
allocator found".

`python tools/test_https.py target/debug/examples/https-check` runs the client
against OpenSSL, after `cargo build -p osaiku-https --example https-check`.
