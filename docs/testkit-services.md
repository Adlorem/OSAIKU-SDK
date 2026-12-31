# Reproducing low memory and service failures

For file transfers without rendering, call `computer.opened(identity)` and
`app.submitted(identity)` with the same window and keep `computer.run()` alive.
`computer.offer_file(&mut app, name)` sends the file and revokes a refused
scope without polling. A test can deliver the next request while a decoder
or encoder is still busy. `Desk::hand_over` also settles the window.

Put the allocator in the **host integration test binary**. Only one global
allocator can be installed. Keep the native allocator in the native binary.

```rust
use osaiku_testkit::{Computer, Metered};
#[global_allocator]
static HEAP: Metered = Metered;

#[test]
fn the_previous_bytes_survive_a_refused_growth() {
    let pc = Computer::for_package("[package]\nmemory_bytes = 8192");
    let memory = pc.memory();
    let data = memory.run(|| {
        let mut v = Vec::<u8>::new();
        v.try_reserve_exact(4096).unwrap();
        v.push(17);
        assert!(v.try_reserve_exact(8192).is_err());
        v
    });
    assert_eq!(data[0], 17);
    assert_eq!(memory.usage().refused, 1);
    drop(data);
    assert_eq!(memory.usage().used, 0);
}
```

For a window create `Computer::for_package(include_str!("../package.toml"))`
and open `Desk::on(&pc, 800, 600)`. Desk enters the budget for application
callbacks. Tasks submitted from them through `TaskPool` inherit it. Direct
test code can use `pc.memory().run(|| ...)`. The process gets fresh counters
on every open. Read `pc.memory().usage()` after opening. The fields give the
limit, current bytes, peak bytes and number of refusals. Use
`pc.set_memory_limit(bytes)` to change the limit even while a job runs.
A reduced limit leaves existing allocations intact.

`PrivateMemory::new` charges whole 4096-byte pages in a budget scope even
without the global allocator. `Metered` additionally counts live requested
heap bytes, including allocations moved between threads. It does not model
native allocator caching, stacks, the executable, surfaces, driver memory,
VRAM, arbitrary OS threads or physical memory availability. For a manifest
without a memory limit the simulation starts unbounded. Leave room for the
window. An infallible allocation that exhausts the budget can abort the test
process just as it ends a native application. Use fallible reservations for
large buffers. Build with `--release` for realistic worker stack sizes.

## Storage

```rust
use osaiku_runtime::{packages::status, picker, private_data};
pc.fail_private(private_data::PUBLISH, status::FAILED);
pc.fail_picker(picker::WRITE, picker::NO_SPACE);
```

Each service has its own queue. A fault targets the next matching operation
at the front of that queue. Calls to other operations continue normally.
For a short private record use `REPLACE`. A staged private record ends with
`PUBLISH`. A selected file with a known length commits on its last `WRITE`.
To test a permanent full disk use `pc.fill_disk(true)`.

## Network

A script matches the entire request, including the handle and receipt.
No DNS resolver or network socket runs on the host. A package needs the
Internet permission (512). Service-only operations are denied.

```rust
use osaiku_runtime::network::{self, error, op, Message};
use osaiku_testkit::Exchange;
let mut poll = Message::new(op::POLL);
poll.id = 7;
let mut response = Message::new(op::RECEIVE);
response.length = 3;
pc.expect_network(Exchange::new(poll, Err(error::BUSY)));
pc.expect_network(Exchange::new(poll, Ok(response)).bulk(b"abc"));
// With a Desk on pc, the application's ordinary calls consume these steps.
let mut data = [0; 4096];
assert_eq!(network::exchange_bulk(&poll, &mut data), Err(error::BUSY));
network::exchange_bulk(&poll, &mut data).unwrap();
assert_eq!(&data[..3], b"abc");
pc.check_services();
```

For a bulk SEND pass the bytes expected from the caller to `.bulk()`.
For an inline operation use the message's data. An unexpected request gets
INVALID, an empty script gets OFFLINE. Both are reported by
`check_services()`, which also rejects unused responses and storage faults.
Program OFFLINE explicitly when it is the expected result. The script models
the conversation your test specifies. It cannot establish that a real server,
consent dialog or broker will behave that way. See the [executable tests](../testkit/tests/resources.rs).
