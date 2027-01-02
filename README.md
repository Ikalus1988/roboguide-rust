# rgx (`roboguide-rust`)

**An offline, format-first Rust kernel for FANUC robot cells.**

`rgx` reads and writes FANUC `.ls` / `.tp` / `.sv` formats, computes kinematics and collisions offline, and exposes the same Rust core through a CLI, a stdio MCP server, and a Windows 3D workbench. The offline kernel does not require a ROBOGUIDE licence, COM, or `ktrans.exe` at runtime.

[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](Cargo.toml) [![Rust](https://img.shields.io/badge/rust-1.98%2B-orange)](rust-toolchain.toml) [![Latest release](https://img.shields.io/github/v/release/Ikalus1988/roboguide-rust)](https://github.com/Ikalus1988/roboguide-rust/releases)

[![40-second rgx overview (animated preview)](docs/assets/rgx-overview.gif)](docs/assets/rgx-overview.mp4)

▶ [Watch the full 40-second MP4](docs/assets/rgx-overview.mp4)

> **Scope:** `rgx` is the offline kernel, not a full ROBOGUIDE replacement. Online controller actions and live cell control belong to `roboguide-mcp`. Cycle-time output is explicitly an estimate with error bands, never a claim of FANUC authority.

## What works today

- **Format layer (`rgx-fmt`)** — `.ls` read/write, `.tp` parsing, `.sv` family parsing, and backup-directory contracts. Round-trip is a hard gate: output must return byte-identical before higher layers rely on it.
- **Kinematics (`rgx-kin`)** — DH model library, FK/IK, reachability, joint limits, interpolation, and cycle-time estimation. Models that have not been cross-checked against a golden oracle are marked `calibrated=false`.
- **Geometry and collision (`rgx-geom`)** — link-mesh geometry, BVH, and contact/brute-force collision modes.
- **Program checks (`rgx check`)** — one-page verdict: `PASS`, `FAIL`, or `INCOMPLETE`. Missing inputs produce `INCOMPLETE`, never a guessed `PASS`.
- **Desktop workbench (`rgx-gui`)** — Windows-first Bevy/egui wireframe 3D workbench: `.ls` replay, point editing with undo/redo and pre-export diff, live TCP drag with fast IK, and red/yellow/green reachability feedback.
- **Agent access (`rgx mcp`)** — stdio MCP server with 15 offline tools (14 read-only; `emit_ls` can optionally write files). No network, no controller access.

See [docs/mcp-guide.md](docs/mcp-guide.md) for the full CLI, MCP, and workbench usage guide.

## Boundaries

| Capability | `rgx` (offline) | `roboguide-mcp` (online, Windows) |
|---|---|---|
| Parse `.ls` / `.tp` / `.sv`, scan backups | Yes | — |
| FK/IK, reachability, limits, collision, golden diff | Yes | — |
| Generate `.ls` (`rgx emit ls`) | Yes — compile/register/offline-validated text, not a motion-ready program | — |
| One-page program check (`rgx check`) | Yes | — |
| `.rrd` replay and wireframe desktop workbench | Yes | — |
| Build cells, load programs, start/stop, read state, TP/DI signals, screen capture | — | Yes |

**Not included in this open-source repository:** production backup corpora, FANUC proprietary binaries, or vendor robot assets. Tests use synthetic fixtures; real robot models and site data must come from the user's own licensed installation. Public release archives may include separately licensed vendor components identified in their bundled notices; the offline kernel does not depend on them.

## Quick start

### Windows release

> **v0.2.2 release candidate (prepared 2027-01-02; not yet tagged/published):** `main` includes the
> v0.2.2 fixes and release-prep changes (#275/#277, #318–#328). See
> [v0.2.2 release notes](docs/release-notes/v0.2.2.md) and
> [v0.2.2 release checklist](docs/release-checklist-v0.2.2.md). The downloads below remain the latest
> published v0.2.1 archive until the owner tags and publishes v0.2.2.

Download `rgx-v0.2.1-win-x64.zip` and `SHA256SUMS` from the [v0.2.1 release](https://github.com/Ikalus1988/roboguide-rust/releases/tag/v0.2.1), verify the checksum, extract, then run `rgx.exe --help` or launch `rgx-gui.exe`.

> **Known issue in v0.2.1:** the released `rgx compat` binary contains a regression that rejects valid `.ls` program names containing underscores. The fix is on `main` but was not included in the tag. If you rely on `rgx compat`, build from `main` or wait for the next release. See [v0.2.1 release notes](docs/release-notes/v0.2.1.md).

### Build from source

Requires Rust 1.98 (see `rust-toolchain.toml`).

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Run a few offline commands:

```bash
rgx --help
rgx scan <backup-dir> --json
rgx fmt roundtrip <program.ls>
rgx check <program.ls> --model <model.def> --robot-mesh <rig.json> --obstacle <mesh.json> --json
```

Run the workbench (Windows-first; the `workbench` feature uses Bevy + egui):

```bash
cargo run -p rgx-viz --features workbench --bin rgx-gui -- --help
cargo run -p rgx-viz --bin rgx-studio-selftest
```

`main` currently tracks version `0.2.2`; the latest published Windows archive is `v0.2.1`.
The v0.2.2 release candidate notes/checklist are prepared for owner sign-off and **not yet
tagged or published** (see [v0.2.2 release notes](docs/release-notes/v0.2.2.md) and
[v0.2.2 release checklist](docs/release-checklist-v0.2.2.md)).

## How it is built

The repository is a Cargo workspace:

| Crate | Role |
|---|---|
| `rgx-fmt` | `.ls` / `.tp` / `.sv` format I/O and backup contracts |
| `rgx-kin` | Kinematics: DH models, FK/IK, reachability, interpolation, cycle-time estimation |
| `rgx-geom` | Geometry and collision: link meshes, BVH, contact/brute-force modes |
| `rgx-drive` | Golden-data schema and diffing (controller communication stays outside `rgx`) |
| `rgx-viz` | Wireframe 3D workbench, headless Studio layer, Rerun replay |
| `rgx-cli` | CLI entry point, gates, diffing, and the stdio MCP server |

Design principles: one pure Rust core shared by CLI, MCP, and GUI; evidence before claims; explicit `INCOMPLETE` when inputs are missing; format round-trip and golden diff are gates, not suggestions.

## Documentation

- [Architecture decisions](docs/architecture-decisions.md)
- [Test gates and acceptance criteria](docs/acceptance-gates.md)
- [Error bands and known deviations](docs/error-bands.md)
- [CLI / MCP / workbench guide](docs/mcp-guide.md)
- [v0.2.1 release notes](docs/release-notes/v0.2.1.md)
- [v0.2.2 release notes](docs/release-notes/v0.2.2.md)
- [v0.2.2 release checklist](docs/release-checklist-v0.2.2.md)
- [Overview video (40s, MP4)](docs/assets/rgx-overview.mp4)
- [Changelog](CHANGELOG.md)
- [中文说明](README.zh-CN.md)

## License

The code is available under **MIT OR Apache-2.0** (see [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE)). FANUC proprietary assets and vendor components remain subject to their own terms.
