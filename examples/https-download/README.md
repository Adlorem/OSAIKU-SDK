# HTTPS Download

One window that downloads one file with [`osaiku-https`](../../docs/https-downloads.md)
and shows its length, time and SHA-256. The file is thrown away; the program shows
how the network service carries TLS and how a program asks for its connections.

The server is chosen when the program is built:

```text
OSAIKU_HTTPS_URL=https://packages.example/file OSAIKU_HTTPS_ROOT=/path/root.der \
cargo build --release -p osaiku-https-download --features native --target targets/x86_64-osaiku-user.json -Z build-std=core,alloc,compiler_builtins -Z build-std-features=compiler-builtins-mem -Z json-target-spec
```

Package it with [package.toml](package.toml), install it and open **HTTPS
Download**. The first press of the button asks for the internet in the Network
panel.
