#!/usr/bin/env python3
"""Python packer/Rust verifier interoperability and host policy CLI contracts."""
import hashlib
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

CHECKER = Path(sys.argv.pop(1)).resolve()
TOOL = Path(__file__).with_name("package.py")
VECTORS = TOOL.parents[1] / "package/tests/vectors"


class Packages(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="osaiku-package-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        # TEST ONLY, kept in the temporary directory and never in runtime policy.
        self.seed = bytes([0x42]) * 32
        self.key = Ed25519PrivateKey.from_private_bytes(self.seed)
        self.public = self.key.public_key().public_bytes_raw()
        self.fingerprint = hashlib.sha256(self.public).hexdigest()
        (self.root / "private").write_bytes(self.seed)
        (self.root / "public").write_bytes(self.public)
        elf = bytearray(64)
        elf[:7] = b"\x7fELF\x02\x01\x01"
        struct.pack_into("<HHI", elf, 16, 2, 62, 1)
        struct.pack_into("<H", elf, 52, 64)
        (self.root / "app.elf").write_bytes(elf)
        self.manifest = '''[package]
id = "dev.example.hello"
name = "Hello"
version = "1.0"
release = 5
epoch = 2
executable = "app.elf"
memory_bytes = 1048576
[compatibility]
abi_major = 1
'''
        (self.root / "app.toml").write_text(self.manifest)

    def run_tool(self, *args, ok=True):
        run = subprocess.run([sys.executable, str(TOOL), "--checker", str(CHECKER), *map(str, args)],
                             cwd=self.root, capture_output=True, text=True)
        self.assertEqual(run.returncode == 0, ok, run.stdout + run.stderr)
        return run

    def pack(self):
        self.run_tool("pack", "app.toml", "--key", "private", "--output", "app.osapp")

    def approve(self, domain="application", epoch=2):
        return self.run_tool("trust-add", "--policy", "policy", "--public-key", "public",
                             "--fingerprint", self.fingerprint, "--domain", domain, "--epoch", epoch)

    def repository(self):
        (self.root / "index.toml").write_text('''[repository]
id = "dev.example.repository"
sequence = 3
issued_at = 100
expires_at = 1000
epoch = 3
[[entries]]
package = "app.osapp"
url = "https://packages.example/hello.osapp"
description = "Says hello."
description_pl = "Wita się."
''', encoding="utf-8")
        self.run_tool("index-pack", "index.toml", "--key", "private", "--output", "index.osaidx")

    def test_fixed_external_vectors_and_no_automatic_trust(self):
        self.pack()
        data = (self.root / "app.osapp").read_bytes()
        self.assertEqual(data, bytes.fromhex((VECTORS / "application.hex").read_text()))
        self.assertIn("verified=false", self.run_tool("inspect", "app.osapp").stdout)
        self.run_tool("verify", "app.osapp", "--policy", "missing", ok=False)
        self.approve()
        self.assertIn("verified=true", self.run_tool("verify", "app.osapp", "--policy", "policy").stdout)
        self.approve("repository", 3)
        self.repository()
        self.assertEqual((self.root / "index.osaidx").read_bytes(), bytes.fromhex((VECTORS / "repository.hex").read_text()))

    def test_new_key_signs_and_is_never_overwritten_or_kept_in_a_repository(self):
        keys = ("--key", "new.seed", "--public-key", "new.osakey")
        fingerprint = self.run_tool("new-key", *keys).stdout.strip().removeprefix("fingerprint=")
        seed, public = (self.root / "new.seed").read_bytes(), (self.root / "new.osakey").read_bytes()
        self.assertEqual((len(seed), len(public)), (32, 32))
        self.assertEqual(hashlib.sha256(public).hexdigest(), fingerprint)
        self.run_tool("pack", "app.toml", "--key", "new.seed", "--output", "app.osapp")
        self.run_tool("trust-add", "--policy", "policy", "--public-key", "new.osakey",
                      "--fingerprint", fingerprint, "--domain", "application", "--epoch", 2)
        self.run_tool("verify", "app.osapp", "--policy", "policy")
        self.run_tool("new-key", *keys, ok=False)
        self.assertEqual((self.root / "new.seed").read_bytes(), seed)
        checkout = self.root / "checkout"
        (checkout / ".git").mkdir(parents=True)
        self.run_tool("new-key", "--key", "checkout/a.seed", "--public-key", "a.osakey", ok=False)
        self.assertFalse((checkout / "a.seed").exists() or (self.root / "a.osakey").exists())

    def test_public_file_cannot_receive_private_bytes_even_on_failure(self):
        for seed in ("a.osakey", "./a.osakey", "b.OSAKEY"):
            self.run_tool("new-key", "--key", seed, "--public-key", "a.osakey", ok=False)
            self.assertFalse((self.root / seed).exists())
            self.assertFalse((self.root / "a.osakey").exists())

    def test_signed_initial_stack(self):
        for size in (16384, 20480, 1048576, 0, 12288, 16385, 1052672, True, 16384.0):
            manifest = self.manifest.replace("[package]", f"[package]\nstack_bytes = {str(size).lower()}")
            (self.root / "app.toml").write_text(manifest)
            ok = type(size) is int and 16384 <= size <= 1048576 and size % 4096 == 0
            name = f"stack-{size}.app"
            self.run_tool("pack", "app.toml", "--key", "private", "--output", name, ok=ok)
            if ok:
                report = self.run_tool("inspect", name).stdout
                self.assertIn(f"stack_bytes={size}", report)
                self.assertNotIn("private_data_bytes=", report)
        manifest = self.manifest.replace("[package]", "[package]\nstack_bytes = 262144")
        for bad in (manifest.replace("1048576", "131072"),
                    manifest + "protocols = [{id = 1, major = 1}]\n",
                    manifest + "protocols = [{id = 1, major = 1, minor = 1, optional = true}]\n"):
            (self.root / "app.toml").write_text(bad)
            self.run_tool("pack", "app.toml", "--key", "private", "--output", "invalid.app", ok=False)
        (self.root / "app.toml").write_text(manifest.replace("[package]", "[package]\nprivate_data_bytes = 0"))
        self.pack()
        self.approve()
        report = self.run_tool("verify", "app.osapp", "--policy", "policy").stdout
        self.assertIn("stack_bytes=262144", report)
        self.assertIn("private_data_bytes=0", report)
        original = (self.root / "app.osapp").read_bytes()
        for offset, value in ((450, 2), (451, 1), (464, 1), (466, 0), (466, 17), (468, 1),
                              (511, 1), (512 + 32 + 6, 0), (512 + 32 + 16 + 6, 0), (466, 8)):
            data = bytearray(original)
            data[192 + offset] = value
            data[64:96] = hashlib.sha256(data[192:]).digest()
            tampered = offset == 466 and value == 8
            if not tampered:
                data[128:192] = self.key.sign(b"OSAIKU/application-package/v1\\0" + data[:128])
            (self.root / "bad.app").write_bytes(data)
            if tampered:
                self.run_tool("verify", "bad.app", "--policy", "policy", ok=False)
            else:
                self.run_tool("inspect", "bad.app", ok=False)

    def test_signed_private_budget_and_protocol(self):
        for budget in (0, 12345, 268435456, -1, 268435457, True, 2.5):
            manifest = self.manifest.replace("[package]", f"[package]\nprivate_data_bytes = {str(budget).lower()}")
            (self.root / "app.toml").write_text(manifest)
            ok = type(budget) is int and 0 <= budget <= 268435456
            name = f"budget-{budget}.app"
            self.run_tool("pack", "app.toml", "--key", "private", "--output", name, ok=ok)
            if ok:
                self.assertIn(f"private_data_bytes={budget}", self.run_tool("inspect", name).stdout)
        for protocol in ("major = 1", "major = 1, minor = 1, optional = true"):
            manifest = self.manifest.replace("[package]", "[package]\nprivate_data_bytes = 10000")
            (self.root / "app.toml").write_text(manifest + f"protocols = [{{id = 7, {protocol}}}]\n")
            self.run_tool("pack", "app.toml", "--key", "private", "--output", "bad.app", ok=False)

    def test_budget_is_authenticated_and_v3_padding_is_reserved(self):
        manifest = self.manifest.replace("[package]", "[package]\ncategory = \"internet\"\nprivate_data_bytes = 8388608")
        (self.root / "app.toml").write_text(manifest)
        self.pack()
        self.approve()
        report = self.run_tool("verify", "app.osapp", "--policy", "policy").stdout
        self.assertIn("private_data_bytes=8388608", report)
        self.assertIn("category=internet", report)
        original = (self.root / "app.osapp").read_bytes()
        for offset in (450, 455, 456, 464, 511):
            data = bytearray(original)
            data[192 + offset] ^= 1
            data[64:96] = hashlib.sha256(data[192:]).digest()
            if offset == 456:
                # The altered limit is legal but no longer covered by the signature.
                (self.root / "bad.app").write_bytes(data)
                self.run_tool("verify", "bad.app", "--policy", "policy", ok=False)
            else:
                data[128:192] = self.key.sign(b"OSAIKU/application-package/v1\0" + data[:128])
                (self.root / "bad.app").write_bytes(data)
                self.run_tool("inspect", "bad.app", ok=False)

    def test_signed_list_of_opened_files(self):
        window = self.manifest.replace("[package]", '''[package]
entry = "window"
width = 640
height = 480
surfaces = 1
permissions = 1''')
        def opens(names, manifest=window):
            return manifest + f"[opens]\nnames = {names}\n"
        for names in ('["wav", "mp4", "y4m"]', '["wav"]', '["abcdefghijkl"]', '["html", "https"]'):
            (self.root / "app.toml").write_text(opens(names))
            (self.root / "app.osapp").unlink(missing_ok=True)
            self.pack()
            expected = " ".join(sorted(names.strip('[]').replace('"', "").split(", ")))
            self.assertIn(f"opens={expected}\n", self.run_tool("inspect", "app.osapp").stdout)
        many = [f"a{n}" for n in range(100)]
        for bad in (opens("[]"), opens('["MP4"]'), opens('[".mp4"]'), opens('["mp4", "mp4"]'),
                    opens('["abcdefghijklm"]'), opens('["osapp"]'), opens('["txt", "pkg"]'),
                    opens("[1]"), opens('"mp4"'), opens(many), opens('["mp4"]') + "other = 1\n",
                    opens('["mp4"]', self.manifest), opens('["mp4"]', window.replace("permissions = 1", ""))):
            (self.root / "app.toml").write_text(bad)
            self.run_tool("pack", "app.toml", "--key", "private", "--output", "bad.app", ok=False)
        # The stack and the budget keep their places beside the list.
        extra = window.replace("[package]", "[package]\nstack_bytes = 262144\nprivate_data_bytes = 0")
        for manifest, present in ((window, False), (extra, True)):
            (self.root / "app.toml").write_text(opens('["mp4", "wav"]', manifest))
            (self.root / "app.osapp").unlink(missing_ok=True)
            self.pack()
            report = self.run_tool("inspect", "app.osapp").stdout
            self.assertEqual("stack_bytes=262144" in report, present)
            self.assertEqual("private_data_bytes=0" in report, present)
        original = (self.root / "app.osapp").read_bytes()
        table = original.index(b"mp4 wav\0") - 192
        for change in ({450: b"\4"}, {451: b"\1"}, {470: b"\1"}, {511: b"\1"}, {24: b"\0"}, {54: b"\1"},
                       {468: b"\0"}, {468: b"\x08"}, {468: b"\6"}, {468: b"\1\1"}, {8: b"\4"}, {450: b"\1"},
                       {table: b"wav mp4"}, {table: b"mp4 mp4"}, {table: b"MP4 wav"}, {table: b"mp4  wa"},
                       {table: b"app wav"}, {table + 7: b"x"}):
            data = bytearray(original)
            for offset, value in change.items():
                data[192 + offset:192 + offset + len(value)] = value
            data[64:96] = hashlib.sha256(data[192:]).digest()
            data[128:192] = self.key.sign(b"OSAIKU/application-package/v1\0" + data[:128])
            (self.root / "bad.app").write_bytes(data)
            self.run_tool("inspect", "bad.app", ok=False)

    def test_signed_category_and_unknown_category_refusal(self):
        manifest = self.manifest.replace('[package]', '[package]\ncategory = "office"')
        (self.root / "app.toml").write_text(manifest)
        self.pack()
        self.approve()
        self.assertIn("category=office", self.run_tool("verify", "app.osapp", "--policy", "policy").stdout)
        (self.root / "app.toml").write_text(manifest.replace('"office"', '"administrator"'))
        self.run_tool("pack", "app.toml", "--key", "private", "--output", "bad.osapp", ok=False)
        self.assertFalse((self.root / "bad.osapp").exists())

    def test_revocation_epoch_and_exact_rollback_approval(self):
        self.pack()
        self.approve()
        self.run_tool("verify", "app.osapp", "--policy", "policy", "--release-floor", 6, ok=False)
        sha = hashlib.sha256((self.root / "app.osapp").read_bytes()).hexdigest()
        self.run_tool("verify", "app.osapp", "--policy", "policy", "--release-floor", 6, "--rollback-digest", sha)
        self.run_tool("trust-revoke", "--policy", "policy", "--public-key", "public", "--fingerprint", self.fingerprint,
                      "--domain", "application", "--epoch", 3)
        self.run_tool("verify", "app.osapp", "--policy", "policy", ok=False)
        self.run_tool("trust-add", "--policy", "policy", "--public-key", "public", "--fingerprint", self.fingerprint,
                      "--domain", "application", "--epoch", 4, ok=False)

    def test_fingerprint_is_explicit_and_failed_policy_edits_are_atomic(self):
        self.run_tool("trust-add", "--policy", "policy", "--public-key", "public", "--fingerprint", "0"*64,
                      "--domain", "application", "--epoch", 2, ok=False)
        self.assertFalse((self.root / "policy").exists())
        self.assertFalse((self.root / "policy.lock").exists())
        self.approve()
        before = (self.root / "policy").read_bytes()
        self.run_tool("trust-revoke", "--policy", "policy", "--public-key", "public", "--fingerprint", self.fingerprint,
                      "--domain", "application", "--epoch", 2, ok=False)
        self.assertEqual(before, (self.root / "policy").read_bytes())

    def test_repository_freshness_and_exact_package_binding(self):
        self.pack()
        self.approve()
        self.approve("repository", 3)
        self.repository()
        common = ("index-verify", "index.osaidx", "--policy", "policy", "--repository", "dev.example.repository")
        self.run_tool(*common, "--now", 500, "--sequence-floor", 0, "--checkpoint", "0"*64, "--package", "app.osapp")
        self.run_tool(*common, "--now", 1000, "--sequence-floor", 0, "--checkpoint", "0"*64, ok=False)
        self.run_tool(*common, "--now", 500, "--sequence-floor", 4, "--checkpoint", "0"*64, ok=False)
        self.run_tool(*common, "--now", 500, "--sequence-floor", 3, "--checkpoint", "0"*64, ok=False)
        checkpoint = hashlib.sha256((self.root / "index.osaidx").read_bytes()).hexdigest()
        self.run_tool(*common, "--now", 500, "--sequence-floor", 3, "--checkpoint", checkpoint)
        (self.root / "app.toml").write_text(self.manifest.replace("release = 5", "release = 6"))
        self.run_tool("pack", "app.toml", "--key", "private", "--output", "different.osapp")
        self.run_tool(*common, "--now", 500, "--sequence-floor", 0, "--checkpoint", "0"*64, "--package", "different.osapp", ok=False)

    def test_noncanonical_inputs_never_publish_or_replace_an_output(self):
        for replacement in ['id = "org.osaiku.themes"', 'id = "../escape"', 'unknown = "x"']:
            (self.root / "app.toml").write_text(self.manifest.replace('id = "dev.example.hello"', replacement))
            self.run_tool("pack", "app.toml", "--key", "private", "--output", "bad.osapp", ok=False)
            self.assertFalse((self.root / "bad.osapp").exists())
        (self.root / "app.toml").write_text(self.manifest)
        self.pack()
        before = (self.root / "app.osapp").read_bytes()
        self.run_tool("pack", "app.toml", "--key", "private", "--output", "app.osapp", ok=False)
        self.assertEqual(before, (self.root / "app.osapp").read_bytes())

    def test_resources_icons_padding_and_hashes(self):
        (self.root / "data").write_bytes(b"abc")
        (self.root / "icon").write_bytes(b"RGBA" + struct.pack("<HH", 2, 2) + b"\xff"*16)
        resources = '''
[[resources]]
name = "assets.data"
path = "data"
[[resources]]
name = "assets.icon"
path = "icon"
kind = "icon"
'''
        (self.root / "app.toml").write_text(self.manifest + resources)
        self.pack()
        self.approve()
        self.run_tool("verify", "app.osapp", "--policy", "policy")
        data = bytearray((self.root / "app.osapp").read_bytes())
        data[-1] ^= 1
        (self.root / "damaged").write_bytes(data)
        self.run_tool("inspect", "damaged", ok=False)
        (self.root / "icon").write_bytes(b"RGBA" + struct.pack("<HH", 65535, 65535))
        self.run_tool("pack", "app.toml", "--key", "private", "--output", "bad.osapp", ok=False)
        self.assertFalse((self.root / "bad.osapp").exists())


if __name__ == "__main__":
    unittest.main()
