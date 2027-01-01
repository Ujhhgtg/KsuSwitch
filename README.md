# KsuSwitch

[![CI](https://github.com/Ujhhgtg/KsuSwitch/actions/workflows/ci.yml/badge.svg)](https://github.com/Ujhhgtg/KsuSwitch/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Ujhhgtg/KsuSwitch)](https://github.com/Ujhhgtg/KsuSwitch/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

English | [简体中文](README.zh-CN.md)

Weaving multi-manager support into your **KernelSU** so you don't have to do it yourself or use sloppy forks.

**KsuSwitch** lets you dynamically switch between installed KernelSU-compatible managers on ARM64 Android devices — including stock `tiann/KernelSU` — without switching or reflashing your kernel.

## Features

- **Zero Zygisk & zero parasitic host**: Ships as a single KernelSU module ZIP.
- **Unified 4-backend priority chain**: Automatically probes and selects the least-invasive ready backend (`proc_profile` → `dynamic_manager` → `debug_param` → `companion_lkm`).
- **Companion LKM for stock Release kernels (`ko/ksu_mgr_switch.c`)**: Prebuilt for all 9 mainstream GKI KMIs bundled right inside the ZIP.
- **Anti-lockout safety**:
  - **30-second trial rollback**: Every switch runs a detached, cgroup-escaped watchdog; if you do not confirm inside the target manager within 30 seconds, it automatically rolls back (previous confirmed manager or stock default).
  - **Auto-restore on manager uninstall**: A watcher on `/data/system/packages.list` immediately restores the default manager and unloads the companion LKM if the active switched manager is uninstalled.
  - **Bootloop protection & emergency recovery**: `boot_fail_count` guard across reboots, one-tap `action.sh` restore, and CLI `/data/adb/modules/ksuswitch/bin/ksuswitch restore`.
- **APK verification & compatibility analysis**: Full APK v2/v3 signature verification, heuristic manager candidate discovery, fork compatibility grading (`Native` / `Compatible` / `VersionMismatch` / `Risky`), and explicit local signer registration for custom builds.
- **Custom Backend Override**: Tap the **Backends** page title 5 times.

## Architecture

```text
WebUI (offline M3 / Bun) ──► ksu.exec ──► ksuswitch (Rust CLI, root)
action.sh / service.sh / hotinstall.sh ───┘
                                          │
      ┌───────────────────┬───────────────┼───────────────┐
      ▼                   ▼               ▼               ▼
proc_profile       dynamic_manager   debug_param    companion_lkm
(/proc/kernelsu    (BakaSU ioctl     (CONFIG_KSU    (ksu_mgr_switch-<kmi>.ko
 _manager)          0xc0004b67)       _DEBUG)        multi_sig / single_appid
                                                     + kretprobe rescan lock)
```

## Requirements

- **Architecture**: `arm64-v8a` (`aarch64`)
- **Android**: Android 9+ (API 28+)
- **Root**: KernelSU (including stock `tiann/KernelSU` Release) or compatible forks (`KSU-Universal`, `BakaSU`, `KernelSU-Next`, `SukiSU`, `FinaSU`, `MKSU`, etc.)
- **Companion LKM (Route B)**: Stock GKI kernel matching one of the bundled KMIs (`android12-5.10`, `android13-5.10`, `android13-5.15`, `android14-5.15`, `android14-6.1`, `android15-6.6`, `android16-6.12`, `android17-6.18-kg5`, `android17-6.18-kg6`), or a custom `ksu_mgr_switch.ko` built against your kernel's `KDIR`.

## Installation & Usage

1. Download `ksuswitch-<version>-release-arm64.zip` (and optionally verify against its `.sha256` file) from [Releases](https://github.com/Ujhhgtg/KsuSwitch/releases).
2. Flash the ZIP in your **KernelSU Manager** → **Modules** (supports KernelSU hot-install with no reboot required).
3. Open **KsuSwitch WebUI** from the Modules tab:
   - Select a detected manager candidate (or look up any package by exact name), review its APK signature and compatibility level, and tap **Switch manager · 30s trial**.
   - Open the target manager and enter KsuSwitch WebUI within 30 seconds to tap **Confirm**; otherwise it automatically rolls back.
   - To manually override the auto-selected backend, open the **Backends** tab and tap the **Backends** title 5 times.

### Emergency Recovery

- Tap **Action** on KsuSwitch in KernelSU Manager, or run from any root shell (`adb shell su`):

```bash
/data/adb/modules/ksuswitch/bin/ksuswitch restore
```

Persistent state, trusted signers, and logs live under `/data/adb/ksuswitch/` and are preserved across upgrades and cleaned up on uninstall.

## Building from Source

### Prerequisites

- Rust toolchain with `aarch64-linux-android` target
- Android SDK & Android NDK
- [Bun](https://bun.sh/) (for WebUI)
- `podman` or `docker` (to build all 9 GKI companion LKMs via `ghcr.io/ylarod/ddk-min`), plus `python3` and `zip`

### Commands

```bash
# Run Rust checks and unit tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Build complete Release module ZIP (auto-builds & caches all 9 GKI .ko modules)
./scripts/build.sh --release

# Build only specific KMI(s) or reuse existing prebuilt/ko/*.ko
./scripts/build.sh --release --kmi android15-6.6
./scripts/build.sh --release --skip-ko
```

To build `ksu_mgr_switch.ko` directly against a local kernel tree without containers:

```bash
make -C ko KDIR=/path/to/kernel/out
```

## License

Licensed under the [MIT License](LICENSE), except for the companion kernel module ([`ko/ksu_mgr_switch.c`](ko/ksu_mgr_switch.c)), which is dual-licensed under `GPL-2.0-only OR MIT` (`MODULE_LICENSE("Dual MIT/GPL")`).
