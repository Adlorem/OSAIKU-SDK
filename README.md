# OSAIKU-SDK

Everything that is needed to write programs for OSAIKU, without its sources and
without a computer that runs it: the window, the tools that build and sign a
package, and a kit that runs the program on the developer's own computer. The SDK is
MIT licensed. Its interfaces are young and can still change.

## Where to begin

**[Writing an application](docs/writing-applications.md)** goes the whole way, from an
empty folder to a signed package, along two examples: a
[counter](examples/window-hello), the smallest window, and a
[small paint program](examples/paint) with workers, menus, a list, files, undo and a safety
copy. [Orbit Studio](examples/orbit) adds two independent documents, cancellation,
and session recovery. Learn how to [simulate low memory and network responses](docs/testkit-services.md)
and [try a package in a disposable guest](docs/qemu-lab.md).
Coding agents begin with [AGENTS.md](AGENTS.md), which points to the same page.

```text
cargo test -p osaiku-paint -p osaiku-orbit
cargo test --features osaiku-ui/compiler
```

## What is here

| Folder | What it is | For |
|---|---|---|
| [runtime](runtime) | `osaiku-runtime`: the hosted window, threads, files, private data and all other services | every program |
| [ui](ui) | `osaiku-ui`: the view format, layout, painting, input, menus, controls | every program |
| [build](build) | `osaiku-build`: compiles views and languages in `build.rs` | every program |
| [heap](heap) | `osaiku-heap`: `Box`, `Vec` and `String` | nearly every program |
| [program](program) | `osaiku-program`: chosen files, workers, changing pictures, lists, fields to write in, the safety copy | editors and larger windows |
| [testkit](testkit) | `osaiku-testkit`: runs a window on the developer's computer | tests |
| [image](image) | `osaiku-image`: reads PNG, JPEG and BMP, writes PNG | programs with pictures |
| [font](font) | `osaiku-font`: reads TrueType and OpenType fonts and draws their letters | programs with fonts of their own |
| [letters](letters) | `osaiku-letters`: a font of the computer in a `ui-text-area` | text editors |
| [https](https) | `osaiku-https`: TLS and HTTPS over the network service | programs that use the internet |
| [package](package), [tools](tools) | the package format, `package.py` to sign and check, `icons.py` for icons | packaging |
| [std](std) | the standard library of Rust for the system, built by `tools/std_build.py` | ports of ordinary Rust programs |
| [examples](examples) | complete programs | reading and copying |
| [driver-protocol](driver-protocol), [driver-runtime](driver-runtime), [gpu-protocol](gpu-protocol), [gpu-runtime](gpu-runtime), [network-protocol](network-protocol), [wifi-protocol](wifi-protocol), [firmware](firmware) | contracts of drivers | driver authors only |

## Guides

For programs:

- [Writing an application](docs/writing-applications.md): read this one.
- [View format](docs/ui-v1.md), with [tooltips](docs/tooltips.md) and the
  [frame of a window](docs/window-decoration.md): every element, property and event.
- [Packages](docs/application-packages.md): the format, the tools, private data,
  chosen files, notifications.
- [Native runtime](docs/native-runtime.md): the hosted window, languages, memory,
  threads and libraries. Much of it is about the system itself.
- [Network](docs/network-service-v1.md) and [HTTPS](docs/https-downloads.md).
- [3D scenes](docs/gpu-3d.md).

For windows made of reports, whose definitions can come from an agent:
[contracts](docs/report-contracts.md), [host](docs/report-host.md),
[transfer](docs/report-transfer.md), [queries](docs/report-queries.md),
[persistence](docs/report-persistence.md), [catalog](docs/ui-catalog.md),
[context of a window](docs/window-context.md).

For drivers: [Driver Kit](docs/driver-kit-v1.md), packages
[v1](docs/driver-packages-v1.md) and [v3](docs/driver-packages-v3.md),
[early drivers](docs/early-drivers-v1.md), [GPU packages](docs/gpu-packages-v2.md),
[frames](docs/gpu-frames.md) and [copies](docs/gpu-copy.md) of the graphics card.

Programs that draw without the hosted window use `Scene::prepare_in` with a reusable
`layout::Workspace::EMPTY` beside their `Layout`, which keeps 3 KiB of scratch off a
small stack, and `osaiku_ui::notice` for a message in the look of the system.

## About OSAIKU

OSAIKU is an experimental operating system. It is not a Linux distribution, a Windows modification, or a wrapper around another operating system. Its kernel, userspace services, application model, security boundaries, desktop environment, and storage stack are being developed from scratch. OSAIKU remains early-stage, non-production software intended for research, development, and controlled hardware testing.
The system already boots through UEFI on QEMU and physical hardware. It currently provides a custom kernel, process isolation, scheduling, typed system calls and IPC, keyboard and mouse support, a graphical desktop, movable multi-window composition, application lifecycle management, a Document application, File Manager, System Manager, and an initial persistent storage and native filesystem implementation. Work is continuing on full-disk installation, scalable storage, multicore execution, hardware drivers, performance, and recovery.
OSAIKU’s long-term goal is to provide a secure shared environment for humans and local AI agents. AI should understand the system through structured interfaces, explain its state, and assist with development without becoming the security authority. Kernel policies, explicit permissions, resource limits, and human approval remain responsible for privileged actions.
Most importantly, OSAIKU is intended to evolve around its user’s needs. With AI-assisted development, an ordinary user should be able to describe, design, review, test, and deploy new operating-system features without first becoming an experienced kernel engineer. Rather than being a fixed product, OSAIKU aims to become a transparent and adaptable system that users can gradually shape for their own hardware, workflows, and priorities.

## RELEASE PLAN

First experimental release is planned in December 2026.
