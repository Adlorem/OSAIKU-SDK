#!/usr/bin/env python3
"""Boot a disposable installed OSAIKU with one optional application on USB.

Requires Linux, Python 3.11+, QEMU, OVMF and (for USB) mtools. No kernel tree,
network, signing seed, physical media, root privileges or persistent VM state.
"""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time

MIB = 1 << 20
DISK_BYTES = 20 * 1024 * MIB


def restore(image, digest, disk, size=DISK_BYTES):
    """Bound decompression and keep zero-filled parts sparse."""
    with image.open('rb') as src:
        if hashlib.file_digest(src, 'sha256').hexdigest() != digest.lower():
            raise ValueError('image checksum differs from the expected SHA-256')
        src.seek(0)
        with gzip.GzipFile(fileobj=src) as data, disk.open('xb') as dest:
            zeros = bytes(MIB)
            for _ in range(size // MIB):
                part = data.read(MIB)
                if len(part) != MIB:
                    raise ValueError('short disk')
                if part == zeros:
                    dest.seek(MIB, 1)
                else:
                    dest.write(part)
            if data.read(1):
                raise ValueError('oversized disk')
            dest.truncate(size)


def finish_fat(path):
    """mformat can leave the backup FSInfo sector blank. Finish our new image."""
    with path.open('r+b') as f:
        boot = f.read(512)
        def word(offset):
            return int.from_bytes(boot[offset:offset+2], 'little')
        info, backup = word(48), word(50)
        if (word(11) != 512 or boot[82:90] != b'FAT32   ' or
                not 0 < info < backup or backup + info >= word(14)):
            raise ValueError('unexpected FAT32 layout on temporary media')
        f.seek(backup * 512)
        if f.read(512) != boot:
            raise ValueError('inconsistent FAT32 boot sector')
        f.seek(info * 512)
        source = f.read(512)
        if (source[:4] != b'RRaA' or source[484:488] != b'rrAa' or
                source[508:] != b'\0\0\x55\xaa'):
            raise ValueError('invalid FSInfo on temporary media')
        f.seek((backup + info) * 512)
        f.write(source)


def usb_image(app, public, path):
    if not app.is_file() or app.suffix.lower() not in ('.app', '.osapp'):
        raise ValueError('supply a signed .app or .osapp package')
    if not public.is_file() or public.suffix.lower() != '.osakey' or public.stat().st_size != 32:
        raise ValueError('only a 32-byte public .osakey file belongs on USB')
    if not 0 < app.stat().st_size <= 256 * MIB:
        raise ValueError('application exceeds the lab USB limit')
    print('Application publisher SHA-256', hashlib.sha256(public.read_bytes()).hexdigest(), flush=True)
    with path.open('xb') as f:
        f.truncate(512 * MIB)
    subprocess.run(['mformat', '-i', path, '-F', '::'], check=True)
    for source, name in [(public, 'PUBLISHER.OSAKEY'), (app, 'PROGRAM.APP')]:
        subprocess.run(['mcopy', '-i', path, source.resolve(), '::/' + name], check=True)
    finish_fat(path)


def machine(has_app, headless):
    # All device paths are fixed names relative to a private, fresh directory.
    args = ['qemu-system-x86_64', '-machine', 'q35,smm=on', '-accel', 'tcg',
            '-cpu', 'qemu64,+rdrand', '-m', '2048', '-smp', '1',
            '-global', 'ICH9-LPC.disable_s3=1', '-nic', 'none', '-monitor', 'none',
            '-no-reboot', '-serial', 'file:serial.log',
            '-drive', 'if=pflash,format=raw,readonly=on,file=code.fd',
            '-drive', 'if=pflash,format=raw,file=vars.fd',
            '-device', 'intel-iommu,intremap=on,caching-mode=on,snoop-control=on',
            '-device', 'qemu-xhci,id=xhci', '-device', 'usb-kbd,bus=xhci.0',
            '-device', 'usb-mouse,bus=xhci.0']
    if has_app:
        args += ['-drive', 'if=none,format=raw,id=stick,file=usb.raw,readonly=on',
                 '-device', 'usb-storage,drive=stick,bus=xhci.0']
    args += ['-drive', 'if=none,format=raw,id=disk,file=nvme.raw',
             '-device', 'nvme,drive=disk,serial=OSAIKU-IOMMU,bootindex=1']
    if headless:
        args += ['-display', 'none', '-qmp', 'unix:monitor.sock,server=on,wait=off']
    return args


def connect(work, process):
    for _ in range(120):
        if process.poll() is not None:
            raise RuntimeError('QEMU stopped during startup')
        try:
            sock = socket.socket(socket.AF_UNIX)
            sock.settimeout(15)
            sock.connect(str(work / 'monitor.sock'))
            return sock
        except (FileNotFoundError, ConnectionRefusedError):
            sock.close()
            time.sleep(.1)
    raise TimeoutError('no QMP socket')


def control(sock, process, work, output, commands):
    stream = sock.makefile('rw', encoding='utf-8')
    if 'QMP' not in json.loads(stream.readline()):
        raise RuntimeError('missing QMP greeting')

    def rpc(op, **args):
        stream.write(json.dumps(dict(execute=op, arguments=args)) + '\n')
        stream.flush()
        while True:
            result = json.loads(stream.readline())
            if 'error' in result:
                raise RuntimeError(result['error'])
            if 'return' in result:
                return

    def frame(name):
        if not re.fullmatch('[a-zA-Z0-9_-]{1,48}', name):
            raise ValueError('invalid frame name')
        dest = output / (name + '.png')
        rpc('screendump', filename='frame.png', format='png')
        with (work / 'frame.png').open('rb') as src, dest.open('xb') as target:
            shutil.copyfileobj(src, target)
        print(dest, flush=True)

    rpc('qmp_capabilities')
    deadline = time.monotonic() + 180
    while time.monotonic() < deadline:
        serial = (work / 'serial.log').read_bytes()
        if process.poll() is not None or any(s in serial for s in (b'panic:', b'outcome=controlled-stop')):
            raise RuntimeError('guest failed to start, see serial.log')
        if b'installed=1;candidate=0' in serial and b'active=domain-isolation;outcome=normal' in serial:
            break
        time.sleep(.5)
    else:
        raise TimeoutError('no installed system on the virtual NVMe')
    time.sleep(30)
    frame('boot')
    # One JSON object per line. EOF ends a batch. A pipe also lets a client inspect
    # a frame and choose the next action without opening a monitor on the network.
    for line in commands:
        if not line.strip():
            continue
        cmd = json.loads(line)
        if not isinstance(cmd, dict) or len(cmd) != 1:
            raise ValueError('expected one command per line')
        action, value = next(iter(cmd.items()))
        if action == 'keys':
            for key in value.split():
                rpc('send-key', keys=[dict(type='qcode', data=key)], **{'hold-time': 85})
                time.sleep(.42)
        elif action == 'wait' and 0 <= value <= 120:
            time.sleep(value)
        elif action == 'frame':
            frame(value)
        elif action == 'move':
            x, y = value
            if any(type(n) is not int or abs(n) > 4096 for n in (x, y)):
                raise ValueError('invalid relative pointer movement')
            # USB mouse reports carry small signed relative coordinates.
            while x or y:
                dx, dy = max(-60, min(x, 60)), max(-60, min(y, 60))
                rpc('input-send-event', events=[dict(type='rel', data=dict(axis=a, value=n))
                                                for a, n in [('x', dx), ('y', dy)]])
                x, y = x - dx, y - dy
                time.sleep(.04)
        elif action == 'click' and value in ('left', 'right'):
            for down in (True, False):
                rpc('input-send-event', events=[dict(type='btn', data=dict(button=value, down=down))])
                time.sleep(.15)
        else:
            raise ValueError('unknown lab command')
        print('ok', flush=True)
    rpc('quit')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--image', type=Path, required=True)
    parser.add_argument('--sha256', required=True, help='expected digest from the image publisher')
    parser.add_argument('--output', type=Path, required=True, help='new directory for serial.log and frames')
    parser.add_argument('--code', type=Path, default=Path('/usr/share/OVMF/OVMF_CODE_4M.fd'))
    parser.add_argument('--vars', type=Path, default=Path('/usr/share/OVMF/OVMF_VARS_4M.fd'))
    parser.add_argument('--app', type=Path)
    parser.add_argument('--public-key', type=Path)
    parser.add_argument('--headless', action='store_true', help='capture boot.png then read JSON lines from stdin')
    args = parser.parse_args()
    if bool(args.app) != bool(args.public_key):
        parser.error('pass the application and its public key together')
    if not all(p.is_file() for p in (args.image, args.code, args.vars)):
        parser.error('expected an image and a matching pair of OVMF files')
    args.output.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory() as folder:
        work = Path(folder)
        shutil.copyfile(args.code, work / 'code.fd')
        shutil.copyfile(args.vars, work / 'vars.fd')
        if args.app:
            usb_image(args.app, args.public_key, work / 'usb.raw')
        restore(args.image, args.sha256, work / 'nvme.raw')
        p = subprocess.Popen(machine(bool(args.app), args.headless), cwd=work, stdin=subprocess.DEVNULL)
        try:
            if args.headless:
                with connect(work, p) as sock:
                    control(sock, p, work, args.output, sys.stdin)
            if p.wait(timeout=20 if args.headless else None):
                raise RuntimeError('QEMU exited with an error')
        finally:
            if p.poll() is None:
                p.terminate()
                try:
                    p.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()
            log = work / 'serial.log'
            if log.exists():
                shutil.copyfile(log, args.output / 'serial.log')
        if args.headless and any(t in log.read_bytes() for t in (b'panic:', b'outcome=controlled-stop', b'PANIC')):
            raise RuntimeError('guest failed, see serial.log')


if __name__ == '__main__':
    main()
