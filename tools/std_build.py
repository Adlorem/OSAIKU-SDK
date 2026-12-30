#!/usr/bin/env python3
"""Build a program that uses the standard library of Rust for OSAIKU.

The toolchain has no such library for the system. This makes a private copy of its
source, adds the few parts that depend on the system (std/*.rs) and lets Cargo build
the program with it. The toolchain itself is not changed.

    python tools/std_build.py PACKAGE            the program, stripped
    python tools/std_build.py PACKAGE check      only compile it
    python tools/std_build.py PACKAGE test       its tests, on this computer

PACKAGE is the directory with its Cargo.toml. Everything lands in PACKAGE/target/osaiku,
or where --out says. What follows goes to Cargo.

What the library can do in the system: memory, `Mutex` and the like, `Instant`, `SystemTime`
in UTC, random numbers, `thread_local!`, `println!` into the system's log. Files, the network,
processes and `std::thread::spawn` answer with an error: a program gets files from the
person and threads from osaiku-runtime. Its `_start` calls `threads::library::begin()`
first, and its build script `osaiku_build::link()`.

A port with patches of its own imports this file, see `Port`.
"""
import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile

SDK = pathlib.Path(__file__).resolve().parents[1]
VENDOR = 'target_vendor = "osaiku"'

# Files of std/ and their places below library/std/src/sys.
FILES = {'osaiku.rs': 'osaiku.rs', 'futex.rs': 'futex.rs', 'alloc.rs': 'alloc/osaiku.rs',
         'random.rs': 'random/osaiku.rs', 'stdio.rs': 'stdio/osaiku.rs',
         'thread.rs': 'thread/osaiku.rs', 'time.rs': 'time/osaiku.rs'}

FIRST = 'cfg_select! {\n'


def branch(body):
    return FIRST + f'    {VENDOR} => {{\n{body}    }}\n'


def module(names='*'):
    return branch(f'        mod osaiku;\n        pub use osaiku::{names};\n')


# (file below library/, text that stands there once, its replacement)
EDITS = [
    ('std/build.rs', '        || target_os == "vexos"\n', f'        || target_os == "vexos"\n        || {VENDOR.replace("=", "==")}\n'),
    ('std/src/sys/mod.rs', 'pub mod args;\n', f'#[cfg({VENDOR})]\npub mod futex;\n#[cfg({VENDOR})]\npub mod osaiku;\npub mod args;\n'),
    ('std/src/sys/alloc/mod.rs', FIRST, branch('        mod osaiku;\n')),
    ('std/src/sys/stdio/mod.rs', FIRST, module()),
    ('std/src/sys/random/mod.rs', FIRST, module('fill_bytes')),
    ('std/src/sys/time/mod.rs', FIRST, branch('        mod osaiku;\n        use osaiku as imp;\n')),
    ('std/src/sys/thread/mod.rs', FIRST, branch(
        '        mod osaiku;\n        pub use osaiku::{available_parallelism, current_os_id, sleep, yield_now};\n'
        '        #[expect(dead_code)]\n        mod unsupported;\n'
        '        pub use unsupported::{Thread, set_name, DEFAULT_MIN_STACK_SIZE};\n')),
    ('std/src/sys/io/error/mod.rs', FIRST, branch('        mod generic;\n        pub use generic::*;\n')),
    # The threads of a program live as long as it does, so nothing runs at their end.
    ('std/src/sys/thread_local/mod.rs', 'pub(crate) mod guard {\n    cfg_select! {\n',
     f'pub(crate) mod guard {{\n    cfg_select! {{\n        {VENDOR} => {{\n'
     '            pub(crate) fn enable() {\n                #[allow(unused)]\n'
     '                use super::destructors::run;\n                #[allow(unused)]\n'
     '                use crate::rt::thread_cleanup;\n            }\n        }\n'),
    ('std/src/sys/exit.rs', 'pub fn exit(code: i32) -> ! {\n    cfg_select! {\n',
     f'pub fn exit(code: i32) -> ! {{\n    cfg_select! {{\n        {VENDOR} => {{\n'
     '            crate::sys::osaiku::exit(code as u32 as u64)\n        }\n'),
    ('std/src/sys/pal/unsupported/common.rs', '    core::intrinsics::abort();\n',
     f'    #[cfg({VENDOR})]\n    crate::sys::osaiku::exit(30);\n    #[cfg(not({VENDOR}))]\n    core::intrinsics::abort();\n'),
] + [(f'std/src/sys/sync/{name}/mod.rs', '        target_os = "motor",\n' if name != 'rwlock' else '       target_os = "motor",\n',
      f'        target_os = "motor",\n        {VENDOR},\n')
     for name in ('mutex', 'condvar', 'once', 'rwlock', 'thread_parking')]

# The SDK does not promise that the wide registers of AVX survive a change of threads,
# so code that asks at run time what the processor has is told to stay with SSE4.2.
NO_AVX = [
    ('enable(proc_info_ecx, 29, Feature::f16c)', f'!cfg!({VENDOR}) && enable(proc_info_ecx, 29, Feature::f16c)'),
    ('let cpu_xsave = bit::test(proc_info_ecx as usize, 26);',
     f'let cpu_xsave = bit::test(proc_info_ecx as usize, 26) && !cfg!({VENDOR});'),
]
EDITS += [('std_detect/src/detect/os/x86.rs', old, new) for old, new in NO_AVX]


def environment(**more):
    """The compiler that the SDK is made for, whatever the package has around it."""
    channel = re.search(r'channel\s*=\s*"([^"]+)"', (SDK / 'rust-toolchain.toml').read_text())[1]
    return dict(os.environ, RUSTUP_TOOLCHAIN=channel, **more)


def output(command, **kwargs):
    return subprocess.check_output(list(map(str, command)), text=True, encoding='utf-8',
                                   env=environment(), **kwargs)


def run(command, env=None, **kwargs):
    print('+', ' '.join(map(str, command)), flush=True)
    done = subprocess.run(list(map(str, command)), env=env or environment(), **kwargs)
    if done.returncode:
        sys.exit(done.returncode)


def digest_of(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def replace(path, edits):
    """Each text has to stand there exactly once, so a newer file never passes unseen."""
    text = path.read_text(encoding='utf-8')
    for old, new in edits:
        if text.count(old) != 1:
            sys.exit(f'{path} is not the file that this build knows')
        text = text.replace(old, new)
    path.write_text(text, encoding='utf-8', newline='\n')


class Port:
    """A package that is built with the library. `name` is that of its program."""

    def __init__(self, package, out, name=None, features=()):
        self.package, self.out = pathlib.Path(package).resolve(), pathlib.Path(out).resolve()
        self.features = [part for feature in features for part in ('--features', feature)]
        self.name = name or self.only_program()
        self.out.mkdir(parents=True, exist_ok=True)

    def only_program(self):
        manifest = self.package / 'Cargo.toml'
        found = json.loads(output(['cargo', 'metadata', '--format-version=1', '--no-deps', '--manifest-path', manifest]))
        names = [target['name'] for package in found['packages']
                 if pathlib.Path(package['manifest_path']).resolve() == manifest
                 for target in package['targets'] if 'bin' in target['kind']]
        if len(names) != 1:
            sys.exit(f'{manifest} needs exactly one program, or name it with --bin')
        return names[0]

    def library(self):
        """The patched copy, made again only when something it comes from has changed."""
        sysroot = pathlib.Path(output(['rustc', '--print', 'sysroot']).strip())
        source = sysroot / 'lib/rustlib/src/rust/library'
        if not source.is_dir():
            sys.exit('The toolchain needs its rust-src component: rustup component add rust-src')
        digest = hashlib.sha256(output(['rustc', '-vV']).encode())
        digest.update(repr((EDITS, FILES)).encode())
        for name in FILES:
            digest.update((SDK / 'std' / name).read_bytes())
        copy, stamp = self.out / 'library', self.out / 'library.stamp'
        if stamp.is_file() and stamp.read_text() == digest.hexdigest():
            return copy, sysroot
        stamp.unlink(missing_ok=True)
        shutil.rmtree(copy, ignore_errors=True)
        shutil.copytree(source, copy)
        for name, old, new in EDITS:
            path = copy / name
            text = path.read_text(encoding='utf-8')
            if old not in text:
                sys.exit(f'{name} is not the file that this SDK knows')
            path.write_text(text.replace(old, new, 1), encoding='utf-8', newline='\n')
        for name, place in FILES.items():
            shutil.copyfile(SDK / 'std' / name, copy / 'std/src/sys' / place)
        stamp.write_text(digest.hexdigest())
        return copy, sysroot

    def target(self):
        spec = json.loads((SDK / 'targets/x86_64-osaiku-user.json').read_text())
        spec.update({'vendor': 'osaiku', 'linker': 'rust-lld', 'has-thread-local': True,
                     'tls-model': 'local-exec'})
        path = self.out / 'x86_64-osaiku-std.json'
        text = json.dumps(spec, indent=2)
        if not path.is_file() or path.read_text() != text:
            path.write_text(text)
        return path

    def crates(self, changes):
        """Copies of crates that need a change: the package, its digest, the file, and
        what to replace in it. They land in OUT/crates/NAME, for [patch.crates-io]."""
        home = pathlib.Path(os.environ.get('CARGO_HOME', pathlib.Path.home() / '.cargo'))
        for package, digest, file, edits in changes:
            name, version = package.rsplit('-', 1)
            copy, stamp = self.out / 'crates' / name, self.out / 'crates' / f'{name}.stamp'
            wanted = digest + repr(edits)
            if stamp.is_file() and stamp.read_text() == wanted:
                continue
            find = lambda: next(home.glob(f'registry/cache/*/{package}.crate'), None)
            if not find():
                # Let Cargo download it, for a package that needs nothing else.
                asking = self.out / 'crates/fetch'
                (asking / 'src').mkdir(parents=True, exist_ok=True)
                (asking / 'src/lib.rs').write_text('')
                (asking / 'Cargo.toml').write_text(
                    '[workspace]\n[package]\nname = "fetch"\nversion = "0.1.0"\nedition = "2021"\n'
                    f'[dependencies]\n{name} = {{ version = "={version}", default-features = false }}\n')
                run(['cargo', 'fetch'], cwd=asking)
            crate = find()
            if digest_of(crate) != digest:
                sys.exit(f'{crate} is not the package that this port knows')
            stamp.unlink(missing_ok=True)
            shutil.rmtree(copy, ignore_errors=True)
            new = self.out / 'crates/new'
            with tarfile.open(crate) as archive:
                archive.extractall(new, filter='data')
            replace(new / package / file, edits)
            (new / package).rename(copy)
            new.rmdir()
            stamp.write_text(wanted)

    def test(self, *arguments):
        run(['cargo', 'test', *arguments], cwd=self.package,
            env=environment(CARGO_TARGET_DIR=str(self.out / 'host')))

    def build(self, what='build', *arguments):
        """`check` or `build`. The answer is the stripped program."""
        copy, sysroot = self.library()
        spec = self.target()
        run(['cargo', what, '--release', '--bin', self.name, *self.features, '--target', spec,
             '-Zjson-target-spec', '-Zbuild-std=std,panic_abort',
             '-Zbuild-std-features=compiler-builtins-mem', *arguments], cwd=self.package,
            env=environment(__CARGO_TESTS_ONLY_SRC_ROOT=str(copy), CARGO_TARGET_DIR=str(self.out / 'build'),
                            RUSTFLAGS='--cfg getrandom_backend="rdrand"'))
        if what != 'build':
            return None
        host = next(line[6:] for line in output(['rustc', '-vV']).splitlines() if line.startswith('host: '))
        strip = next((sysroot / 'lib/rustlib' / host / 'bin').glob('llvm-strip*'), None)
        if not strip:
            sys.exit('The toolchain needs its llvm-tools component: rustup component add llvm-tools')
        program = self.out / self.name
        run([strip, '--strip-all', self.out / 'build/x86_64-osaiku-std/release' / self.name, '-o', program])
        print(f'{program}: {program.stat().st_size} bytes')
        return program

    def notices(self, title, more=(), files=()):
        """The licenses of every crate in the program, each text once, into
        licenses/THIRD_PARTY_NOTICES.txt. `more` are lines of their own, `files` pairs of
        a name and the license of what is no crate."""
        known = {}
        for package in json.loads(output(['cargo', 'metadata', '--format-version=1', '--locked'],
                                         cwd=self.package))['packages']:
            known[package['name'], package['version']] = package
        lines = output(['cargo', 'tree', '--locked', '--offline', '-e', 'normal', *self.features,
                        '--prefix', 'none', '--target', self.target(), '-Zjson-target-spec'],
                       cwd=self.package).splitlines()
        used = sorted({tuple(line.split()[:2]) for line in lines if line})
        texts, summary = {}, []

        def add(name, file):
            text = '\n'.join(l.rstrip() for l in file.read_text(encoding='utf-8', errors='replace').splitlines()).strip()
            names = texts.setdefault(text, [])
            if name not in names:
                names.append(name)

        for name, version in used:
            package = known[name, version[1:]]
            if name.startswith('osaiku'):
                continue
            summary.append(f'{name} {version[1:]}: {package["license"] or "see below"}')
            place = pathlib.Path(package['manifest_path']).parent
            found = []
            # A crate of a larger repository leaves its license at the top of it.
            while not found and place.name not in ('src', 'checkouts', 'stubs', ''):
                found = [f for f in sorted(place.iterdir()) if f.is_file()
                         and f.name.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'UNLICENSE', 'COPYRIGHT'))]
                place = place.parent
            if not found:
                summary[-1] += ' (the package has no license file)'
            for file in found:
                add(name, file)
        for name, file in files:
            add(name, file)
        rule = '-' * 80
        out = [f'{title} for OSAIKU contains these crates.', '', *summary, '',
               'The standard library of Rust is under the MIT license or the Apache License 2.0.', '', *more]
        for text, names in texts.items():
            out += [rule, ', '.join(names), rule, '', text, '']
        path = self.package / 'licenses/THIRD_PARTY_NOTICES.txt'
        path.parent.mkdir(exist_ok=True)
        path.write_text('\n'.join(out), encoding='utf-8', newline='\n')
        print(f'{path}: {len(used)} crates, {len(texts)} texts, {path.stat().st_size} bytes')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('package', type=pathlib.Path)
    parser.add_argument('what', nargs='?', choices=('build', 'check', 'test'), default='build')
    parser.add_argument('--out', type=pathlib.Path)
    parser.add_argument('--bin', help='the program, if the package has several')
    parser.add_argument('--features', action='append', default=[])
    options, rest = parser.parse_known_args()
    out = options.out or options.package / 'target/osaiku'
    port = Port(options.package, out, options.bin, options.features)
    if options.what == 'test':
        return port.test(*rest)
    port.build(options.what, *rest)


if __name__ == '__main__':
    main()
