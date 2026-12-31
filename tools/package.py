#!/usr/bin/env python3
"""OSAIKU v1 packages: host authoring with the shared Rust validation gate.

Python 3.11+ and cryptography are required for signing; inspect/verify need only
Python and the package-check executable built from this SDK. No runtime keys.
"""
import argparse
import hashlib
import os
from pathlib import Path
import re
import struct
import subprocess
import sys
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
DOMAINS = {"application": (1, b"OSAPPK01", b"OSAIKU/application-package/v1\0"),
           "repository": (2, b"OSAIDX01", b"OSAIKU/repository-index/v1\0"),
           "system": (3, b"OSASYS01", b"OSAIKU/system-release/v1\0"),
           "driver": (4, b"OSADRV01", b"OSAIKU/driver-package/v1\0"),
           "driver-input": (5, b"OSADIN01", b"OSAIKU/driver-input/v1\0"),
           "driver-storage": (6, b"OSADST01", b"OSAIKU/driver-storage/v1\0"),
           "driver-controller": (7, b"OSADCT01", b"OSAIKU/driver-controller/v1\0"),
           "driver-repository": (8, b"OSADIX01", b"OSAIKU/driver-repository-index/v1\0"),
           "driver-gpu": (9, b"OSADGP01", b"OSAIKU/driver-gpu/v1\0")}
PACKAGE_LIMIT = 256 * 1024 * 1024
APPLICATION_ELF_LIMIT = 192 * 1024 * 1024
# Files that only the system opens: packages, keys, sources and updates.
SYSTEM_ENDINGS = {"app", "osadrv", "osakey", "osap", "osapp", "osasrc", "pkg"}


def read(path, limit):
    with Path(path).open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"input exceeds {limit} bytes: {path}")
    return data


def load(path):
    return tomllib.loads(read(path, 1024 * 1024).decode("utf-8"))


def fields(value, allowed, required=()):
    if not isinstance(value, dict) or set(value) - set(allowed) or set(required) - set(value):
        raise ValueError("unknown or missing manifest fields")


def fixed(value, size):
    if not isinstance(value, str):
        raise ValueError("text field must be a string")
    data = value.encode("utf-8")
    if not data or len(data) > size or b"\0" in data:
        raise ValueError("invalid text length or embedded NUL")
    return data.ljust(size, b"\0")


def checker(args, *command):
    result = subprocess.run([str(args.checker), *map(str, command)], capture_output=True, text=True)
    if result.returncode:
        raise ValueError(result.stderr.strip() or "shared validator refused input")
    return result.stdout


def atomic(path, data, validate, replace=False):
    """Validate the temporary file before publication; never leave a partial file."""
    path = Path(path)
    if path.is_symlink() or (path.exists() and not replace):
        raise ValueError(f"output already exists or is a symlink: {path}")
    fd, name = tempfile.mkstemp(prefix=".osaiku-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as out:
            out.write(data)
            out.flush()
            os.fsync(out.fileno())
        validate(Path(name))
        if replace:
            os.replace(name, path)
        else:
            # Link creation is no-clobber even if a competing writer raced the
            # initial check. Both names are on the same filesystem.
            os.link(name, path)
    finally:
        Path(name).unlink(missing_ok=True)


def private_path(path, parents=()):
    path = Path(path).resolve()
    # Private material belongs outside both SDK and any containing OS checkout.
    for parent in (ROOT, *ROOT.parents, *parents):
        if (parent / ".git").exists() and path.is_relative_to(parent):
            raise ValueError("private key must be outside repository checkouts")
    return path


def new_key(seed, public):
    """Make a publisher's key. Neither file may exist: a lost seed cannot come back."""
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    # A new one stays out of every other checkout too.
    seed = private_path(seed, seed.resolve().parents)
    if public.suffix != ".osakey":
        raise ValueError("the public key needs the ending .osakey")
    # Check before creating either file. Even a failed command must never
    # leave a seed under the name the publisher will distribute.
    if seed == public.resolve() or seed.suffix.casefold() == ".osakey":
        raise ValueError("use a separate private file without the .osakey extension")
    if seed.exists() or public.exists():
        raise ValueError("a key is never overwritten")
    key = Ed25519PrivateKey.generate()
    with os.fdopen(os.open(seed, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0), 0o600), "wb") as f:
        f.write(key.private_bytes_raw())
    data = key.public_key().public_bytes_raw()
    with public.open("xb") as f:
        f.write(data)
    return hashlib.sha256(data).hexdigest()


def signing_key(path):
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    data = read(private_path(path), 32)
    if len(data) != 32:
        raise ValueError("private key must be a raw 32-byte seed")
    return Ed25519PrivateKey.from_private_bytes(data)


def envelope(payload, kind, epoch, key):
    if epoch < 1:
        raise ValueError("policy epoch must be positive")
    _, magic, domain = DOMAINS[kind]
    public = key.public_key().public_bytes_raw()
    prefix = struct.pack("<8sIIQQ32s32sQ24x", magic, 1, 192, 192 + len(payload), epoch,
                         hashlib.sha256(public).digest(), hashlib.sha256(payload).digest(), len(payload))
    return prefix + key.sign(domain + prefix) + payload


def compatibility(config):
    fields(config, ("architecture", "abi_major", "abi_minor", "cpu_features", "protocols"), ("abi_major",))
    protocols = config.get("protocols", [])
    if len(protocols) > 32:
        raise ValueError("too many protocols")
    records = []
    for p in protocols:
        fields(p, ("id", "major", "minor", "optional"), ("id", "major"))
        if type(p.get("optional", False)) is not bool:
            raise ValueError("optional must be boolean")
        records.append((p["id"], struct.pack("<IHHII", p["id"], p["major"], p.get("minor", 0),
                                           int(not p.get("optional", False)), 0)))
    records.sort()
    return struct.pack("<HHHHQH14x", 1, config.get("architecture", 62), config["abi_major"],
                       config.get("abi_minor", 0), config.get("cpu_features", 0), len(records)) + b"".join(r[1] for r in records)


def gpu_contract(g):
    fields(g, ("family", "backend", "renderer", "platform_abi", "renderer_abi", "client_abi",
               "backend_budget", "renderer_budget", "dma_address_bits", "gpu_address_bits", "memory_model"),
              ("family", "backend", "renderer", "platform_abi", "renderer_abi", "client_abi",
               "backend_budget", "renderer_budget", "dma_address_bits", "gpu_address_bits", "memory_model"))
    out = bytearray(fixed(g["family"], 64))
    for name in ("platform_abi", "renderer_abi", "client_abi"):
        a = g[name]
        fields(a, ("major", "minor", "features"), ("major",))
        out.extend(struct.pack("<HH4xQ", a["major"], a.get("minor", 0), a.get("features", 0)))
    for name in ("backend_budget", "renderer_budget"):
        a = g[name]
        fields(a, ("memory", "dma", "stack", "tls", "threads", "instances"),
                  ("memory", "stack", "threads", "instances"))
        out.extend(struct.pack("<QQIIHH4x", a["memory"], a.get("dma", 0), a["stack"],
                               a.get("tls", 0), a["threads"], a["instances"]))
    out.extend(struct.pack("<BBB13x", g["dma_address_bits"], g["gpu_address_bits"],
                           {"unified": 1, "device-local": 2}[g["memory_model"]]))
    return out


def require_1_1(requirements, ident, field, name):
    protocols = requirements.get("protocols", [])
    matches = [record for record in protocols if record["id"] == ident]
    if not matches:
        return dict(requirements, protocols=[*protocols, {"id": ident, "major": 1, "minor": 1}])
    if (len(matches) != 1 or matches[0]["major"] != 1 or matches[0].get("minor", 0) < 1
            or matches[0].get("optional", False)):
        raise ValueError(f"{field} requires mandatory {name} 1.1 or later in major 1")
    return requirements


def opens_list(config, package):
    """The endings of the files that the application opens, in their one form.
    "https" is none of them: it stands for addresses of the web."""
    fields(config, ("names",), ("names",))
    names = config["names"]
    if (not isinstance(names, list) or not names
            or not all(isinstance(n, str) and re.fullmatch("[a-z0-9]{1,12}", n) for n in names)
            or len(set(names)) != len(names)):
        raise ValueError("opens.names must be different endings of small letters and digits, without a dot")
    system = sorted(set(names) & SYSTEM_ENDINGS)
    if system:
        raise ValueError(f"only the system opens files with these endings: {', '.join(system)}")
    if package.get("entry", "native") != "window" or not package.get("permissions", 0) & 1:
        raise ValueError("opens needs a window and permission 1, selected-file read")
    data = " ".join(sorted(names)).encode("ascii")
    if len(data) > 256:
        raise ValueError("opens.names takes more than 256 bytes")
    return data


def pack(config, base, key, driver=False):
    fields(config, ("package", "compatibility", "resources", "driver", "matches", "dependencies", "gpu") if driver else ("package", "compatibility", "resources", "opens"), ("package", "compatibility", "driver", "matches") if driver else ("package", "compatibility"))
    gpu = config.get("gpu") if driver else None
    p = config["package"]
    fields(p, ("id", "name", "version", "sdk", "release", "epoch", "executable", "permissions",
               "memory_bytes", "io_bytes", "private_data_bytes", "stack_bytes", "threads", "instances", "surfaces", "entry", "width", "height", "category"),
           ("id", "name", "version", "release", "epoch", "memory_bytes") + (() if gpu is not None else ("executable",)))
    requirements = config["compatibility"]
    version = 2 if "category" in p else 1
    if "private_data_bytes" in p:
        budget = p["private_data_bytes"]
        if driver or type(budget) is not int or not 0 <= budget <= 256 * 1024 * 1024:
            raise ValueError("private_data_bytes must be an application budget from 0 to 268435456")
        version = 3
        requirements = require_1_1(requirements, 7, "private_data_bytes", "PRIVATE_DATA")
    if "stack_bytes" in p:
        stack = p["stack_bytes"]
        if (driver or type(stack) is not int or not 16384 <= stack <= 1048576
                or stack % 4096 or stack > p["memory_bytes"]):
            raise ValueError("stack_bytes must fit application RAM and be 16 KiB to 1 MiB in 4096-byte pages")
        version = 4
        requirements = require_1_1(requirements, 1, "stack_bytes", "PROCESS_CONTEXT")
    opens = b""
    if "opens" in config:
        opens = opens_list(config["opens"], p)
        version = 5
    compat = compatibility(requirements)
    resources = config.get("resources", [])
    if len(resources) > 128:
        raise ValueError("too many resources")
    if gpu is not None:
        if "executable" in p:
            raise ValueError("GPU v2 requires named backend and renderer, not executable")
        contract = gpu_contract(gpu)
        components = [(4, "gpu-backend", read(base / gpu["backend"], 96 * 1024 * 1024)),
                      (5, "gpu-renderer", read(base / gpu["renderer"], 128 * 1024 * 1024))]
    else:
        elf_limit = 128 * 1024 * 1024 if driver else APPLICATION_ELF_LIMIT
        components = [(1, "executable", read(base / p["executable"], elf_limit))]
    content_bytes = sum(len(c[2]) for c in components)
    for resource in sorted(resources, key=lambda r: r["name"]):
        fields(resource, ("name", "path", "kind"), ("name", "path"))
        kind = {"data": 2, "icon": 3, "library": 7}[resource.get("kind", "data")]
        path = base / resource["path"]
        if kind == 3 and path.suffix.lower() == ".svg":
            kind = 6
        data = read(path, {2: 16 * 1024 * 1024, 3: 262152, 6: 64 * 1024, 7: 16 * 1024 * 1024}[kind])
        if kind == 6:
            from xml.etree import ElementTree
            try:
                root = ElementTree.fromstring(data.decode("utf-8-sig"))
            except (UnicodeError, ElementTree.ParseError) as error:
                raise ValueError(f"{path}: invalid SVG document") from error
            if root.tag != "{http://www.w3.org/2000/svg}svg":
                raise ValueError(f"{path}: expected an SVG root with the SVG namespace")
        content_bytes += len(data)
        if content_bytes > PACKAGE_LIMIT:
            raise ValueError("package exceeds limit")
        components.append((kind, resource["name"], data))
    # The files that an application opens, or what a driver adds.
    extension = opens.ljust((len(opens) + 7) & ~7, b"\0")
    if driver:
        d = config["driver"]
        fields(d, ("classes", "cpu_permille", "irq_per_second", "queue", "isolation", "reset", "include_public_key"), ("classes", "cpu_permille", "queue", "isolation", "reset"))
        if type(d.get("include_public_key", False)) is not bool:
            raise ValueError("include_public_key must be boolean")
        rules = []
        for r in config["matches"]:
            fields(r, ("bus", "vendor", "device", "device_last", "class", "subclass", "protocol", "interface", "revision_min", "revision_max") if gpu is not None else ("bus", "vendor", "device", "class", "subclass", "protocol", "interface"),
                      ("bus", "vendor", "device", "class", "revision_min", "revision_max") if gpu is not None else ("bus",))
            rules.append(struct.pack("<7HBBH14x", {"pci": 1, "usb": 2, "i8042": 3}[r["bus"]], *(r.get(f, 65535) for f in ("vendor", "device", "class", "subclass", "protocol", "interface")), r.get("revision_min", 0), r.get("revision_max", 0), r.get("device_last", 0)))
        dependencies = []
        for r in config.get("dependencies", []):
            fields(r, ("publisher", "id", "release", "digest"), ("publisher", "id", "release", "digest"))
            publisher, digest = bytes.fromhex(r["publisher"]), bytes.fromhex(r["digest"])
            if len(publisher) != 32 or len(digest) != 32:
                raise ValueError("dependency needs exact publisher and content digest")
            dependencies.append(publisher + fixed(r["id"], 128) + struct.pack("<Q", r["release"]) + digest + bytes(8))
        if not 1 <= len(rules) <= 16 or len(dependencies) > 16:
            raise ValueError("driver match/dependency limit")
        extension = b"".join(sorted(rules)) + b"".join(sorted(dependencies)) + (contract if gpu is not None else b"")
    table = ((512 + len(compat) + 7) & ~7) + len(extension)
    metadata_size = table + 112 * len(components)
    metadata = bytearray(metadata_size)
    entry = {"native": 1, "window": 2}[p.get("entry", "native")]
    categories = ("other", "system", "utilities", "office", "graphics", "multimedia",
                  "internet", "games", "development", "education")
    category = categories.index(p.get("category", "other"))
    keyed = driver and config["driver"].get("include_public_key", False)
    struct.pack_into("<8sIIQQQQHHHHHHHH", metadata, 0, b"OSADMF01" if driver else b"OSAMNF01", (3 if keyed else (2 if gpu is not None else 1)) if driver else version, metadata_size,
                     p["release"], p.get("permissions", 0), p["memory_bytes"], p.get("io_bytes", 65536),
                     p.get("threads", 1), p.get("instances", 1), p.get("surfaces", 0), entry,
                     p.get("width", 0), p.get("height", 0), len(compat), len(components))
    metadata[64:192] = fixed(p["id"], 128)
    metadata[192:320] = fixed(p["name"], 128)
    metadata[320:384] = fixed(p["version"], 64)
    metadata[384:448] = fixed(p.get("sdk", "0.1.0"), 64)
    struct.pack_into("<H", metadata, 448, category)
    if not driver and version >= 4:
        metadata[450] = int("private_data_bytes" in p) | (2 if version == 5 and "stack_bytes" in p else 0)
        struct.pack_into("<IH", metadata, 464, p.get("stack_bytes", 0), len(opens))
        metadata[table-len(extension):table] = extension
    if "private_data_bytes" in p:
        struct.pack_into("<Q", metadata, 456, p["private_data_bytes"])
    if driver:
        if entry != 1 or category != 0 or any(k == 3 for k, _, _ in components):
            raise ValueError("driver packages have no window or icon")
        if any(len(data) > 1024 * 1024 for k, _, data in components if k == 2):
            raise ValueError("firmware exceeds limit")
        struct.pack_into("<QIIHHHHH", metadata, 448, d["classes"], d["cpu_permille"], d.get("irq_per_second", 0), d["queue"], {"mediated": 1, "iommu": 2}[d["isolation"]], {"function": 1, "group": 2, "cold": 3}[d["reset"]], len(rules), len(dependencies))
        metadata[table-len(extension):table] = extension
        if gpu is not None:
            struct.pack_into("<H", metadata, 474, len(contract))
        if keyed:
            metadata[480:512] = key.public_key().public_bytes_raw()
    metadata[512:512 + len(compat)] = compat
    body = bytearray()
    for index, (kind, name, content) in enumerate(components):
        offset = 192 + len(metadata) + len(body)
        padding = (-offset) % 8
        body.extend(b"\0" * padding)
        offset += padding
        if offset + len(content) > PACKAGE_LIMIT:
            raise ValueError("package exceeds limit")
        struct.pack_into("<H6xQQ32s56s", metadata, table + index * 112, kind, offset, len(content),
                         hashlib.sha256(content).digest(), fixed(name, 56))
        body.extend(content)
    return envelope(bytes(metadata) + body, "driver" if driver else "application", p["epoch"], key)


def index_record(identity, release, data, profile, url, labels, description, description_pl=None):
    """One record of an index: which bytes `url` serves and what they are."""
    return (identity + struct.pack("<QQ", release, len(data)) + hashlib.sha256(data).digest()
            + profile + b"\0\0" + fixed(url, 296) + labels + fixed(description, 96)
            + (fixed(description_pl, 96) if description_pl is not None else bytes(96)))


def driver_rules(data):
    """What an index says about a driver only: its classes, whose memory a
    graphics driver uses, and the devices it is for."""
    metadata = data[192:]
    compatibility, = struct.unpack_from("<H", metadata, 60)
    classes, = struct.unpack_from("<Q", metadata, 448)
    matches, dependencies, contract = struct.unpack_from("<HHH", metadata, 470)
    start = (512 + compatibility + 7) & ~7
    end = start + 32 * matches
    memory = metadata[end + 208 * dependencies + 178] if contract else 0
    return struct.pack("<QB7x", classes, memory) + metadata[start:end].ljust(16 * 32, b"\0")


def package_record(args, data, url, description, description_pl=None, driver=False):
    # The index binds precisely these bytes. The shared parser checks this
    # snapshot, not a second read of a pathname that could have changed.
    with tempfile.NamedTemporaryFile(delete=False) as snapshot:
        snapshot.write(data)
        name = snapshot.name
    try:
        checker(args, "inspect-driver" if driver else "inspect", name)
    finally:
        Path(name).unlink(missing_ok=True)
    release, = struct.unpack_from("<Q", data, 208)
    record = index_record(data[32:64] + data[256:384], release, data, data[706:712], url,
                          data[384:576], description, description_pl)
    return record + driver_rules(data) if driver else record


def index(repository, records, key, driver=False):
    fields(repository, ("id", "sequence", "issued_at", "expires_at", "epoch"), ("id", "sequence", "issued_at", "expires_at", "epoch"))
    records = sorted(records, key=lambda b: b[:160])
    payload = (fixed(repository["id"], 128)
               + struct.pack("<QQQI4x", repository["sequence"], repository["issued_at"], repository["expires_at"], len(records))
               + b"".join(records))
    return envelope(payload, "driver-repository" if driver else "repository", repository["epoch"], key)


def pack_index(args, config, base, key, driver=False):
    fields(config, ("repository", "entries"), ("repository",))
    entries = config.get("entries", [])
    if len(entries) > 1024:
        raise ValueError("too many index entries")
    records = []
    for entry in entries:
        fields(entry, ("package", "url", "description", "description_pl"), ("package", "url", "description"))
        data = read(base / entry["package"], PACKAGE_LIMIT)
        records.append(package_record(args, data, entry["url"], entry["description"],
                                      entry.get("description_pl"), driver))
    return index(config["repository"], records, key, driver)


def pack_source(config, base):
    fields(config, ("source",), ("source",))
    s = config["source"]
    fields(s, ("domain", "id", "address", "public_key", "channel", "priority", "enabled",
               "minimum_epoch", "architecture", "abi_major", "abi_minor"),
           ("domain", "id", "address", "public_key", "channel", "minimum_epoch", "abi_major"))
    if type(s.get("enabled", True)) is not bool:
        raise ValueError("enabled must be boolean")
    domain = {"application": 1, "driver": 4}[s["domain"]]
    key = read(base / s["public_key"], 32)
    if len(key) != 32:
        raise ValueError("expected raw 32-byte repository public key")
    return (struct.pack("<8sBBHHHH6xQ", b"OSASRC01", domain, s.get("enabled", True),
                        s.get("priority", 100), s.get("architecture", 62), s["abi_major"],
                        s.get("abi_minor", 0), s["minimum_epoch"])
            + fixed(s["id"], 128) + fixed(s["address"], 296) + key + fixed(s["channel"], 24))


def trust(args):
    if args.policy.exists():
        checker(args, "policy", args.policy)
        data = read(args.policy, 4128)
        epoch = struct.unpack_from("<Q", data, 16)[0]
        records = [bytearray(data[i:i+64]) for i in range(32, len(data), 64)]
    else:
        if args.command == "trust-revoke":
            raise ValueError("policy does not exist")
        epoch, records = 0, []
    if args.epoch <= epoch:
        raise ValueError("policy epoch must increase")
    public = read(args.public_key, 32)
    if len(public) != 32 or hashlib.sha256(public).hexdigest() != args.fingerprint:
        raise ValueError("explicit fingerprint approval does not match public key")
    domain = DOMAINS[args.domain][0]
    found = next((r for r in records if r[:32] == public and r[32] == domain), None)
    if args.command == "trust-revoke":
        if found is None:
            raise ValueError("key is not approved in that domain")
        found[33] = 1
    else:
        if found is not None:
            raise ValueError("key already present; revoked keys cannot be silently reapproved")
        records.append(bytearray(public + bytes([domain, 0]) + b"\0"*6 + struct.pack("<Q", args.epoch) + b"\0"*16))
    data = struct.pack("<8sIIQ8x", b"OSAPOL01", 1, len(records), args.epoch) + b"".join(records)
    atomic(args.policy, data, lambda p: checker(args, "policy", p), replace=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checker", type=Path, required=True, help="built package-check executable")
    sub = parser.add_subparsers(dest="command", required=True)
    for name in ("pack", "index-pack", "driver-pack", "driver-index-pack"):
        p = sub.add_parser(name)
        p.add_argument("manifest", type=Path)
        p.add_argument("--key", type=Path, required=True, help="raw private seed OUTSIDE repository")
        p.add_argument("--output", type=Path, required=True)
        if name in ("pack", "driver-pack"):
            p.add_argument("--executable", type=Path, help="override the source ELF path; never stored in package")
    for name in ("inspect", "verify", "index-inspect", "index-verify", "driver-inspect", "driver-verify", "driver-index-inspect", "driver-index-verify"):
        p = sub.add_parser(name)
        p.add_argument("file", type=Path)
        if name.endswith("verify"):
            p.add_argument("--policy", type=Path, required=True)
            if name in ("verify", "driver-verify"):
                p.add_argument("--release-floor", type=int, default=0)
                p.add_argument("--rollback-digest", default="-")
            else:
                p.add_argument("--now", type=int, required=True, help="trusted UTC seconds; never taken from index")
                p.add_argument("--repository", required=True)
                p.add_argument("--sequence-floor", type=int, required=True)
                p.add_argument("--checkpoint", required=True, help="persisted digest; all zero only for sequence 0")
                p.add_argument("--package", type=Path)
    for name in ("trust-add", "trust-revoke"):
        p = sub.add_parser(name)
        p.add_argument("--policy", type=Path, required=True)
        p.add_argument("--public-key", type=Path, required=True)
        p.add_argument("--fingerprint", required=True, help="explicit SHA-256 approval of the public key")
        p.add_argument("--domain", choices=DOMAINS, required=True)
        p.add_argument("--epoch", type=int, required=True)
    p = sub.add_parser("new-key", help="make a publisher's private seed and public key")
    p.add_argument("--key", type=Path, required=True, help="new file for the seed, outside of every repository")
    p.add_argument("--public-key", type=Path, required=True, help="new .osakey file to give away")
    p = sub.add_parser("driver-key")
    p.add_argument("--public-key", type=Path, required=True)
    p.add_argument("--classes", type=lambda v: int(v, 0), required=True)
    p.add_argument("--revoke", action="store_true")
    p.add_argument("--output", type=Path, required=True)
    p = sub.add_parser("source-pack", help="encode local repository configuration; grants no publisher trust")
    p.add_argument("manifest", type=Path)
    p.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.command == "source-pack":
            config = load(args.manifest)
            data = pack_source(config, args.manifest.parent)
            driver = config["source"]["domain"] == "driver"
            if args.output.suffix != (".osadsrc" if driver else ".osasrc"):
                raise ValueError("source extension must match its domain")
            atomic(args.output, data, lambda p: checker(args, "source-driver" if driver else "source-application", p))
            print(f"created={args.output}\nsha256={hashlib.sha256(data).hexdigest()}")
        elif args.command == "new-key":
            print("fingerprint=" + new_key(args.key, args.public_key))
        elif args.command == "driver-key":
            public = read(args.public_key, 32)
            if len(public) != 32 or not 1 <= args.classes <= 127 or args.output.suffix != ".osadkey":
                raise ValueError("expected a 32-byte public key, classes 1..127 and .osadkey output")
            data = public + struct.pack("<Q", args.classes | ((1 << 63) if args.revoke else 0))
            atomic(args.output, data, lambda _: None)
            print("fingerprint=" + hashlib.sha256(public).hexdigest())
        elif args.command in ("pack", "index-pack", "driver-pack", "driver-index-pack"):
            config = load(args.manifest)
            key = signing_key(args.key)
            if args.command in ("pack", "driver-pack"):
                if args.executable:
                    config["package"]["executable"] = str(args.executable.resolve())
                data = pack(config, args.manifest.parent, key, driver=args.command == "driver-pack")
                if args.command == "driver-pack" and args.output.suffix != ".osadrv":
                    raise ValueError("driver packages require .osadrv extension")
                check = "inspect-driver" if args.command == "driver-pack" else "inspect"
            else:
                driver = args.command == "driver-index-pack"
                data = pack_index(args, config, args.manifest.parent, key, driver)
                check = "inspect-driver-index" if driver else "inspect-index"
            atomic(args.output, data, lambda p: checker(args, check, p))
            print(f"created={args.output}\nsha256={hashlib.sha256(data).hexdigest()}")
        elif args.command.startswith("trust-"):
            # Serialize policy editors so a concurrent approval cannot overwrite
            # a revocation read from the previous epoch. A stale lock is a refusal.
            lock = args.policy.with_name(args.policy.name + ".lock")
            lockfile = lock.open("x")
            try:
                with lockfile:
                    trust(args)
            finally:
                lock.unlink()
            print("policy updated; no runtime installation or execution authorized")
        else:
            command = args.command.replace("index-", "") + ("-index" if args.command.startswith("index-") else "")
            extra = []
            if args.command in ("verify", "driver-verify"):
                extra = [args.policy, args.release_floor, args.rollback_digest]
            elif args.command in ("index-verify", "driver-index-verify"):
                extra = [args.policy, args.now, args.repository, args.sequence_floor, args.checkpoint]
                if args.package:
                    extra.append(args.package)
            if args.command.startswith("driver-index-"):
                command = args.command[len("driver-index-"):] + "-driver-index"
            elif args.command.startswith("driver-"):
                command = args.command[7:] + "-driver"
            print(checker(args, command, args.file, *extra), end="")
    except (ValueError, OSError, KeyError, TypeError, struct.error) as error:
        print(f"refused: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
