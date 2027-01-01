# KsuSwitch

[![CI](https://github.com/Ujhhgtg/KsuSwitch/actions/workflows/ci.yml/badge.svg)](https://github.com/Ujhhgtg/KsuSwitch/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Ujhhgtg/KsuSwitch)](https://github.com/Ujhhgtg/KsuSwitch/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

[English](README.md) | 简体中文

为 **KernelSU** 增加多管理器支持，以免你需要使用某些神秘 AI Slop 分支。

**KsuSwitch** 支持在 ARM64 Android 设备上动态切换已安装的 KernelSU 兼容管理器——包括官方 `tiann/KernelSU`——无需更换或重刷内核。

## 特性

- **零 Zygisk、零寄生宿主**：仅以单个 KernelSU 模块 ZIP 分发。
- **统一四后端优先级探测**：按侵入性由低到高自动选择可用后端（`proc_profile` → `dynamic_manager` → `debug_param` → `companion_lkm`）。
- **伴生 LKM 适配官方 Release 内核（`ko/ksu_mgr_switch.c`）**：ZIP 内直接附带全部 9 个主流 GKI KMI 的预编译模块。
- **防失联安全机制**：
  - **30 秒试用自动回滚**：每次切换均启动脱离 App Freezer cgroup 的独立 watchdog，30 秒内未在目标管理器中确认即自动回滚（有上次确认项则回上次确认，否则还原默认）。
  - **卸载目标管理器自动还原**：通过监听 `/data/system/packages.list`，若已切换的目标管理器被卸载，立即还原默认管理器并卸载伴生 LKM。
  - **开机保护与紧急恢复**：连续开机失败 `boot_fail_count` 自动回退默认；支持一键 `action.sh` 与 CLI `/data/adb/modules/ksuswitch/bin/ksuswitch restore` 恢复。
- **APK 验签与兼容性分析**：完整校验 APK v2/v3 签名、启发式发现管理器候选、输出兼容性分级（`Native` / `Compatible` / `VersionMismatch` / `Risky`），并支持核对指纹后在本地登记自定义签名管理器。
- **自定义后端覆盖**：在「后端与设置」页连点 5 次标题即可手动指定。

## 架构

```text
WebUI（离线 M3 / Bun）──► ksu.exec ──► ksuswitch（Rust CLI，root）
action.sh / service.sh / hotinstall.sh ───┘
                                          │
      ┌───────────────────┬───────────────┼───────────────┐
      ▼                   ▼               ▼               ▼
proc_profile       dynamic_manager   debug_param    companion_lkm
(/proc/kernelsu    (BakaSU ioctl     (CONFIG_KSU    (ksu_mgr_switch-<kmi>.ko
 _manager)          0xc0004b67)       _DEBUG)        multi_sig / single_appid
                                                     + kretprobe 防重扫回弹)
```

## 环境要求

- **架构**：`arm64-v8a`（`aarch64`）
- **Android 版本**：Android 9+（API 28+）
- **Root 方案**：KernelSU（含官方 `tiann/KernelSU` Release）或兼容分支（`KSU-Universal`、`BakaSU`、`KernelSU-Next`、`SukiSU`、`FinaSU`、`MKSU` 等）
- **伴生 LKM（路线 B）**：匹配内置 GKI KMI 之一（`android12-5.10`、`android13-5.10`、`android13-5.15`、`android14-5.15`、`android14-6.1`、`android15-6.6`、`android16-6.12`、`android17-6.18-kg5`、`android17-6.18-kg6`），或针对自有内核 `KDIR` 单独编译的 `ksu_mgr_switch.ko`。

## 安装与使用

1. 从 [Releases](https://github.com/Ujhhgtg/KsuSwitch/releases) 下载 `ksuswitch-<version>-release-arm64.zip`（可选通过对应的 `.sha256` 校验完整性）。
2. 在 **KernelSU 管理器** → **模块** 中刷入该 ZIP（支持热安装免重启）。
3. 打开 **KsuSwitch WebUI**：
   - 在候选列表中选择管理器（或在下方按完整包名手动核验），核对签名与兼容性后点击 **切换到此管理器 · 试用 30s**。
   - 在 30 秒内切到目标管理器打开 KsuSwitch WebUI 点击 **确认保留**，否则自动回滚。
   - 如需手动指定后端，切到 **后端与设置** 页并连点 5 次顶部标题即可打开后端选择对话框。

### 紧急恢复

- 在管理器中点击 KsuSwitch 的 **操作（Action）** 按钮，或在任意 root 终端（如 `adb shell su`）执行：

```bash
/data/adb/modules/ksuswitch/bin/ksuswitch restore
```

持久化状态、本地可信签名与日志保存在 `/data/adb/ksuswitch/`，模块升级时保留，卸载时自动清理。

## 从源码构建

### 前置依赖

- Rust 工具链及 `aarch64-linux-android` target
- Android SDK 与 Android NDK
- [Bun](https://bun.sh/)（构建 WebUI）
- `podman` 或 `docker`（通过 `ghcr.io/ylarod/ddk-min` 自动编译全 9 个 GKI 伴生 LKM）、`python3` 与 `zip`

### 构建命令

```bash
# 运行 Rust 检查与单元测试
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 构建完整 Release 模块 ZIP（自动编译并缓存全部 9 个 GKI .ko）
./scripts/build.sh --release

# 仅编译指定 KMI，或直接复用已有的 prebuilt/ko/*.ko
./scripts/build.sh --release --kmi android15-6.6
./scripts/build.sh --release --skip-ko
```

若本机已有目标内核构建目录，也可脱离容器直接编译 `ksu_mgr_switch.ko`：

```bash
make -C ko KDIR=/path/to/kernel/out
```

## 许可证

除伴生内核模块（[`ko/ksu_mgr_switch.c`](ko/ksu_mgr_switch.c)）采用 `GPL-2.0-only OR MIT` 双许可（`MODULE_LICENSE("Dual MIT/GPL")`）外，其余代码均基于 [MIT License](LICENSE) 开源。
