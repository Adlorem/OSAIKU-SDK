# Network service v1 (experimental)

The Stage 33 transport dependency is a user-process IPv4 stack over the Driver
Kit L2 channel. Applications use `osaiku_runtime::network`; the kernel owns the
bounded grant/request ledger, not packet parsing. Linking this API grants no
network access. The initial network configuration is **offline**; the trusted
Wi-Fi boot path may connect using an enrolled installation's saved profiles
and select DHCP after association. Manual configuration and application grants
still require trusted `policyd`; the user consent
workflow and typed outbound request broker are implemented by the native Network
panel and Stage 33 control extension below. Runtime acceptance remains pending.

## Wire and admission

Protocol requirement `NETWORK_SERVICE = 10`, version 1; syscall 408 takes
`[0, writable_buffer, 1152, 0, 0]`. The buffer is copied on entry and return.
`osaiku-network-protocol` defines the shared, allocation-free codec. There are
16 little-endian u64 header words followed by 1024 payload bytes:

| Word | Field |
| --- | --- |
| 0–2 | magic `0x3154454e4941534f`, version 1, operation |
| 3–6 | request id, owner endpoint, grant handle, configuration epoch |
| 7–11 | absolute monotonic deadline in ms, budget, kind, IPv4 address, port |
| 12–15 | flags, payload length, signed result, reserved zero |

IPv4 uses the numeric value of four network-order bytes; upper 32 bits are zero.
No pointer, DMA address or native `sockaddr` crosses this interface. Invalid
length/version/reserved/operation is rejected. Worker threads and document
handlers cannot call it in v1. Use the main process thread and retain its own
request id. Grants bind the complete nonzero process generation and PID.

## Policy operations

`CONFIGURE (1)`: flags 0 offline, 1 static, 2 DHCP; length exactly 16. Static
payload: IPv4 bytes 0–3, prefix length 1–30 at byte 4, zero bytes 5–7, gateway
8–11, DNS server 12–15. Gateway/DNS zero means absent. Static host must not be
network/broadcast; nonzero gateway must be on-link. Offline/DHCP payload is all
zero. Configuration changes advance the epoch and retire all grants/requests.

`GRANT (2)`: exact owner endpoint, kind UDP=1/TCP=2/DNS=3, absolute deadline at
most 60 seconds ahead, positive budget. UDP/TCP bind exactly one unicast IPv4
address and port, with no payload and a maximum 1 MiB application-byte budget.
DNS binds one lowercase ASCII hostname in the payload (1–253 bytes, labels up
to 63), address/port zero, at most 16 queries. The reply supplies a new opaque
handle and epoch. Up to 32 grants exist globally, with up to 30 per endpoint
so another client can obtain DNS and TCP grants. Policy selects the
destination; callers cannot retarget a grant. DNS resolution gives **no** UDP
or TCP authority: policy must separately approve the returned address.

`REVOKE (3)`: handle. New operations immediately fail; incomplete requests
become timeout results. The service drops the corresponding socket on its next
turn. Revocation cannot recall packets already handed to the NIC or peer.

## Application operations

Construct `Message::new(operation)`, set the handle and relevant fields and keep
owner/id/result/flags zero. The broker derives destination, owner, kind and
epoch from the grant. A successful submission returns a receipt ID.
By default only one unconsumed request per process is allowed.

| Operation | Request / completion |
| --- | --- |
| `OPEN (4)` | Establish outgoing TCP or bind connected UDP; no listeners. |
| `SEND (5)` | 1–1024 payload bytes; completion flags are bytes accepted. TCP may accept a prefix; only send the remainder next. UDP is one datagram. Acceptance is not a remote delivery receipt. |
| `RECEIVE (6)` | Length is capacity 1–1024; completion length/data contain bytes. TCP can return fewer bytes; EOF is `CLOSED`. UDP ignores other peers and rejects an oversized datagram with `LIMIT`. |
| `CLOSE (7)` | TCP FIN completion (closed/time-wait) or immediate UDP/DNS close; completion retires the grant. |
| `RESOLVE (8)` | DNS grant only, request length zero; completion is four IPv4 bytes. A records only. |
| `STATUS (9)` | Flags: 0 closed, 1 connecting, 2 connected, 3 closing. UDP/DNS session reports connected. These values are independent of the stack's internal enum. |
| `CANCEL (10)` | Pending request id; removes the request **and revokes its grant**. Never replay accepted SEND bytes. |
| `POLL (11)` | Request id; `BUSY` until complete, then consumes the result exactly once. Inspect the returned `result`, not only the syscall result. |

### Lasting connections

A web socket or the download of a large file does not fit 60 seconds and 8 MiB.
An application whose manifest holds the permission `LONG_CONNECTIONS` (32768,
beside asking for connections, 512) can turn a TCP intent for a named site into
one for a connection which lasts until either side closes it:

```rust
let mut m = control::outbound(destination, purpose, class, redaction, deadline, budget)?;
control::for_site(&mut m, host, port, secure)?;
control::lasting(&mut m)?; // the budget becomes `control::LASTING`
```

The deadline of the request is still the time for the person's answer, at most
60 seconds. Consent for ordinary transfers to a site does not cover a lasting
connection: the panel asks once more and says that the connection has no limit
of time or data. Consent for this application instance and a saved one cover it.

The granted handle has no byte limit, and its operations may name the deadline
`u64::MAX`. One RECEIVE may wait on it while SEND, STATUS or CLOSE run beside
it. The system wakes the main thread when an operation is complete, so a silent
connection needs no polling. The service probes a silent peer every 45 seconds
and gives up after 150 seconds without an answer.

RECEIVE answers CLOSED when the peer has said all it wanted, and RESET when the
connection broke before that. Bytes without an announced length are complete only
after CLOSED.

The handle ends with the process, with a withdrawn consent and with another
network configuration. POLL then answers STALE or a result other than zero. A
CLOSE ends it too, even one which runs into its deadline because the peer does
not answer. Collect every receipt: when all places are taken, the oldest one of
a handle that is gone makes room, and its POLL answers STALE.
An application holds at most `LASTING_PER_APPLICATION` (8) of them, and all
applications together `LASTING_SLOTS` (12) of the 32 handles. The request beyond
them is answered with LIMIT, and one without the permission with DENIED. Of
connections allowed one at a time, without consent for their site, four fit at
once. The next request gets BUSY.

Operation deadline zero selects now + 3 seconds. An explicit deadline must be
in the future and no later than the grant deadline. SEND charges requested
length, RECEIVE charges requested capacity, DNS charges one query. Charges are
adjusted to the actual bytes transferred on a partial completion. This
application budget excludes TCP retransmissions and network control packets.

### Independent operations and flow control

`network::Capacity::query()` uses CAPACITY (12). The reply suggests an
initial count based on online CPUs in `kind` and an upper bound in `budget`.
The latter accounts for other clients and reserves seven eighths of uncommitted
application memory for other uses when estimating how many TCP windows fit.
It is a hint, subject to the allocator and the per-process and global limits.
On an older kernel continue using the serial interface if the query fails.

Call `capacity.independent(&mut request)` on each new OPEN, SEND, RECEIVE,
RESOLVE, STATUS and CLOSE to opt in. This sets bit 61 of the flags. The
broker consumes this bit. Different handles can complete out of order. An
uncollected result still holds its handle. A legacy operation never overlaps
an independent operation on the same endpoint. Keep a receipt per handle.
POLL and CANCEL operate on that receipt without the opt-in flag.

`network::Waiting::query()` uses WAITING (13), returning only this endpoint's
unfinished IDs as little-endian u64 values. The hint is non-consuming.
Skip those IDs for one turn, then refresh it. POLL all other receipts,
including cancelled or expired IDs. If the query fails, poll normally.
SEND bytes are copied at admission. Consume the bytes of a collected RECEIVE
before reusing its scratch buffer. No new worker-thread syscall access is granted.

`TransferWindow` takes measured bytes, elapsed time, backlog and explicit
pressure via `TransferSample`. It probes higher concurrency on demand,
backs out a probe below 5% improvement, and reduces new admissions on
pressure. Always let existing transfers drain when the target falls.
Pending reads alone are not a pressure signal.

Errors: INVALID -5, DENIED -8, LIMIT -10, UNSUPPORTED -11, STALE -12, BUSY -13,
TIMEOUT -14, OFFLINE -15, CLOSED -16. A failed submission accepts no request;
BUSY may be retried. After acceptance, poll its id instead of resubmitting.

## Service lifecycle and limits

Only the registered network service endpoint may use TAKE 20, COMPLETE 21,
CONFIGURATION 22, VALIDATE 23, LINK_STATE 24 and PUBLISH_UTC 25. Completions must match the
taken id/owner/handle/epoch, fit the request's output bound, and occur once.
The service validates grants on a 100 ms cadence. CLOSE immediately frees
the service slot at reply collection. Its L2 wait is bounded to 10 ms.
Owner exit clears its grants/requests. Service loss/replacement resets policy
to offline. Link loss advances the epoch and retires grants while preserving
static/DHCP selection; applications need new policy grants after recovery.
DHCP lease loss removes the address and sockets; there is no static fallback.

After IPv4 configuration, the service obtains UTC using an SNTPv4 request on
UDP port 123. DHCP option 42 supplies the preferred server. With static
addressing or when the DHCP server omits the option or its time server fails,
the client can query Cloudflare at 162.159.200.1 or 162.159.200.123. A reply
must come from the selected endpoint and echo the outstanding request. A
successful sample is refreshed hourly and a new connection starts a fresh query.
This system socket is independent of application Internet permissions.

`PUBLISH_UTC (25)` carries the active epoch and eight little-endian bytes of
Unix time in microseconds. The kernel accepts it from the registered service
after link-up and publication of an applied IPv4 address. The sample and
calibrated counter supply `CLOCK_REALTIME` across disconnects.

The profile selects one Ethernet or Wi-Fi interface, up to 32 sessions, 1500-byte
IP MTU, 4096-byte UDP buffers, and 32-frame RX/TX queues. TCP allocates
both directions at OPEN, before negotiating window scaling. The service
reserves address space for a 2 MiB window per direction for each potential
socket. Up to ten live pairs can use 8 MiB per direction in the 256 MiB
private window. Allocation can fall back to the smaller pair. A live
socket keeps its original size until close. The service has
no heap allocator, IPv6, IP fragmentation, listeners, raw sockets, proxy, mDNS,
or packet forwarding. ARP, ICMP echo, DHCP, NTP and DNS control traffic is generated
by the service only while enabled. The pinned stack is smoltcp 0.14.0 (0BSD),
with bounded socket storage and checksum validation. It is not linked into
the kernel. Runtime stack/image memory is separately charged to this service.

## Stage 33 / HTTPS boundary

This API supplies transport and consent, not authenticated encryption. A program
adds that itself with [`osaiku-https`](https-downloads.md).
Stage 33A/33C now bind typed outbound intents to exact application instances,
purpose, data class, declared redaction and approved destinations.
That library checks the certificate chain, the hostname and the dates, against
roots the program gives. Trusted UTC and the download service of the system
remain required before package downloads. Plain TCP success is not HTTPS
acceptance. DNS is unauthenticated; validate both policy destination and TLS
identity after resolving. Keep package URL/redirect and timeout restrictions
in the OS installation plan. VM/browser/file/clipboard gates in 33D–33Z remain
separate. None of these depend on Wi-Fi or additional physical NIC families.

## Stage 33 control extension (2026-11-07; acceptance pending)

Existing operation numbers and v1 layouts remain unchanged. New opcodes fail
closed on old kernels; deploy kernel, SDK clients and services together.

| Operation | Contract |
| --- | --- |
| OVERVIEW 30 | Public, no grant. flags desired mode, address medium 0 Ethernet/1 Wi-Fi, epoch configuration generation, kind global state 0 offline/1 no service/2 no link/3 acquiring address/4 configured/5 DHCP timeout. length 34: desired IPv4 record at 0..16, applied at 16..32, medium observations at 32/33 (0 no channel, 1 down, 2 up). result is configuration error. Never socket STATUS or proof of Internet. |
| PUBLISH_STATE 31 | Network service only, matching config epoch. length 18: applied IPv4 and two medium observations; result configuration error. |
| CONTROL 32 | Trusted NetworkManager role only and one-use physical action receipt. kind CONFIGURE=1, WIFI_ON=2, WIFI_OFF=3. CONFIGURE uses existing payload/mode with address selecting medium. Wi-Fi flags 1 permits TPM profiles, length zero. Returns id, not completion. |
| POLICY_TAKE 33 / POLICY_DECIDE 34 | policyd only; exact pending id and owner. Decision revalidates the live application instance. Public callers cannot impersonate the policy service. |
| CONTROL_POLL 35 | Owner/id; BUSY until terminal result, consumed once. Request admission deadline 30 s. Wi-Fi-on completion returns authority epoch and SESSION_DEADLINE (u64::MAX); the panel then asynchronously submits RADIO. Explicit revocation or owner/service termination ends authority; individual operations remain bounded to 30 s. |
| OUTBOUND_REQUEST 36 | Live application only; kernel replaces owner and package identity. Destination, deadline/budget and intent payload described below. Returns stable request id. |
| OUTBOUND_ROW 37 | The panel reads one slot. Slots 0–7 hold individual requests (0 pending, 1 active, 2 completed or revoked). Slots 8–15 hold site sessions (3) or application sessions (5). State 3 reports the TCP allowance even if the first request was DNS. Slots 16–31 hold personal permissions and 32–71 hold computer-wide permissions (7 saved, 8 committing, 9 write failed, 10 blocked). The reply carries the stable ID. Bytes 384–511 identify the package or show the stored label for a shared entry. |
| OUTBOUND_DECIDE 38 | The panel supplies a physical action receipt and stable ID. Flag 0 denies, 1 allows one operation, 2 allows the named origin, 4 allows this application instance, and 6 saves Internet access for the signed application. Each handle still goes through policyd. |
| OUTBOUND_RESULT 39 | The owner polls the request ID until it completes. A successful result gives the handle and epoch for OPEN or RESOLVE. |
| OUTBOUND_REVOKE 40 | The panel supplies the selected ID and a physical receipt. Revoking a personal permission removes it from OSAIFS. Revoking a computer-wide default records a block. Both invalidate the affected handles. |
| OUTBOUND_LIST 41 | The trusted panel receives 72 consecutive nine-byte slots. Each holds a little-endian u64 ID and a one-byte state. ID zero denotes a free slot. Connections covered by an existing permission are omitted. Bit 0 requests opening the panel. Bit 1 indicates that the current session can manage computer-wide permissions. The SDK can also read the earlier 32-slot directory. |

`control::outbound(Destination, purpose, DataClass, Redaction, deadline, budget)`
constructs the typed request. Payload byte 0 is UTF-8 purpose length 1..124,
byte 1 data class (1 metadata, 2 user data), byte 2 redaction (1 not needed,
2 applied). The purpose occupies bytes 4..128 with zero padding. For an
ordinary request byte 3 is zero. Ordinary TCP and UDP use length 128. DNS
appends the exact lowercase ASCII name starting at offset 128. The caller
declares the data class and redaction. Packet contents and credentials remain
outside this record.

For HTTP or HTTPS, call `control::for_site(&mut request, host, port, secure)`
after constructing the request. Byte 3 then identifies the scheme (1 HTTP, 2
HTTPS), the port is explicit and both DNS and TCP carry the canonical host.
The system binds an approved site to the requesting process generation,
configuration epoch, scheme, host, port, data class and redaction. Named TCP
opens must match the address returned by that site's resolver grant or its
literal IPv4 address. Each TCP operation still has its own byte budget. HTTPS
clients authenticate the requested hostname against the peer's TLS certificate.

The panel holds eight individual requests and eight site or application sessions.
Previously authorized transfers have a separate ledger with room for every
receipt and never occupy
the saved-rule rows or create new permissions.
An Internet session covers new destinations for the same process instance.
The protected OSAIFS system volume can remember 16 applications by verified
publisher and package ID. The panel publishes a permanent change after commit.
Saved applications appear in the list even after their processes exit.
Computer-wide defaults are attached to trusted application identities.
Administrators can revoke a default with OUTBOUND_REVOKE. They can also
block installed packages by publisher and package ID. A block closes active
Internet handles, survives restarts, overrides personal grants and prevents
new prompts. OUTBOUND_DECIDE (ALLOW_REMEMBERED) on a blocked row removes
the restriction. For an installed package this restores ordinary consent
checks without creating a grant. Local network permissions are independent. A
deadline is an absolute monotonic time up to 60 seconds ahead and includes
the wait for user consent. Named HTTP(S) TCP requests can ask for up to 8 MiB.
Ordinary TCP/UDP transfers allow up to 1 MiB and DNS allows up to 16 queries.
Revoking the site closes its active handles. A network epoch change or process
retirement also invalidates its permissions.

`control::configuration` is shared preflight: validates IPv4 fields including
on-link gateway, network/broadcast host rejection, unsupported mode/interface,
and exact payload shape. DHCP acquisition times out after 30 s, clears pending
egress and reports CONFIGURATION_FAILED; Apply or link recovery starts a new
attempt. Up to four L2 channels are retained, but only the first live channel
of the selected medium feeds the single IPv4 stack. Nonselected RX is returned.
The Driver Kit channel receipt now carries medium in byte 75 (0 Ethernet, 1
Wi-Fi), authenticated by the native DirectDevice profile.

### Wi-Fi observations and privacy

Wi-Fi syscall 409 adds OBSERVE 35 (public) and PUBLISH 36 (wifid only). Cached
status expires after 3 s or service replacement. State/capabilities/device/
generation/scan serial remain typed header fields; connected status carries
36 bytes of profile metadata: SSID length, security, two zero bytes, padded
SSID. No credential is returned. Operational STATUS still requires authority.

The panel uses existing asynchronous RADIO, SCAN/SCAN_ROW, profile PUT/GET/
FORGET, CONNECT, CANCEL, DISCONNECT and POLL operations. SSID results have a
30 s TTL and generation/serial checks. Saved profiles use either process/epoch
memory or the existing installation TPM vault. Hiding the panel keeps its process
and radio session alive; terminating a radio owner or its service revokes that
session. Manual Wi-Fi enable selects DHCP first when no Wi-Fi configuration
exists; it preserves an explicit Wi-Fi static/DHCP choice. DHCP acquisition
requires an associated link and is not a prerequisite for starting the radio.

BOOT_SESSION 37 is restricted to the trusted wifid boot client: BEGIN requires
the installation vault, is available once per boot and is refused after manual
radio control. The client starts radio only if it finds a saved profile, scans
for a matching network and makes at most two attempts within 120 s. Following
association, DHCP selection preserves an existing Wi-Fi configuration or a
configured Ethernet with a live link. BOOT_ATTACH 38 lets the authenticated
panel control the service-owned session without changing its epoch or hardware
binding; panel termination detaches that controller without revoking the boot
owner. Manual intervention stops the boot attempt. Unsupported reset/firmware
or TPM admission remains a refusal, never an insecure fallback.

Copied request payloads are scrubbed on drop. A pressed network unfolds its
connection in the list, under its row. The open connection retains the typed
password across submission/errors for correction or retry and scrubs it on
success, cancel, another network, close or session loss. Only a mask enters the
declarative document. The eye in the field shows the characters through
`WindowApplication::private_text`, in the picture of the field alone
([password field](ui-v1.md#password-field)).
The trusted NetworkManager cannot export a window context to an agent.
Acceptance remains scoped to documented tests and individual hardware reports;
it does not establish general NIC compatibility or HTTPS support.
