#!/usr/bin/env python3
"""The Rust HTTPS client against OpenSSL: what it accepts and what it refuses."""
from datetime import datetime, timedelta, timezone
from pathlib import Path
import os
import re
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import unittest
from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, rsa
from cryptography.x509.oid import NameOID

CHECKER = Path(sys.argv.pop(1)).resolve()
HOST = "packages.example"
URL = f"https://{HOST}/repository/hello.osapp"
DAY = 86_400


def certificate(name, key, issuer, issuer_key, ca, days):
    now = datetime.now(timezone.utc)
    subject = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, name)])
    builder = (x509.CertificateBuilder().subject_name(subject).public_key(key.public_key())
               .issuer_name(issuer.subject if issuer else subject).serial_number(x509.random_serial_number())
               .not_valid_before(now - timedelta(days=1)).not_valid_after(now + timedelta(days=days))
               .add_extension(x509.BasicConstraints(ca=ca, path_length=None), critical=True))
    if not ca:
        builder = builder.add_extension(x509.SubjectAlternativeName([x509.DNSName(name)]), critical=False)
    curve = getattr(issuer_key, "curve", None)
    return builder.sign(issuer_key, hashes.SHA384() if isinstance(curve, ec.SECP384R1) else hashes.SHA256())


class Server:
    """One answer per connection, then the connection ends."""

    def __init__(self, folder, chain, key, answer, version=None, cut=None, flip=None):
        pem = serialization.Encoding.PEM
        (folder / "chain.pem").write_bytes(b"".join(c.public_bytes(pem) for c in chain))
        (folder / "key.pem").write_bytes(key.private_bytes(
            pem, serialization.PrivateFormat.PKCS8, serialization.NoEncryption()))
        self.context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        self.context.load_cert_chain(folder / "chain.pem", folder / "key.pem")
        if version:
            self.context.maximum_version = version
        self.answer, self.cut, self.flip = answer, cut, flip
        self.requests = []
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.address = "127.0.0.1:%d" % self.listener.getsockname()[1]
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        while True:
            try:
                raw, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self.serve, args=(raw,), daemon=True).start()

    def serve(self, raw):
        """TLS in memory, so that a test can cut or change what goes out."""
        incoming, outgoing = ssl.MemoryBIO(), ssl.MemoryBIO()
        tls = self.context.wrap_bio(incoming, outgoing, server_side=True)
        with raw:
            try:
                def step(call):
                    while True:
                        try:
                            return call()
                        except ssl.SSLWantReadError:
                            raw.sendall(outgoing.read())
                            data = raw.recv(65536)
                            if not data:
                                raise ConnectionError
                            incoming.write(data)
                step(tls.do_handshake)
                raw.sendall(outgoing.read())
                request = b""
                while b"\r\n\r\n" not in request:
                    request += step(lambda: tls.read(65536))
                self.requests.append(request.decode())
                tls.write(self.answer(request.decode()))
                data = bytearray(outgoing.read())
                if self.flip is not None:
                    data[self.flip] ^= 1
                raw.sendall(data[:self.cut])
                raw.shutdown(socket.SHUT_WR)
                raw.settimeout(5)
                while raw.recv(65536):
                    pass
            except ssl.SSLError:
                # The reason for the refusal.
                raw.sendall(outgoing.read())
            except OSError:
                pass

    def close(self):
        self.listener.close()


class Https(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root_key = ec.generate_private_key(ec.SECP384R1())
        cls.root = certificate("Private root", cls.root_key, None, cls.root_key, True, 3650)
        cls.key = ec.generate_private_key(ec.SECP256R1())
        cls.leaf = certificate(HOST, cls.key, cls.root, cls.root_key, False, 30)
        cls.file = os.urandom(300_001)

    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="osaiku-https-test-", ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)

    def part(self, request):
        first, last = map(int, re.search(r"\r\nRange: bytes=(\d+)-(\d+)\r\n", request).groups())
        body = self.file[first:last + 1]
        head = (f"HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\n"
                f"Content-Length: {len(body)}\r\n"
                f"Content-Range: bytes {first}-{first + len(body) - 1}/{len(self.file)}\r\n\r\n")
        return head.encode() + body

    def download(self, root=None, url=URL, bytes_=100_000, ahead=0, chain=None, key=None, answer=None, **how):
        server = Server(self.folder, chain or [self.leaf], key or self.key, answer or self.part, **how)
        self.addCleanup(server.close)
        (self.folder / "root.der").write_bytes((root or self.root).public_bytes(serialization.Encoding.DER))
        output = self.folder / "file"
        run = subprocess.run([str(CHECKER), str(self.folder / "root.der"), url, server.address,
                              str(bytes_), str(ahead), str(output)],
                             capture_output=True, text=True, timeout=60)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.requests = server.requests
        result = run.stdout.split()
        if result[0] == "ok":
            self.assertEqual(output.read_bytes(), self.file)
            return "ok"
        return " ".join(result[1:])

    def test_a_file_arrives_whole_in_parts(self):
        self.assertEqual(self.download(), "ok")
        self.assertEqual(len(self.requests), 4)
        self.assertIn(f"GET /repository/hello.osapp HTTP/1.1\r\nHost: {HOST}\r\n", self.requests[0])
        self.assertEqual(self.download(bytes_=1 << 20), "ok")

    def test_changed_length_on_a_later_part_stops_the_download(self):
        def changed(request):
            answer = self.part(request)
            if "Range: bytes=0-" in request:
                return answer
            return answer.replace(b"/300001\r\n", b"/300002\r\n", 1)
        self.assertEqual(self.download(answer=changed), "Answer")
        self.assertEqual(len(self.requests), 2)

    def test_other_curves_and_an_intermediate_certificate(self):
        root_key = ec.generate_private_key(ec.SECP256R1())
        root = certificate("Root", root_key, None, root_key, True, 3650)
        middle_key = ec.generate_private_key(ec.SECP384R1())
        middle = certificate("Middle", middle_key, root, root_key, True, 365)
        key = ec.generate_private_key(ec.SECP384R1())
        leaf = certificate(HOST, key, middle, middle_key, False, 30)
        self.assertEqual(self.download(root=root, chain=[leaf, middle], key=key), "ok")
        self.assertEqual(self.download(root=root, chain=[leaf], key=key), "Issuer")

    def test_another_server_is_refused_before_the_request(self):
        stranger_key = ec.generate_private_key(ec.SECP384R1())
        stranger = certificate("Private root", stranger_key, None, stranger_key, True, 3650)
        self.assertEqual(self.download(root=stranger), "Issuer")
        self.assertEqual(self.requests, [])
        other = certificate("other.example", self.key, self.root, self.root_key, False, 30)
        self.assertEqual(self.download(chain=[other]), "Name")
        self.assertEqual(self.requests, [])
        # The right certificate without its key.
        self_signed = certificate(HOST, self.key, None, self.key, False, 30)
        self.assertEqual(self.download(chain=[self_signed]), "Issuer")

    def test_dates_need_a_known_time(self):
        self.assertEqual(self.download(ahead=29 * DAY), "ok")
        self.assertEqual(self.download(ahead=31 * DAY), "Date")
        self.assertEqual(self.download(ahead=2**64 - 1), "Time")
        self.assertEqual(self.requests, [])

    def test_older_or_unknown_cryptography_is_refused(self):
        self.assertEqual(self.download(version=ssl.TLSVersion.TLSv1_2), "Tls")
        key = rsa.generate_private_key(public_exponent=65537, key_size=2048)
        leaf = certificate(HOST, key, self.root, self.root_key, False, 30)
        self.assertEqual(self.download(chain=[leaf], key=key), "Tls")

    def test_a_cut_or_changed_connection_gives_no_file(self):
        self.assertEqual(self.download(cut=50_000), "Ended")
        self.assertEqual(self.download(cut=0), "Ended")
        self.assertEqual(self.download(flip=40_000), "Tls")

    def test_only_the_asked_part_is_an_answer(self):
        def text(status, extra=""):
            return lambda _: f"HTTP/1.1 {status}\r\n{extra}Content-Length: 0\r\n\r\n".encode()
        self.assertEqual(self.download(answer=text("302 Found", "Location: https://other.example/a\r\n")),
                         "Status(302)")
        self.assertEqual(self.download(answer=text("200 OK")), "Status(200)")
        self.assertEqual(self.download(answer=text("404 Not Found")), "Status(404)")
        self.assertEqual(self.download(answer=lambda r: self.part(r) + b"more"), "Answer")
        self.assertEqual(self.download(answer=lambda r: self.part(r.replace("=0-", "=1-"))), "Answer")
        self.assertEqual(self.download(answer=lambda _: b"HTTP/1.1 206 P\r\nX: " + b"a" * 9000), "Answer")

    def test_addresses_follow_the_repository_rules(self):
        for url in ("http://packages.example/a", "https://10.0.0.1/a", "https://packages.example/a?b"):
            self.assertEqual(self.download(url=url), "Address")


if __name__ == "__main__":
    unittest.main()
