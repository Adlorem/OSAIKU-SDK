# Application packages v1

This is the reference of the package format, its tools and the services that an
installed program uses. To write a program, begin with
[Writing an application](writing-applications.md); it says what to put into
`package.toml`. For an application the chapters to know are
[Tools](#tools), [Files an application opens](#files-an-application-opens),
[Private application data](#private-application-data-a5) and
[Protected file picker](#protected-file-picker-a5).

`osaiku-package` is the single `no_std`, allocation-free source for package,
compatibility, repository, publisher-policy and system-release validation. It
has no OS checkout dependency and no private-key loading code. `osaiku-runtime`
reexports compatibility types; the OS reexports exactly those same types.
The host Python serializer is checked against the shared Rust parser before
publishing output. It is not a second verifier.

These tools create and verify artifacts. They do not install or run them.
Package signatures do not grant capabilities or system roles. Themes uses the
public `appearance` and `picker` clients and reads the generic kernel-issued
launch context through `hosted::run`. Its application-owned image decoder and
view helper require no private OS ABI. `examples/window-hello/package.toml`
provides a second independent package, `dev.sdk-examples.counter`; it uses no
built-in application slot. Both are OSAIKU executables, not host programs.

## Tools

Use the pinned Rust toolchain and Python 3.11+. Signing requires the dependencies
in `tools/requirements-package.txt`. Inspect/verify do not import private-key code
or require cryptography. From the SDK root, build the shared checker:

```text
cargo build --locked -p osaiku-package --example package-check
python tools/package.py --checker target/debug/examples/package-check pack examples/native-hello/package.toml --executable path/to/osaiku-native-hello --key /private/location/publisher.seed --output hello.osapp
python tools/package.py --checker target/debug/examples/package-check inspect hello.osapp
python tools/package.py --checker target/debug/examples/package-check trust-add --policy approved.policy --public-key publisher.pub --fingerprint EXACT_SHA256_OF_PUBLIC_KEY --domain application --epoch 1
python tools/package.py --checker target/debug/examples/package-check verify hello.osapp --policy approved.policy
```

On Windows the checker has `.exe`. An OS checkout may configure a different
Cargo target directory; pass that actual checker path. Seed and public key
files contain exactly 32 raw bytes each. `new-key --key NEW.seed --public-key
NEW.osakey` makes such a pair and prints the fingerprint. It overwrites nothing and
refuses a seed inside a repository. Use distinct paths and reserve `.osakey`
for the public key. Another trusted Ed25519 implementation does as
well. Keep seeds outside repository checkouts, and approve the public key fingerprint
independently. Packages contain only the fingerprint, not a
trusted key. The tool refuses private-key paths inside SDK or containing
repository roots. The committed test key/vectors are public test material and
must never be approved for production. Test key files are ephemeral.

`trust-add` requires an explicit matching fingerprint and a strictly increasing
policy epoch. It does not accept a key embedded in an application. Repository
keys require separate approval with `--domain repository`; system keys use
`system`. The same mathematical key approved for one domain has no authority
in another. `trust-revoke` uses the same explicit public-key arguments and a
new epoch. Revoked entries cannot silently be reapproved. Policy edits use an
exclusive lock and atomically replace the validated record. Interrupted locks
cause refusal; an administrator may remove a stale lock after checking no editor
is active. Policy files are trusted host configuration, not download formats.
Runtime storage must protect them and persist epoch floors against rollback.

`verify --release-floor N` rejects older releases unless a host-approved
`--rollback-digest` names precisely that complete package SHA-256. The CLI does
not infer that approval or update a runtime catalog. A catalog must additionally
reject a different digest for an already published release and bind approval to
its current identity, policy and operation generation.

## Files an application opens

A package names the files it can open by their endings, without the dot:

```toml
[opens]
names = ["mp4", "wav"]
```

Files and the desktop use the lists of all installed applications to find the one
for a double click. With one application the file opens at once. With several the
system asks which one to use and can remember the answer for that person. The
person changes it with "Open with..." in Files or in System Settings.

The list is signed with the package and shown before installation. It grants no
permission: the application still gets each file only after a person opened it.
Every list needs `SELECTED_FILE_READ` and a window. An ending has at most 12
lower-case letters and digits and the list at most 256 bytes. The endings of
packages and drivers (`osapp`, `osap`, `osadrv`, ...) belong to the system.

The word `https` is no ending. It says that the application opens addresses of the
web, `http` ones as well. When a person presses a link in another program, the system
shows them the address and every such application, and asks each time. The window gets
an [`address::Offer`](../runtime/src/address.rs), which it reads once.

An application that declares files has to accept `picker::OpenScope`, see
[Files opened from outside](#files-opened-from-outside).

## Application categories

Set `category = "system"` (for example) in an application's `[package]`
table. Accepted stable identifiers are `other`, `system`, `utilities`, `office`,
`graphics`, `multimedia`, `internet`, `games`, `development`, and `education`.
An unknown identifier is refused before publishing a package. Categories are
signed discovery metadata; they grant no permissions, roles or trust.

The shell supplies category labels in the language of the person, independently of
these stable identifiers. Its all-applications tab is a filter, not a manifest
category. Category identifiers must not become translated strings. Packages without
the field remain readable and use the `other` category.

The release manifests classify Themes and System Manager as System, Document
as Office, and the native/window SDK examples as Development. These rebuilt
packages target a fresh system installation; no on-disk catalog migration is
implied. The Start grid derives entries only from native installed packages.
It uses the package display name and icon; no separate shortcut file is needed.

A fresh system installation provisions Themes and System Manager into the native
application store using the authenticated release's application publisher and
the normal verified installation transaction. Document stays optional. Default
provisioning runs only during fresh installation, before boot publication;
normal boot/update never recreates a default package the user uninstalled.

Ship a UTF-8 SVG alongside the manifest. The packer includes the exact source
bytes as a signed component. An application can supply its own artwork at
installation time with this declaration.

```toml
[[resources]]
name = "icon.svg"
path = "icon.svg"
kind = "icon"
```

The desktop uses this artwork in Start, the installed package list, pinned and
running taskbar buttons, and the window title bar. The maximum source size is
64 KiB. Use a self-contained static SVG with a viewBox, convert text to paths
and embed colours in the SVG. Paths, transforms, gradients and transparency
are supported. External files, fonts, scripts and embedded bitmaps are unused.

New artwork is rasterized in an isolated userspace process when first preparing
the installed catalog. The resulting straight-alpha atlas is saved beside the
installed executable as `icon-v1.argb` and reused after reboot. The shell
identifies artwork by the signed SVG's full SHA-256 digest. A package upgrade
can replace the artwork under the same filename. The read-only boot catalog can
draw matching boot rasters before an installed volume becomes available. Missing or unreadable artwork uses
the desktop fallback.

The shell caches the complete installed discovery metadata within the native
store's existing 32-application bound. Catalog mutations refresh this snapshot
before completion even while Start is closed; unchanged digests reuse their
metadata. Opening, filtering and scrolling a ready snapshot require no storage
request. Serviced warms it after boot/remount, and explicit refresh retries a
failed fill. Cache metadata never grants launch authority: catalog generation,
policy and selected package identity are still checked when launching.

## Repository authoring

```toml
[repository]
id = "dev.example.repository"
sequence = 1
issued_at = 1792627200
expires_at = 1792713600
epoch = 2

[[entries]]
package = "hello.osapp"
url = "https://packages.example/hello.osapp"
description = "Says hello."
description_pl = "Wita się."
```

The description is one line of at most 96 bytes that the Package Manager shows
under the name, `description_pl` where the system speaks Polish. The Polish line
is optional. The name and the version come from the package itself.

```text
python tools/package.py --checker target/debug/examples/package-check index-pack repository.toml --key /private/location/repository.seed --output catalog.osaidx
python tools/package.py --checker target/debug/examples/package-check index-inspect catalog.osaidx
python tools/package.py --checker target/debug/examples/package-check index-verify catalog.osaidx --policy approved.policy --now TRUSTED_UTC_SECONDS --repository dev.example.repository --sequence-floor 0 --checkpoint 0000000000000000000000000000000000000000000000000000000000000000 --package hello.osapp
```

Zero sequence/checkpoint is for a newly approved repository only. Persist the
returned sequence and digest before using its entries; pass the persisted values
on later checks. Equal sequence requires identical bytes; a smaller sequence is
rejected. The index must not be from the future or expired, and its validity
interval is at most 90 days. Sign it again before that, also when no package has
changed; the packages themselves do not expire. Missing trusted time is an error. `--package`
also checks the selected package's publisher policy and exact entry binding;
repository trust alone never approves a publisher.

V1 URLs are HTTPS on port 443, a lowercase DNS hostname and a nonempty ASCII
path using alphanumerics, `-._~/`. Empty/dot path segments, credentials, query
strings, fragments, percent escapes, IP literals, explicit ports and redirects
are unsupported. The runtime broker must also enforce approved destinations
after DNS resolution and validate TLS 1.3 hostname, chain and certificate times.
These authoring tools do not perform network I/O.

## Canonical binary format

All integers are little-endian; strings occupy fixed fields, with nonempty UTF-8
content and zero padding (no embedded NUL, control or bidirectional override
characters). Package IDs are at most 128 ASCII bytes: dot-separated components
start with a lowercase letter, end alphanumeric and contain lowercase letters,
digits or hyphens. `osaiku`, `org.osaiku` and their subnamespaces, plus built-in
service/application names, are reserved. Version/SDK labels are up to 64 ASCII
alphanumeric/`._-+` bytes and have no compatibility authority.

Every object begins with a 192-byte envelope:

| Offset | Field |
| --- | --- |
| 0 | 8-byte magic: `OSAPPK01`, `OSAIDX01`, or `OSASYS01` |
| 8 / 12 | u32 version 1 / u32 header length 192 |
| 16 / 24 | u64 exact total bytes / u64 policy epoch |
| 32 / 64 | SHA-256 public-key fingerprint / SHA-256 entire payload |
| 96 | u64 payload length |
| 104–127 | zero |
| 128–191 | Ed25519 signature |

The signed message is the exact domain followed by envelope bytes `[0,128)`.
Frozen domains (including trailing NUL) are
`OSAIKU/application-package/v1\0`, `OSAIKU/repository-index/v1\0`, and
`OSAIKU/system-release/v1\0`. The signature therefore binds metadata, component
hashes, payload, epoch, identity and exact sizes. Strict Ed25519 verification is
used. The trusted policy must be at least the signed epoch and the key's minimum
accepted epoch must not exceed the signed epoch. Revocation always overrides.

Package payload begins with a 512-byte manifest, compatibility record, zero
padding to eight bytes, then 112-byte component descriptors. Metadata totals at
most 16 KiB. There are one ELF and at most 128 resources. Package size is at most
256 MiB, application ELF at most 192 MiB, each ordinary resource at most 16 MiB. Components
follow in descriptor order, eight-byte aligned, with zero padding and no gaps,
overlap or trailing data beyond that alignment. Hashes cover actual component
bytes, and the envelope additionally covers all padding.

| Manifest offset | Field |
| --- | --- |
| 0 / 8 / 12 | `OSAMNF01`, u32 manifest version 1 through 5, u32 metadata size |
| 16 / 24 | u64 monotonic release / requested permission bits |
| 32 / 40 | u64 memory budget / I/O budget |
| 48 / 50 / 52 | u16 threads (1–63 for applications, 1–16 for drivers), instances (1–64), surfaces (0–16) |
| 54 / 56 / 58 | u16 entry (1 native, 2 window), preferred width/height |
| 60 / 62 | u16 compatibility length / component count |
| 64 / 192 | 128-byte ID / 128-byte display name |
| 320 / 384 | 64-byte version label / 64-byte SDK label |
| 448 | v2–v5 u16 category. In v1 bytes 448–511 are zero. |
| 450–455 | v4 and v5: bit 0 of byte 450 says that the private data budget is given, otherwise the platform default applies. v5: bit 1 says that the stack size is given. All remaining bits, bytes and earlier versions use zeros. |
| 456–463 | u64 private data budget for v3, or with bit 0 of byte 450, otherwise zero. |
| 464–467 | u32 initial stack size in bytes for v4, or with bit 1 of byte 450, otherwise zero. |
| 468–469 | v5 u16 length of the list of opened files, 1–256 bytes, otherwise zero. |
| 470–511 | Zeros. |

In v5 the list of opened files stands between the padded compatibility record and
the component descriptors, itself padded with zeros to eight bytes. It is the
endings of file names, without the dot, in alphabetical order, each once, with one
space between them: `mp4 wav y4m`. An ending has 1–12 small ASCII letters and
digits. A package with a list has a window and asks for selected-file read. The
endings `app`, `osadrv`, `osakey`, `osap`, `osapp`, `osasrc` and `pkg` belong to
the system and are rejected.

Manifest v2–v5 category numbers are 0 Other, 1 System, 2 Utilities, 3 Office,
4 Graphics, 5 Multimedia, 6 Internet, 7 Games, 8 Development, 9 Education.
All other numbers, unknown manifest versions and nonzero reserved bytes are
rejected. The packer emits v5 for `[opens]`, v4 for `stack_bytes`, v3 for `private_data_bytes`
alone or with a category, v2 for a category alone and v1 when all are omitted.
The v1–v3 encodings and existing known-answer vectors remain unchanged.
The signed envelope and component format remain v1; a category change alters
signed metadata and therefore the complete package digest.

Application memory requests are 4096 through 4,294,967,295 × 4096 bytes. I/O requests are 1 through
16 MiB. Native entry has no surface or window dimensions; window entry requires
at least one surface and dimensions 64–4096. Requests never override host policy.
The permission bits are

| Bit | Value | Name in `launch::permission` | Allows |
| --- | --- | --- | --- |
| 0 | 1 | `SELECTED_FILE_READ` | reading a file that the person chose |
| 1 | 2 | `SELECTED_FILE_WRITE` | writing a file that the person chose |
| 2 | 4 | `DESKTOP_APPEARANCE_WRITE` | changing the look of the desktop |
| 3 | 8 | `SYSTEM_METRICS_READ` | reading the load of the computer |
| 4 | 16 | `GPU_RENDER` | drawing with the graphics card |
| 5 | 32 | `DISK_INFO_READ` | reading the state of the disks |
| 6 | 64 | `DATE_TIME_WRITE` | setting the clock and the time zone |
| 7 | 128 | `FOLDER_PICTURES_READ` | with bit 0, the other pictures in the folder of a chosen one |
| 8 | 256 | `RUN_OWN_CODE` | running machine code of its own |
| 9 | 512 | `INTERNET` | asking for connections to the internet |
| 10 | 1024 | `KEYBOARD_LAYOUT_WRITE` | choosing the keyboard layout |
| 11 | 2048 | `ACCOUNTS_WRITE` | managing accounts |
| 12 | 4096 | `FILE_PROGRAMS_WRITE` | choosing which program opens which files |
| 13 | 8192 | `AGENT_ANSWERS` | answering an agent's questions about its window |
| 14 | 16384 | `AGENT_CHANGES` | with bit 13, taking changes that the person has approved |
| 15 | 32768 | `LONG_CONNECTIONS` | with bit 9, connections without a limit |
| 16 | 65536 | `NOTIFICATIONS` | telling the person something |
| 17 | 131072 | `NOTIFICATIONS_READ` | reading the notifications of every program |
| 18 | 262144 | `DISKS_WRITE` | formatting and dividing disks |
| 19 | 524288 | `FONTS_WRITE` | adding and removing fonts for everybody |

The host refuses unknown bits. None gives a program the bytes of a disk, control
over other processes or a role in the system.

Bit 8 (256) lends memory for machine code that the application makes while it
runs, such as compiled scripts. A page is writable or executable, never both.
Without it only the signed executable and signed native libraries run. Bit 9
(512) lets the application ask for connections; each still needs the person's
consent in the network panel. Without it the request is refused at once. The
installation question names both, and the list of installed applications shows
which of them can reach the internet.

Bit 15 (32768) goes with bit 9. The application may then ask for connections
without a limit of time or data, such as web sockets and large downloads. The
installation question and the list name it "Long connections to the internet".
Every such connection still needs consent for its site, see
[lasting connections](network-service-v1.md#lasting-connections).

Each component record stores its kind at offset 0 (u16), six zero bytes, the
absolute offset at 8 (u64), the length at 16 (u64), the SHA-256 at 24 and a
56-byte logical name at 56. The first entry is `executable`, kind 1.
Remaining names use the ID grammar and are strictly sorted and unique. Kind 2
contains an ordinary resource. Applications may include one icon. Kind 6 holds
the raw SVG data (1–65,536 bytes). Kind 3 holds the older `RGBA` representation
with 16-bit width and height in 1–256 and straight RGBA8 pixels.
The main executable uses little-endian ELF64 ET_EXEC x86-64. The process
loader validates segments, BSS and page permissions before execution. Kind 7
holds a separately loadable ELF64 ET_DYN library. The streaming verifier checks
its sole RX segment and dispatch entry and authenticates its full content. The
application opens an exact logical name through native-library protocol 14.
[Package-local libraries](native-runtime.md#package-local-native-libraries).

Compatibility has a 32-byte header: u16 record version, architecture, process
ABI major, minimum minor; u64 CPU mask; u16 count; 14 zero bytes. Each 16-byte
requirement has u32 ID, u16 major/minimum minor, u32 required flag (0/1), and four
zeros. Up to 32 entries, strictly sorted by nonzero ID, no duplicate IDs.
Majors must match and offered minors must be at least requested. Optional
incompatibility yields absence. Protocol IDs 1–6 designate process context,
window, selected files, appearance, metrics and package catalog. Their presence
in the registry does not advertise implementation. CPU bits 0–5 mean usable
SSE3/SSSE3/SSE4.1/SSE4.2/AVX/AVX2; AVX requires host state support.

Index payload: 128-byte repository ID, u64 sequence/issued-at/expires-at at
128/136/144, u32 entry count at 152, four zeros. Up to 1024 entries, max object
1 MiB. Each 896-byte entry is publisher fingerprint (32), package ID (128),
u64 release/size, SHA-256 package (32), u16 architecture/ABI major/minor,
two zeros, URL (296), display name (128), version label (64), and a description
in English (96) and in Polish (96, may be zeros). Entries strictly sort by
fingerprint then padded ID; one current release per identity. The package's
complete digest, size, publisher, ID, release, name, version and profile must
all match the chosen entry. An entry about a driver is longer, see
[driver packages](driver-packages-v1.md).

Policy records: `OSAPOL01`, u32 version 1/count, u64 current epoch, eight zeros
(32 bytes total), then up to 64 records of 64 bytes: public key (32), u8 domain
(1 application, 2 repository, 3 system), u8 revoked (0/1), six zeros, u64 minimum
epoch, sixteen zeros. No duplicates within a domain or weak keys. Policy has no
embedded private material. Its integrity/freshness is the trusted store's job.

System-release payload (A0, consumer implemented in A8): 128 bytes containing
u64 release, u32 handoff 7/base format 1, u64 nonzero service ABI, u64 kernel
size + SHA-256, u64 base size + SHA-256, 24 zeros. Each file is at most 256 MiB.
This commits the pair before boot; it is not a Secure Boot claim.

Base-container structural metadata is also frozen: a 32-byte header with
`OSABASE1`, u32 version 1/count (1–32), u64 exact total bytes, eight zeros;
then 64-byte service records sorted by strictly increasing role. Records carry
u32 role (1–32), four zeros, u64 offset/length, SHA-256 (32), u32 service protocol
major/minor. Component offsets are contiguous with eight-byte zero alignment,
each image at most 192 MiB, complete object at most 256 MiB. The signed release
authenticates the entire base container. Kernel service profile 1 assigns roles
1–10 to initd, logd, consoled, assistantd, policyd, serviced, inputd, compositord,
updated and modeld. The kernel must require this set and reject unsupported roles
or service majors; UEFI only validates the structural container and signed pair.
Recovery/installation are supplied by the basic services without depending on
the optional application catalog. `BaseMetadata` is the shared structural
parser; loading, complete-image/padding validation, handoff ownership, bank
transactions and physical installation remain A8/A7.

## Verification and evidence

`application::stream::Verifier` authenticates the envelope and bounded manifest
in its constructor. Feed only the remaining bytes, in order, with nonempty
chunks of at most 64 KiB, then consume it with `finish`. It checks the same
component hashes, zero padding, ELF target header and raw icon shape as
`Package::parse`, without allocating an entire package. A failed push is
terminal; truncated input cannot yield a digest. Policy must be checked again
at publication and launch. Segment/BSS/W^X validation remains the responsibility
of the common image loader; this verifier does not grant execution authority.

```text
cargo test --locked -p osaiku-package
python tools/test_package.py target/debug/examples/package-check -v
```

The frozen public vectors in `package/tests/vectors` use Python's Ed25519
implementation and independent Rust serialization/verification. Their complete
SHA-256 values are `5bc839a5403da64fef45bdb5f26925f050c7efa1ed09c3f7e92fa52bd0fea17b`
(application) and `a4bb395be74366778e226644ee33d35123ec30dc704759b703d528008142b2de`
(index). Tests also cover revocation, policy epochs, domain separation,
truncation, overflow, canonical metadata, source corruption, streaming failure,
freshness, equivocation, rollback and exact entry binding. They neither run UI
automation nor execute the test ELF header fixture. Real application builds are
separate evidence; package success alone does not prove runtime installation.

## Installed catalog observations (A5)

`osaiku_runtime::packages` provides read-only syscall 395. `STATUS` obtains the
current mount, catalog revision and policy epoch; `ITEM` reads one of at most
32 active entries against that exact snapshot. Restart enumeration on `STALE`.
`OUTCOME` looks up the durable operation ID for the calling process generation;
a reused PID does not inherit another caller's receipt. Requests are 80 bytes,
replies 288 bytes; `read_with` rejects malformed or uncorrelated replies.

The kernel lazily loads the existing authenticated store on its storage pump.
A missing or invalid policy/catalog is unavailable, never implicitly seeded
with a test key. Installation, trust decisions, launch, cancellation and private
data access are not operations in this observation protocol. The protected runtime UI and broker protocol below perform those operations.
Private data has a separate client described below. `OUTCOME` also recognizes `DATA_PURGED` (6), meaning a
separately approved data purge was committed; pinned running revisions can
delay physical reclamation.

## Initial thread stack

The optional integer `stack_bytes` in `[package]` sets the initial application
thread stack. For example, `stack_bytes = 262144` requests 256 KiB. Choose a
multiple of 4096 from 16384 through 1048576. Omitting the field preserves the
16 KiB default. Worker stacks, document handlers and driver packages retain
their own policies. The kernel charges the stack within `memory_bytes` along
with the image and other process allocations. Launch fails if the total exceeds
the admitted budget.

The packer adds mandatory PROCESS_CONTEXT 1.1 when missing. An existing
`{ id = 1, major = 1 }` entry needs `minor = 1` or later in major 1.
Install a compatible kernel before deploying v4 packages. The signed private
storage declaration is independent of the stack. Omitting it preserves the
4 MiB default even with a custom stack. An explicit zero requests zero bytes.

## Private application data (A5)

Each installed application has **4 MiB (4,194,304 bytes)** by default.
To request a different aggregate limit, set `private_data_bytes` in the
`[package]` table of the application TOML. For example, Nautilus requests
128 MiB with `private_data_bytes = 134217728`. The value is an integer from
0 to 268435456 bytes (256 MiB). Only applications can declare it. The packer
adds the mandatory PRIVATE_DATA protocol 7 version 1.1 if absent. An explicit
protocol entry must be mandatory and compatible with 1.1 or later in major 1.
Applications using larger files with the default quota should explicitly
require `{ id = 7, major = 1, minor = 1 }` under `compatibility.protocols`.

Instances share the publisher and application ID's private directory, up to 64
names and 4 MiB per file. The signed limit counts file contents across the
directory, separately from RAM and I/O budgets. Installation checks the
reservation against the installed package store's 8 GiB budget. No empty
disk space is written up front. Each running version keeps its signed write
limit. Reducing the limit preserves files and allows them to be truncated.
The highest reservation remains charged until data purge and collection of
any pinned versions. A zero-byte budget allows no new payload bytes.

`osaiku_runtime::private_data` uses syscall 396 and `exchange` on the native
target (`exchange_with` for transports/tests). Version 1.0 supports `READ` of
up to 4096 bytes at an offset and atomic `REPLACE` of up to 4096 bytes,
including an empty file. Names contain 1–63 ASCII letters, digits, dots,
underscores or hyphens. The kernel rejects `.`, `..`, paths, drive names and
nonzero padding. Initialize records with `EMPTY`. Request and reply records
remain exactly 4200 and 4128 bytes respectively.

With protocol 1.1 use `private_data::replace_with(sequence, name, bytes,
private_data::exchange)`. Serialize replacements per instance and use a new
nonzero sequence for each file. For larger writes `STAGE` sends consecutive
4096-byte blocks starting at zero. `PUBLISH` supplies the last 1–4096 bytes
and atomically replaces the file. The lease, name, sequence and offsets must
match throughout. `DISCARD`, a new initial block or lease retirement releases
an unfinished write. After 30 seconds without an accepted block, the kernel
can reclaim an unfinished write. A late continuation returns `STALE`. Restart
the replacement at offset zero with a fresh sequence. Each live lease has
space for its first block within the staging budget. Additional blocks use
shared capacity and may return `BUSY`. A partial replacement is never readable.

The request names neither a publisher nor a realm, endpoint or launch Context.
The kernel resolves the actual calling process, its current policy authority
and its exact held package lease. Boot applications and processes without a
resident package lease cannot use this interface. Copying a Context cannot
transfer data access. The dispatcher runs on the storage pump with owned
request bytes, rechecks policy before access, and clears every payload byte on
failure. `BUSY` is retryable; client helpers validate sequence, lengths and
unused bytes before exposing results. Any other use of the storage can cause it,
at every block of a large file. Pass `private_data::exchange_patiently` instead
of `exchange` to repeat a busy request with growing pauses for up to two
seconds. It blocks the calling thread, so make these calls from a worker, and from
one alone: a program may have only one of them under way.

READ of a file that does not exist answers `UNAVAILABLE`, as at every first start.
READ at or behind the end of a file answers `OK` with length 0. A write beyond the
declared limit and a 65th name answer `BUSY` for good. No operation deletes a file;
an empty replacement gives its space back and keeps its name.

An old running revision retains its data after an update or uninstall. A
separate purge stops future installations from inheriting that realm, while
running consumers keep their pinned realm until retirement. A durable policy
revocation still denies further access immediately. This client does not
authorize installation, purge, selected-file access or publisher trust.

## Runtime local installation and protected consent (A5)

On a mounted authenticated OSAIFS volume, use Package Manager → **Zainstaluj
z pliku** to select a publisher's raw 32-byte Ed25519 **public** key with the
`.osakey` extension. File Manager is independent of package installation. Compare
both halves of the SHA-256 fingerprint in the protected system panel before
choosing **Zaufaj temu kluczowi**. This authorizes the Application domain only.
It explicitly provisions the first policy or adds a key at the next policy
epoch; existing domain records and revocation tombstones remain. Opening a key
alone writes nothing. The package's signature does not contain a trusted key,
and the host tool's trust decision does not approve runtime installation.

Use the same Package Manager source browser to select `.osapp` from native
disk or a selected USB FAT directory. The kernel
revalidates the exact row/object/version or attachment/directory entry, streams
and verifies the complete package, then shows publisher, both digest halves,
release, requested rights, policy/catalog/operation generations, package size
and store quota. Confirm installation/update or explicitly choose rollback.
An incompatible package is refused. The transaction rereads and verifies the
source; replacement, disconnection, changed policy and stale catalog consent
cannot publish a different package. No scripts execute and installation never
automatically starts the program. **Uruchom** is a separate protected decision.

Package Manager opens with a paged list of native installations, retained data
and applications bundled in the signed system release. Each row offers
**Szczegóły**, **Uruchom** and **Zainstaluj**; unavailable actions are disabled.
Details retains the running-instance count, required-component status and
management actions, with **Wróć do listy** returning to the same page. Bundled
applications can be installed permanently on the native disk through the same
verified store transaction. A missing publisher trust decision is presented
separately before install consent; the OS signing key is never silently trusted. Uninstall preserves data; selecting retained data exposes a separate
purge confirmation. Refresh reconciles pending durable receipts and performs
bounded collection; live and required revisions remain protected. An uncertain
commit is reported as an error and is never blindly retried. Recovery from a
torn filesystem root still depends on A8 recovery work.

`osaiku_runtime::package_service` (syscall 397) is restricted to the actual
`serviced`/`initd` endpoints. Request/Reply sizes are 32/64 bytes. `POLL`,
`EXECUTE`, `STATUS` and `CANCEL` carry only a sequence and opaque kernel token,
never consent, a key, a path or permissions. Phases are 0 idle, 1 offered,
2 executing, 3 committed/completed, 4 cancelled, 5 failed. Replies correlate
sequence/token and bounded progress; `serviced` redeems storage jobs and only
`initd` redeems a launch. Both poll between normal service transactions.
One kernel-owned job retains approval and outcome across a service restart;
repeated EXECUTE cannot repeat an admitted or completed operation. On reboot,
the authenticated Store reconciles Pending receipts as Interrupted, without
replaying installation. Pins and private data belong to the kernel resident
owner until exact process retirement.

## Protected file picker (A5)

Window protocol 1.1 also provides `window_buffer::PrivateBytes` for
process-owned writable, non-executable memory. Creation is fallible and
charged to the package memory budget. Dropping the owner releases its pages.
Only the creating process can access a private mapping.

The picker is the only way to a person's files. An application never lists, names
or opens a file by itself, whether it opens, imports, installs or saves; it asks,
and the person points at the file in Files. Do not build another way: the kernel
refuses the file interfaces of Files to every other program, and in OSAIKU's own
repository `tools/ci/file-access.py` stops a program or kernel code that goes
round the picker. System managers ask in the same way, but get no scope: the
system reads and checks the package that was chosen.

`osaiku_runtime::picker`, syscall 398, implements compatibility protocol
`SELECTED_FILES` (3). Version 1.1 adds SIZE (11). A read scope can query the
selected revision's length before allocating. The successful reply carries
eight little-endian bytes. Each subsequent READ checks that revision. Version
1.2 adds BESIDE (12), described below. Version 1.3 adds END (13), a staged
replacement whose length is not known at the start, and the status NO_SPACE.
OPEN names the caller's exact live window,
incarnation and requested selected-file READ/WRITE rights. Use a new nonzero
sequence for each new chooser; repeating the same OPEN returns the same token.
STATUS polls that token, and it has to be polled: nothing wakes the window after the
choice. All these calls may come from any thread. The request opens a Files window with a bar that names
the application and holds the chosen file, **Open** (or a file name and **Save**)
and **Cancel**. Opening a file there grants the scope at once, closes that window
and returns to the application. Closing the window is a cancel: STATUS then
answers 2. A Files window that was open before can take the request from its side
panel instead, and stays open. An OPEN request, manifest right or visible file
row alone grants no access.

The token binds actual endpoint, launch context/policy, window incarnation and
exact native object/version or USB attachment/entry. READ returns up to 4096
bytes at an offset. REPLACE atomically replaces a native file with 0–4096 bytes
and advances only that scope's expected version. USB scopes are read-only: a request
for READ and WRITE gets a scope that only reads, and one for WRITE alone is refused.
A larger file goes in parts, see below.
CANCEL releases a pending request or scope.
Closing the window, process reuse, changed authority/policy and detached media
invalidate access. There are at most 64 scopes and one pending chooser.
Request/Reply sizes are 4168/4136 bytes; initialize with EMPTY. Failed replies
contain no file data. Their status numbers are those of `packages::status`, with
NO_SPACE (7) added: BUSY (1) while the person chooses or the store is in use, STALE
(2) after a cancel or when the file is another one now, DENIED (3) without the
permission or for writing to a file that can only be read, UNAVAILABLE (4), FAILED (5).
A request that got BUSY can be repeated as it is, also a WRITE. For a file on a stick or
on another disk the last WRITE, or END, is answered with BUSY until the system has read
the file back: repeat it until another answer comes. Ordinary apps never pass raw paths, object IDs or another
process's Context to this protocol.

CREATE (6) uses the same window binding and requires exactly WRITE. Its payload
is one UTF-8 filename of 1–64 bytes, without path separators, controls, `:`,
`.`/`..`, or a trailing space/dot. In Files the person goes to the destination
folder, may change the name in the bar, and chooses **Save**. An existing file is
replaced only after a confirmation; the scope is then a WRITE scope on that file.
The scope binds that folder's mount/object/version and the exact filename.
Without that confirmation REPLACE publishes the complete new file only while the
name is still free: a file that has appeared there meanwhile is not overwritten, and
nobody ever sees an empty one. Success turns this scope into an ordinary WRITE scope of
the file, so the next save needs no new choice. A scope of CREATE never reads.
After a refusal keep the document and let the person decide again.

A file above 4096 bytes is a staged replacement. BEGIN_REPLACE (8) names the
whole length in `offset`, up to `MAX_REPLACE` (64 GiB), or zero when nobody knows
it yet. WRITE (9) adds up to 4096 bytes at `offset`, the bytes written so far.
The part which completes a declared length publishes the file. Without a declared
length END (13) does, with the bytes written in `offset`. Until then the old file
stays, or no file at all, and nothing is visible under the name. CANCEL, the end
of the process and a power cut give the space back. When the volume is full a
part is answered with NO_SPACE (7): the replacement is over. The system keeps two
staged replacements of different applications and answers BUSY to a third.

BESIDE (12) lets a viewer browse other pictures in the selected file's folder.
The package must declare both `SELECTED_FILE_READ` (bit 0) and
`FOLDER_PICTURES_READ` (bit 7). The token must grant READ access to the
selected file. The offset selects the direction using `picker::beside::HERE`
(0), `NEXT` (1) or `PREVIOUS` (2). The successful reply carries the picture's
number, from one, and how many pictures the folder has, as two little-endian
u64. After NEXT and PREVIOUS its token is a new scope for that neighbour; where
the folder ends it is the same token. A new scope only reads, whatever the first
one allows, and stays bound to the same folder, volume and window. A neighbour is
a file whose name `picker::picture` accepts; no other name, no subfolder and no
list of the folder is given out. The selected file itself always counts. It
answers 2 when that file is no longer in the folder. Each new scope is one of the
64: release the old one with CANCEL.

## Keyboard layouts

`osaiku_runtime::keyboard` lists the layouts of the computer and names the one in
use; that needs no permission. `KEYBOARD_LAYOUT_WRITE` (bit 10) lets a package
`choose` one for the person whose session is open, and in the session of an
administrator `install` a layout file for everybody or `remove` an installed one.
The system checks the file and saves it; ask for the `outcome`. The format is in
`sdk/runtime/src/keyboard.rs`.

## Fonts

The windows are drawn with the font of the system. For a document a program can use
the other fonts of the computer, which an administrator adds in the settings of the
system; it needs no permission. Keep an `osaiku_runtime::fonts::Catalogue`, call its
`refresh` when a list of fonts opens, and show `entries`: a family, a style, a weight.
`fonts::load` reads the file of an entry into memory of the program, on a worker,
because it waits for the disk. A file has at most 32 MiB, and it counts towards
`memory_bytes`. The crate `osaiku-font` reads it and draws its letters:

```rust
let file = fonts::load(entry)?;
let font = osaiku_font::Font::parse(file.bytes()).ok_or(NotAFont)?;
```

Save the family and the style in a document, never the `id`. A computer may not have
the font, or its administrator may remove it: draw the document with another one and
keep the name. A program that has read a font keeps it until it ends.

`FONTS_WRITE` (bit 19) lets a package `add` and `remove` fonts for everybody, in the
session of an administrator only. The system checks who asks, the size and the first
bytes. Whether the rest can be read is for the package to find out with `osaiku-font`
before it adds the file.

## Mouse pointer

The system draws the pointer and knows where windows and text fields are.
`osaiku_runtime::pointer::show` says what it looks like over one picture of the
application, a `ui-icon` with an action: `Hand` over a link, `Move` while something
is pulled, `Cross` for an exact place. The system itself shows `Drag` while a file is
dragged over a place that takes it. Call `show` only when the answer changes. It needs
no permission, because it counts only over that picture and in the window that has the
focus. While a button that was pressed on the picture is down, the shape stays.

`chosen` names the set of pointers that the person has and its size. `choose` changes
both at once and for later sessions; that needs `DESKTOP_APPEARANCE_WRITE` (bit 2).
Every set has every shape in 24, 32, 40, 48 and 64 pixels. `Size::Automatic` follows
the height of the screen, 24 pixels up to 1399 rows, and `Size::drawn` says which
size that is.

## Size of the text

`osaiku_runtime::text_size::levels` tells which of the four sizes of text the person
has chosen, which one the desktop shows and which is the largest it has room for.
`choose` changes it at once and for later sessions; that needs
`DESKTOP_APPEARANCE_WRITE` (bit 2). Windows, the taskbar, the start menu and the
questions of the system all follow. A window grows with its text, at most to the whole
desktop. The hosted loop reads the size before every frame and tells it to
`text_size_changed`; only a program with a loop of its own calls `refresh`.

## Size of the desktop

The desktop can be smaller than the screen. The system then draws all of it in the
smaller size and enlarges the finished picture, so windows and text look larger.
Every place and size that an application sees counts pixels of the desktop, and an
application needs no change for it: an open window that gets another size is told
in the same way as after a person resized it.

`osaiku_runtime::desktop_size` names the size of the `desktop` and of the `screen`;
that needs no permission. `Sizes::of` lists the sizes that a screen has. `choose`
takes one of them, at once and for later sessions of the same person, and needs
`DESKTOP_APPEARANCE_WRITE` (bit 2). `NOT_SUPPORTED` means that the driver of the
graphics card is from before it could enlarge the desktop.

## Programs for files

`osaiku_runtime::opens` lists the kinds of files that the installed applications
open, the applications for each kind and the choices of the person whose session is
open. `choose` changes a choice, or lets the system ask again. All of it needs
`FILE_PROGRAMS_WRITE` (bit 12), because the list names what is installed. It opens
no file and starts no application. `BUSY` means that the system is still reading the
list: ask again later.

## Accounts

`osaiku_runtime::accounts` lists the people who may use the computer and asks for
changes: a new account, a new name, another role, disabling, enabling, deletion.
It needs `ACCOUNTS_WRITE` (bit 11) and the session of an administrator; every
other caller gets PERMISSION_DENIED. An application only asks, one request at a
time, and then polls the `outcome`. The reply belongs to the requesting process
generation. A caller without a matching request receives `NotPossible`. While
the session is locked the reply waits until the administrator returns.
The built-in `dev.osaiku.accounts` identity is reserved for the signed boot bank.
The system shows its own page before it gives
or takes anything; only a new name is saved without a question. `Add` and
`HandOver` lock the computer for the person who draws the signature, so expect
the answer after an unlock. Names consist of letters, digits, spaces and ASCII
punctuation, at most 48 bytes. No signature, no recovery code and nobody's
documents reach an application.

## Questions of an agent

A window can answer questions about its data with text. An agent then knows every
part of a schematic or every row of a list, and never has to read a picture. The
package needs `AGENT_ANSWERS` (bit 13), which the person sees at the installation,
and the application implements one method:

```rust
fn answer(&mut self, question: &str, page: &mut questions::Page<'_>) -> u64 {
    // Write the whole answer each time. `Page` keeps the part that was asked for.
    query::answer(&self.data, question, page);
    self.data.revision
}
```

A question is one line of at most 512 bytes: a command of the application and its
words. Two commands mean the same in every window. `help` lists the commands.
`about SENTENCE` gives the facts that belong to what a person wrote, in short. The
names, the rest of the commands and the form of the answers are the application's.
Prefer lines with tabs between the fields, exact names from the data, and a clear
sentence where there is nothing to show.

An answer has any length and travels in pages of 4096 bytes, each asked for again
with a larger offset. The number that the method returns must change with the data:
pages with different numbers do not fit together. Answer from memory, within a
second; after five the question is given up. An answer changes nothing in the
window, and it must not contain what the person would not expect an agent to read.

## Partitions of disks

`osaiku_runtime::partitions` lists the disks, reads how one is divided and asks for a
change: an empty table, a new partition, a new volume in its place, another size, a removal.
All calls require the approved `DISKS_WRITE` permission (bit 18). A signed-in local
user can inspect layouts. Older kernels may require an administrator even for that.
The kernel checks the active administrator session separately for each change and
for cancellation. A denied change returns `PERMISSION_DENIED` and the system
reports it independently of the client. A successful read never grants a write.

```rust
use osaiku_runtime::partitions::{self, Message, Request};
let look = Message::new(disk, 0, Request::Look).unwrap();
partitions::ask(&look)?;
// Poll `outcome` until it is `Done`, then `read` the `Layout`.
let change = Message::new(disk, layout.revision(), Request::Remove { start }).unwrap();
partitions::ask(&change)?;
```

One request exists at a time. `Look` asks nobody. Everything else opens a page of the
system that names the disk and what is going to be lost, and only the administrator's yes
there starts the work, so do not add a confirmation of your own. A request belongs to the
`revision` of the layout it was made from; `Changed` means that the disk is different now
and has to be read again. After the yes the change goes on when the application closes.
`cancel` ends making a partition smaller, with its old size and every file whole; nothing
else can be stopped once it has begun.

Offer only what the layout allows. A disk with `changeable` false is read-only.
`Whole`, `Add` and `Format` take `fs: FileSystem::Fat32` or `fs: FileSystem::Ntfs`.
NTFS uses distinct wire operations (8, 9 and 10), so an older system cannot
silently format it as FAT32. A quick format replaces metadata and may leave
recoverable data. Both formats use a short ASCII name up to 11 bytes.
OSAIKU can read NTFS. Writing files and resizing are available for FAT32 only.
Choose a size from `least` to `most` so the new end falls on a whole MiB.
The content of a disk never reaches an application.

## Notifications

An application can tell the person something while they look at something else: work that
has finished, a message that has arrived. The package needs `NOTIFICATIONS` (bit 16), which
the person sees at the installation.

```rust
use osaiku_runtime::notifications;
notifications::post("The video is ready", "holiday.mp4", false);
```

The title has at most 48 bytes and the second line 96; a longer one ends in dots. The last
argument asks for a sound. Use it only for what cannot wait. The system adds the name and
the time, shows a card for a few seconds and keeps the notification in the panel at the
right edge until the person deletes it or logs out. Its button opens your application, so
show there what the notification is about. The panel keeps the last five of an application
and 25 of all.

The person can switch the notifications of each application off in the Package Manager.
`post` then succeeds with `false`, and there is no other sign of it. Do not repeat the text
in a window of your own, and post nothing about what the person is already looking at.

`NOTIFICATIONS_READ` (bit 17) gives the text of every application's notifications and is for
a program that shows them all.

Only the Assistant can ask, and only a window that the person has shared: with the
agent of Remote work, or with the conversation of the Assistant by a press on
**Talk about this window**. The system checks the permission, the share and the
window for each question, and refuses all of them while the login page covers the
desktop. `osaiku_runtime::questions` has the records and the native calls. A
conversation ends by itself after 15 minutes without a question.

### Text that the person has approved

A window can also take text from the Assistant. The person sees the text and the
name of the window, and presses a button for each change. The package needs
`AGENT_CHANGES` (bit 14) besides `AGENT_ANSWERS`, and one more method:

```rust
fn change(&mut self, act: questions::Act<'_>, revision: u64) -> questions::Outcome {
    match act {
        // `revision` is the number that `answer` gave before the person was asked.
        Act::Insert(_) if revision != self.data.revision => Outcome::Outdated,
        Act::Insert(text) => self.data.insert(text),
        Act::Undo => self.data.undo_inserted(),
    }
}
```

Insert behind the cursor and replace nothing, as one step of the application's own
undo. Take text back only while nothing else has changed. Everything but `Done`
means that the data are as before. The text has at most 8192 bytes, with no control
characters but line ends and tabs. The system delivers a change once. An answer that
comes later than five seconds is shown to the person as unknown.

## Files opened from outside

`picker::OpenScope` is a 40-byte authenticated host message for the exact file
opened in Files or on the desktop. The scope permits reading. It also permits editing
when the recipient has selected-file WRITE permission and the volume can be written:
the one of the system, a stick with FAT32, or a FAT32 volume of another disk where the
person allows it.

The system starts the application like the Start menu does, waits for its window
and then delivers the scope. An application with one instance that runs already
gets the file in the open window. It may refuse, for example because of unsaved
work: answer with `reply(false)`. The system then tells the person that the
application cannot take the file now, and the application goes on undisturbed.

Accept it only through `hosted::host_message`,
for the exact window/incarnation and a fresh sequence, while the document can
safely accept replacement. Return its correlated 24-byte acknowledgement. The
kernel checks the scope and its rights on each read or replacement. An editor
can retain the token with the open document for version-checked saves. Release
it with CANCEL when the document closes or moves to another file. A viewer can
release it immediately after reading.

## Protected browser client and metadata

File Manager owns its view templates, labels, menu interpretation, double-click
state and navigation. `file_manager`, `file_browser`, `file_export`,
`directory_summary`, `threads` and the native `desktop` client live in the SDK.
These definitions do not grant the protected File Manager profile to an ordinary
signed package. The OS retains storage queues, object/version validation, copy
transactions, durability, picker consent and protected recovery/update profiles.

Each browser publication includes a `file_broker::Map` of element IDs to typed
operations and object versions. This map declares possible operations; it is not
authority. The OS validates it against the submitted inventory, then issues a
two-second, single-use `Receipt` only for actual input on that presented window.
TAKE/EXECUTE bind caller, window, incarnation, presentation revision/epoch,
token, operation and object/version. Stale or replayed commands fail. Pointer
gesture discontinuity is reported as an epoch; the app decides click behavior.
No menu label or private OS template is part of this authorization protocol.
EXECUTE returns LOCAL (0) for an app-owned state transition and HANDLED (1)
when server work has completed or been queued. Do not repeat HANDLED operations
locally; in particular, USB directory IDs must not become native-disk requests.
The OS verifier's `--example file-manager --files-menu-probe` rebuilds a changed
menu outside the OS checkout using the SDK alone.

`window_status` and `status_client` provide the bounded metadata exchange used
by the Assistant: exact presentation identity, text length and save state only.
Register the bounded handler, publish after submission, and invalidate it on
model changes until the next submission. Never send document text or a content
hash in this response. Physical input and the OS grant select the target;
registration alone does not authorize queries. Applications using a custom
desktop loop must explicitly answer shutdown preparation after checking their
pending work; generic IPC/yield wrappers never silently acknowledge readiness.

Repository browsing and HTTPS download remain explicitly dependent on Stage 33
network transport, trusted time and certificate/DNS destination policy (A5-N).
They are not provided by a parser or this local disk/USB workflow. Physical
startup/latency/RAM qualification remains a separate acceptance requirement.

## Catalog launcher and independent applications (A6)

Open **Files → Applications**, select the catalog item with Previous/Next and
choose **Launch**. The protected snapshot binds the exact catalog revision,
policy epoch, mount, item digest, publisher, permissions and view generation.
Stale clicks are refused. Installing and launching are separate actions.
`initd` alone redeems the launch token, then authorizes and creates the exact
endpoint's window through the compositor. Opening/presentation failure is
reported in the panel; unrelated application windows are preserved. The broker
retains a successful process result until initd acknowledges `OPENED` or
`OPEN_FAILED`. A restarted initd preserves an already created window.

The launcher shows the signed display name and shares the package artwork with
the rest of the desktop. Legacy RGBA components use a bounded thumbnail.
Catalog mutation notifications coalesce refreshes of a visible panel. A hidden
panel does not poll the catalog. Painting reads ready pixels in memory.

Themes' **Choose image** asks for a read-only selected-file scope. In the Files
window that opens, go to the image and open it there. Themes reads only that scope in
4 KiB chunks. Its two wire payload buffers live in a retained workspace through
`picker::exchange_into`, away from the decoder’s 16 KiB thread stack. Cancel/reselection/window close release scopes. Changing desktop
appearance still requires the independently approved appearance permission.
The wallpaper is system appearance state; it is not a private application file.

The OS build verifier exports Themes and the public SDK, which has the `image`
library, into a temporary workspace. The scripts below `tools/ci` are part of the OS
repository, not of this SDK. `tools/ci/test-sdk-native.py --example themes`
and `--example window-hello` preserve source/ELF hashes and validate mappings.
`tools/ci/test-installed-sdk-apps.py --output target/application-installation/a6-installed`
builds both, creates **test-only** signed fixtures and exercises actual OSAIFS
installation, image authentication and the shared loader's page recipes. The
fixture uses a public test seed; it is not a production publisher or a physical
execution qualification. Use your own publisher key for actual installation.


## System monitor client

The migrated OSAIKU System Manager builds with the public SDK only and requests
`SYSTEM_METRICS_READ` (8). Use `metrics::read(None)` for the current bounded
sample and `metrics::read(Some((page, sample)))` for a page of that exact sample.
`metrics::select(0, 0)` selects the overview; `(0, 1)` selects processors.
`select(1, 1)` and `select(1, u64::MAX)` move the provider page forward/back.
Other selections fail before crossing the syscall boundary. These operations
never grant process control or make all of the application's UI text public.

The application owns measurement history, row identities, scrolling and labels;
`hosted::run` owns the common session/presentation transport. Its manifest lives
at `apps/system_manager/package.toml` in OSAIKU. The OS verification command is
`tools/ci/test-sdk-native.py --example system-manager --output OUTPUT`;
`test-installed-sdk-apps.py --a7` also admits its real ELF through the signed
package store and production loader's page validation. These host checks do
not qualify CPU execution, fresh installation, or physical hardware acceptance.


## Revision-7 system distribution

The OS release builder emits `OSAIKERN.ELF`, `OSAIBASE.PKG`, `RELEASE.SIG`
and `APPS.PKG` beside `BOOTX64.EFI`. `OSASYS01` authenticates the exact kernel
and base pair, handoff revision 7 and service ABI 1. `OSABASE1` contains a fixed
recovery profile and role 32 catalog metadata; only the kernel interprets roles.
`OSACAT01` carries bounded ordinary package metadata and hashes. The executable
bodies remain in `APPS.PKG` on USB or the selected installed bank and are verified
again when launched. A package name cannot grant a protected service role.

The installer and system updater publish the complete catalog with the bank.
Both retained banks keep their own application versions. These distribution
versions are pinned to the system release; the ordinary mutable application
catalog remains independent. Launch contexts use `BANK_PACKAGE` for a pinned
release version and `PACKAGE` for a mutable installation, both ordinary identities.
User package policy changes revoke mutable installations, not the authenticated
recovery distribution. Pinned versions appear as installation sources in the independent Package
Manager. Start lists only native installed applications; ordinary installations
retain the update, rollback and uninstall flow. Live USB does not require NVMe or a mutable
application store to reach the installer and recovery tools.

Validate an assembled release without firmware using:

```text
cargo run --manifest-path sdk/Cargo.toml -p osaiku-package --example system-release-check -- target/esp/EFI/BOOT target/system-release-public.bin
```

The signing seed stays outside the checkout. This is software release
verification against a compiled public key, not a claim of hardware Secure Boot.
Old bank manifests and revision-6 handoffs are unsupported; use a fresh install.


The shell carries the verified manifest display name and icon resource name with
the dynamic application identity into window decorations. A matching original
shell SVG image set retains its theme selection; these presentation names never
grant a service role or replace the issued application ID. Start catalog rows are
created by installation and removed by uninstall, independently of the recovery
release's package catalog.
