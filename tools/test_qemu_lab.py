"""Offline checks for the disposable VM launcher. No guest or real key needed."""
import gzip
import hashlib
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('lab', Path(__file__).with_name('qemu-lab.py'))
lab = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lab)


class Lab(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.disk = self.root / 'nvme.raw'
        self.image = self.root / 'disk.gz'

    def source(self, data):
        raw = gzip.compress(data)
        self.image.write_bytes(raw)
        return hashlib.sha256(raw).hexdigest()

    def test_digest_before_restore_and_sparse_exact_length(self):
        data = bytes(lab.MIB) + b'x' * lab.MIB + bytes(lab.MIB)
        sha = self.source(data)
        with self.assertRaises(ValueError):
            lab.restore(self.image, '0' * 64, self.disk, len(data))
        self.assertFalse(self.disk.exists())
        lab.restore(self.image, sha, self.disk, len(data))
        self.assertEqual(self.disk.read_bytes(), data)
        with self.assertRaises(FileExistsError):
            lab.restore(self.image, sha, self.disk, len(data))

    def test_no_truncated_or_oversized_disk(self):
        for size in (lab.MIB - 1, lab.MIB + 1):
            sha = self.source(bytes(size))
            with self.assertRaises(ValueError):
                lab.restore(self.image, sha, self.root / str(size), lab.MIB)

    def test_usb_contains_only_the_two_explicit_files(self):
        public = self.root / 'public.osakey'
        seed = self.root / 'private.seed'
        app = self.root / 'program.osapp'
        for file in (public, seed, app):
            file.write_bytes(bytes(32))
        with patch.object(lab.subprocess, 'run') as command, patch.object(lab, 'finish_fat') as finish:
            with self.assertRaises(ValueError):
                lab.usb_image(app, seed, self.disk)
            self.assertFalse(self.disk.exists())
            lab.usb_image(app, public, self.disk)
            self.assertEqual([c.args[0][-2] for c in command.call_args_list[1:]], [public, app])
            self.assertEqual(command.call_count, 3)
            finish.assert_called_once_with(self.disk)

    def test_backup_info_in_the_reserved_sectors_of_our_fat(self):
        boot = bytearray(512)
        boot[11:13], boot[14], boot[48], boot[50] = b'\0\2', 32, 1, 6
        boot[82:90] = b'FAT32   '
        info = bytearray(512)
        info[:4], info[484:488], info[508:] = b'RRaA', b'rrAa', b'\0\0\x55\xaa'
        image = boot + info + bytes(4 * 512) + boot + bytes(512)
        self.disk.write_bytes(image)
        lab.finish_fat(self.disk)
        self.assertEqual(self.disk.read_bytes(), image[:-512] + info)
        image[50] = 31
        self.disk.write_bytes(image)
        with self.assertRaises(ValueError):
            lab.finish_fat(self.disk)
        self.assertEqual(self.disk.read_bytes(), image)

    def test_fixed_private_devices_and_no_network(self):
        for headless in (True, False):
            for usb in (True, False):
                cmd = lab.machine(usb, headless)
                self.assertEqual(cmd[cmd.index('-nic') + 1], 'none')
                self.assertEqual('-qmp' in cmd, headless)
                self.assertEqual('file=usb.raw,readonly=on' in ' '.join(cmd), usb)
                self.assertIn('if=none,format=raw,id=disk,file=nvme.raw', cmd)
                self.assertNotIn('-netdev', cmd)


if __name__ == '__main__':
    unittest.main()
