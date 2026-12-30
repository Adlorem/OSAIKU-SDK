# Run your application in OSAIKU

The [launcher](../tools/qemu-lab.py) needs an installed **test image** from the
OSAIKU maintainer, its expected SHA-256 digest and, optionally, your signed
application and its **public** key. The image is distributed separately from
the SDK. It contains a disposable account with a public login pattern. Keep
real documents and credentials out of this guest.

## Start a session

Use Linux with Python 3.11+, QEMU x86-64 with TCG and Intel IOMMU support,
a matched 4 MiB OVMF CODE and VARS pair without Secure Boot and mtools
(`mformat`, `mcopy`). The guest uses 2 GiB RAM and one virtual processor.
The temporary directory must support sparse files, Unix sockets and a logical
20 GiB disk. Choose a directory on disk via `TMPDIR` on hosts with a small
memory-backed /tmp. QEMU reads the temporary files, never a physical drive.

Build [Orbit Studio](../examples/orbit/README.md) or your own application and
[sign the package](application-packages.md#tools). Use your own trusted copy
of the image digest. The launcher checks the digest before decompressing.
From the SDK directory run the following command, substituting your paths.

```sh
python3 tools/qemu-lab.py --image /images/osaiku-lab.raw.gz --sha256 "$EXPECTED" \
  --app /packages/orbit.osapp --public-key /packages/author.osakey \
  --output /tmp/orbit-run
```

Omit both package options for an empty session. The output directory must be
new. Supply `--code` and `--vars` if the defaults under /usr/share/OVMF differ.
The VM has a writable disposable NVMe, a private firmware variable store, USB
keyboard and mouse, and no network adapter. A new run starts from the original
system. Only the serial log and requested screenshots survive the session.

## Install inside the guest

1. On the supplied test image choose **test**. Read the arrows across the
   first row from left to right, then the rightmost arrows in rows two and
   three. Type the six directions shown in those positions. They change on
   each login. The pattern is for this disposable account only.
2. Open Start → Package Manager (Menedżer pakietów) → Install from file
   (Zainstaluj z pliku). Allow a moment for the USB drive to appear.
3. On USB select `PUBLISHER.OSAKEY`. Compare both lines of the fingerprint
   with the SHA-256 of your public key and approve it only if they match.
4. Repeat Install from file for `PROGRAM.APP`. Confirm the identity and
   requested permissions, install and choose Open. A successful boot alone
   cannot show whether a package installs or runs.
5. Exercise the application. Close and reopen it inside this session to check
   persistence. Closing the VM discards the entire test disk.

The launcher copies just those two files to a read-only FAT32 image. Never
pass a private key or rename it to a public extension. No signing material is
needed at runtime. The guest checks signatures and asks for consent normally.

## Headless sessions for agents

Add `--headless` to capture `boot.png` after the installed-boot markers and
read commands from stdin. With stdin at EOF this is a boot check. For an
interactive client, keep the pipe open, send one JSON object per line, flush,
and wait for `ok` after each command. A frame also prints its path. Examples
of the individual operations follow.

```jsonl
{"frame":"first"}
{"keys":"tab"}
{"wait":1}
{"move":[20,50]}
{"click":"left"}
{"frame":"second"}
```

Keys are QEMU qcodes separated by spaces. Movement is relative. Click accepts
left or right. Use fresh frame names with letters, digits, underscores or
hyphens. Wait takes 0 to 120 seconds. Closing stdin ends the guest and writes
`serial.log`. No remote control port is exposed. To avoid false positives,
check the frame, application status and log after each important operation.

### Windows with Docker Desktop

Use [qemu-lab.ps1](../tools/qemu-lab.ps1) with a locally available Linux
container containing the tools above on PATH and the default firmware files.
The script does not pull an image. Set `$Container` to that local image tag.

```powershell
.\tools\qemu-lab.ps1 -Container $Container -Image .\osaiku-lab.raw.gz -Sha256 $Expected -App .\orbit.osapp -PublicKey .\author.osakey -Output .\run -Interactive
```

Without `-Interactive` it exits after the boot check. Look in
`run/session` for screenshots and the log. All inputs are read-only binds.
Only a fresh output directory is writable by the container.
