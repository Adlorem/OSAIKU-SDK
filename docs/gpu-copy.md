# Private GPU copy queues

An application can use `osaiku_runtime::gpu_copy` to copy byte ranges on a
secondary GPU. Request `GPU_RENDER` in the signed manifest (mask value `16` in
`[package].permissions`). The host must grant this right. The operator
must also enable app copies in Device Manager after a successful hardware
test on that adapter. The grant lasts at most until restart.

Use `CopyQueue::open_approved()` for the one approved adapter. Use
`CopyQueue::open(device)` to require a specific system device ID. Inspect
`queue.device()` to learn the granted ID. A missing grant or device returns
`Error::Unavailable`. A caller without the right receives
`Error::PermissionDenied`. The presentation adapter stays unchanged.

## Submit once, poll from the event loop

Keep the queue and pending transfer in application state. All offsets and
sizes are byte counts. Native queue creation is available on OSAIKU x86-64.
The following functions work with a native queue or a test transport.

```rust
use osaiku_runtime::gpu_copy::{Buffer, CopyQueue, Error, Fence, FenceStatus, Transport};

struct Pending {
    src: Buffer,
    dst: Buffer,
    fence: Fence,
}

fn submit<T: Transport>(queue: &mut CopyQueue<T>) -> Result<Pending, Error> {
    let src = queue.alloc(256)?;
    let dst = queue.alloc(256)?;
    queue.write(src, 4, b"example")?;
    let fence = queue.copy(src, 4, dst, 12, 7)?;
    Ok(Pending { src, dst, fence })
}

fn on_tick<T: Transport>(
    queue: &mut CopyQueue<T>,
    pending: &Pending,
) -> Result<Option<[u8; 7]>, Error> {
    match queue.poll(pending.fence)? {
        FenceStatus::Queued | FenceStatus::Running => Ok(None),
        FenceStatus::Failed => Err(Error::Failed),
        FenceStatus::Lost => Err(Error::Lost),
        FenceStatus::Complete => {
            let mut out = [0; 7];
            queue.read(pending.dst, 12, &mut out)?;
            queue.free(pending.src)?;
            queue.free(pending.dst)?;
            Ok(Some(out))
        }
    }
}
```

On OSAIKU, create the queue with `let mut queue = CopyQueue::open_approved()?;`.
Call `submit` once. Retain the pending state while `on_tick` returns
`Ok(None)`. Discard that state on completion. Call `queue.close()` on
shutdown, cancellation or an error, including partial setup. Dropping
the Rust value alone does not close the queue. The host also reclaims it
when the process exits or loses its grant.

## Reuse after completion

Use `CopyQueue::open_approved_persistent()` or
`CopyQueue::open_persistent(device)` to request reuse across completed
copies. A queue opened this way can wait for `FenceStatus::Complete` before
issuing the next copy. The broker checks hardware completion, data integrity,
PCI state and isolation before reporting success. The channel can still be
bound at this point. Use the default open methods if your code requires
teardown before completion.

For best results submit the next copy immediately after observing `Complete`.
It must fit the pages and write permissions already mapped for this queue.
The current service allows at most 12 hardware submissions on the same
channel. It stops waiting after 250 ms or 256 maintenance passes. Polling
does not extend the deadline. Contention, a change in mappings or a host
operation can end reuse earlier. A compatible new request can still succeed
on a fresh channel. An application cannot infer channel reuse from its fence.

An allocation, read, write or free can trigger teardown and return
`Error::Busy` even after completion. Retry only the refused operation on
a later event-loop turn. Keep a separate state for the final read and each
free. The [VRAM Test example](../examples/vram-test/src/transfer.rs) shows
the full sequence, including the final read and byte comparison.

## Measure a copy on 2026121606 or later

Use an empty, nonpersistent queue and submit `queue.copy_timed(src, 0,
dst, 0, 65_536)` once. Both buffers must cover the whole range. Keep
the returned fence and call `queue.poll_timed(fence)` from the event loop.
The service refuses other copies on that queue with `Busy` until the timed
request finishes. A persistent queue rejects timed requests with `Invalid`.
Only the most recent accepted timed fence has a timing record. Polling an
older or ordinary fence with `poll_timed` returns `Error::Stale`.

The result is `(FenceStatus, Option<u64>)`. Only `Complete` can carry a
duration. `(Complete, None)` still means the data transfer succeeded. Skip
the rate when a timestamp is unavailable or inconsistent. Handle failed
or lost fences as for `poll`. Do not retry an accepted copy to get a time.

The duration in nanoseconds sums the GPU intervals around the copy
commands for individual fragments. Each interval includes device command
overhead. Gaps between fragments, setup, polling, data checks and teardown
lie outside those intervals. Divide useful bytes copied, counted once, by
the sum of valid durations in seconds. This measures the effective copy
rate for the current layout. It cannot establish peak VRAM bandwidth.

[VRAM Test](../examples/vram-test/src/transfer.rs) warms up once, then
times three 64 KiB copies and checks each result against a new pattern.
It also records elapsed host time from submission through the successful
poll. Upload and readback are outside both intervals. A missing sample
prevents reporting a full three-copy result for that clock.

## Contract and limits

* Each process incarnation owns at most one queue. The current service admits
  four processes. Each may allocate `MAX_BUFFERS` (4) zero-filled objects of
  1 through `MAX_BUFFER_BYTES` (65,536) bytes and queue `DEPTH` (4) ordinary
  copies. Both `copy` and `copy_timed` can cover a whole buffer. Hosts
  through 2026121605 only support ordinary copies of up to 4096 bytes.
  `Error::NoSpace` means a quota was reached or the broker could not safely
  reserve clean local memory.
* Each host `read` or `write` transfers 1 through `MAX_BYTES` (4096) bytes.
  Advance the byte offset after each successful call. A full buffer needs
  16 such calls in each direction. The message size stays unchanged.
* A successful allocation pins device-local VRAM until free, queue closure,
  process exit or revocation. Bytes survive idle periods, client rotation
  and copy channel teardown. A restart invalidates all objects. The broker
  retains integrity metadata and uses temporary blocks for verification
  and explicit host access. There is no host backing copy or eviction to
  system RAM.
* Copies require distinct source and destination objects on the same queue.
  The broker reserves both objects until all commands referencing them finish.
  Host reads, writes and frees of reserved objects return `Error::Busy`.
  Allocation and host access can also return `Busy` during another transfer
  on the shared aperture. Retry a refused operation on a later event-loop
  turn. A full queue returns `Busy`. An accepted A to B copy may be followed
  immediately by a B to C copy. They execute in submission order.
* The Turing copy engine reads and writes the pinned VRAM pages directly.
  The broker splits work at source and destination page boundaries. Each
  physical page holds 3072 payload bytes. A 4096-byte copy from offset zero
  takes two hardware submissions. An aligned full buffer takes 22. In this
  profile the broker reserves a contiguous range and uses one 4 KiB page
  per MiB. A full buffer can reserve 21 MiB plus 4 KiB of address space.
  Byte offsets need no alignment. Only the GPU writes the destination
  during a copy.
* With the default open methods, queue related copies before polling for
  completion to allow channel reuse.
  The broker can group up to four pending copies from one queue into a
  single run of up to twelve hardware submissions and eight distinct
  data pages. It fixes the set before mapping the buffers. A large copy
  can continue across multiple runs under the same fence. The aligned
  full-buffer case takes six runs on an uncontended standard queue.
  Later requests wait for the next run. If another
  client is waiting at selection time, each turn covers one fragment.
  The broker verifies each result before issuing the next submission.
* One fence covers the entire request. On default queues the fences for a
  run become visible together after hardware releases, channel teardown,
  verification of all affected ranges and final PCI and isolation checks.
  Waiting for `Complete` before submitting another copy starts a fresh
  channel for that copy.
* Partial results stay inaccessible on every queue. Close the queue on
  failure or loss. Discard old handles and fences after `Lost` or `Stale`.
  Avoid replaying an uncertain submission.
* Queue closure revokes handles immediately. Physical cleanup can finish
  asynchronously. The service clears and verifies the pages before reuse.
* The public interface accepts typed copy requests only. It exposes no
  device addresses, arbitrary command buffers, direct memory mappings,
  cross-process sharing, shader execution or presentation.
