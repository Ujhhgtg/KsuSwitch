#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIST_DIR="$ROOT_DIR/dist"

PROFILE="release"
VERSION=""
VERSION_CODE=""
KO_DIR="${KSUSWITCH_KO_DIR:-$ROOT_DIR/prebuilt/ko}"
DDK_RELEASE="${KSUSWITCH_DDK_RELEASE:-20261202}"
SKIP_KO=0
FORCE_KO=0
PRUNE_IMAGES=0
KMI_FILTER=""

DEFAULT_KMIS=(
    android12-5.10
    android13-5.10
    android13-5.15
    android14-5.15
    android14-6.1
    android15-6.6
    android16-6.12
    android17-6.18-kg5
    android17-6.18-kg6
)

while [ "$#" -gt 0 ]; do
    case "$1" in
        --debug)
            PROFILE="debug"
            shift
            ;;
        --release)
            PROFILE="release"
            shift
            ;;
        --version)
            VERSION="$2"
            shift 2
            ;;
        --version-code)
            VERSION_CODE="$2"
            shift 2
            ;;
        --ko-dir)
            KO_DIR="$2"
            shift 2
            ;;
        --kmi)
            KMI_FILTER="$2"
            shift 2
            ;;
        --ddk-release)
            DDK_RELEASE="$2"
            shift 2
            ;;
        --skip-ko)
            SKIP_KO=1
            shift
            ;;
        --force-ko)
            FORCE_KO=1
            shift
            ;;
        --prune-images)
            PRUNE_IMAGES=1
            shift
            ;;
        -h|--help)
            cat <<'EOF'
Usage: build.sh [options]
  --release | --debug         Cargo build profile (default: release)
  --version <ver>             Override module.prop version
  --version-code <code>       Override module.prop versionCode
  --ko-dir <dir>              Directory for prebuilt/output .ko files (default: prebuilt/ko)
  --kmi <kmi1,kmi2,...>       Build only specified KMIs (default: all 9 GKI KMIs)
  --ddk-release <tag>         DDK image release tag (default: 20261202)
  --skip-ko                   Skip container LKM compilation; bundle existing .ko in --ko-dir
  --force-ko                  Force rebuild of all selected .ko files even if up-to-date
  --prune-images              Remove newly pulled ddk-min images after compiling each KMI
EOF
            exit 0
            ;;
        *)
            echo "Unknown argument: $1" >&2
            exit 1
            ;;
    esac
done

if [ -z "$VERSION" ]; then
    VERSION="$(awk -F= '$1=="version"{print $2}' "$ROOT_DIR/module/module.prop")"
fi
if [ -z "$VERSION_CODE" ]; then
    VERSION_CODE="$(awk -F= '$1=="versionCode"{print $2}' "$ROOT_DIR/module/module.prop")"
fi

detect_container_runtime() {
    if command -v podman >/dev/null 2>&1; then
        echo "podman"
    elif command -v docker >/dev/null 2>&1; then
        echo "docker"
    else
        echo ""
    fi
}

ko_needs_rebuild() {
    local ko_file="$1"
    if [ "$FORCE_KO" -eq 1 ] || [ ! -f "$ko_file" ]; then
        return 0
    fi
    for src in "$ROOT_DIR/ko/ksu_mgr_switch.c" "$ROOT_DIR/ko/Kbuild" "$ROOT_DIR/ko/Makefile"; do
        if [ "$src" -nt "$ko_file" ]; then
            return 0
        fi
    done
    return 1
}

build_companion_lkms() {
    local -a kmis=()
    if [ -n "$KMI_FILTER" ]; then
        IFS=',' read -r -a kmis <<< "$KMI_FILTER"
    else
        kmis=("${DEFAULT_KMIS[@]}")
    fi

    mkdir -p "$KO_DIR"

    local -a missing=()
    for kmi in "${kmis[@]}"; do
        if ko_needs_rebuild "$KO_DIR/ksu_mgr_switch-${kmi}.ko"; then
            missing+=("$kmi")
        fi
    done

    if [ "${#missing[@]}" -eq 0 ]; then
        echo "==> [0/4] Companion LKMs in $KO_DIR are up-to-date (${#kmis[@]} KMIs)"
        return 0
    fi

    local runtime
    runtime="$(detect_container_runtime)"
    if [ -z "$runtime" ]; then
        echo "Error: podman or docker is required to build companion LKMs (missing: ${missing[*]}). Pass --skip-ko to build without LKMs." >&2
        exit 1
    fi

    echo "==> [0/4] Building ${#missing[@]} companion LKM(s) via $runtime: ${missing[*]}"
    for kmi in "${missing[@]}"; do
        local full_img="ghcr.io/ylarod/ddk:${kmi}-${DDK_RELEASE}"
        local min_img="ghcr.io/ylarod/ddk-min:${kmi}-${DDK_RELEASE}"
        local img=""
        local pulled=0

        if "$runtime" image inspect "$full_img" >/dev/null 2>&1; then
            img="$full_img"
        elif "$runtime" image inspect "$min_img" >/dev/null 2>&1; then
            img="$min_img"
        else
            img="$min_img"
            echo "  -> Pulling $img"
            "$runtime" pull -q "$img"
            pulled=1
        fi

        echo "  -> Compiling ksu_mgr_switch-${kmi}.ko ($img)"
        "$runtime" run --rm \
            -v "$ROOT_DIR/ko:/src:ro" \
            -v "$KO_DIR:/out" \
            "$img" \
            bash -lc "
                set -euo pipefail
                cp -a /src /tmp/ko
                cd /tmp/ko
                CC=clang make
                llvm-strip -d ksu_mgr_switch.ko
                cp ksu_mgr_switch.ko /out/ksu_mgr_switch-${kmi}.ko
            "

        if [ "$PRUNE_IMAGES" -eq 1 ] && [ "$pulled" -eq 1 ]; then
            "$runtime" rmi -f "$img" >/dev/null 2>&1 || true
        fi
    done
}

# Resolve Android SDK & NDK portably (local dev & GitHub Actions).
ANDROID_SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/android-sdk}}"
if [ ! -d "$ANDROID_SDK" ]; then
    echo "Android SDK not found (checked ANDROID_HOME, ANDROID_SDK_ROOT, \$HOME/android-sdk)" >&2
    exit 1
fi
export ANDROID_HOME="$ANDROID_SDK"

NDK_DIR="${ANDROID_NDK_HOME:-${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_ROOT:-}}}"
if [ -z "$NDK_DIR" ] || [ ! -d "$NDK_DIR" ]; then
    NDK_DIR="$(python3 - "$ANDROID_SDK/ndk" <<'PY'
import os, sys
root = sys.argv[1]
if os.path.isdir(root):
    dirs = [os.path.join(root, d) for d in os.listdir(root) if os.path.isdir(os.path.join(root, d))]
    if dirs:
        dirs.sort()
        print(dirs[-1])
PY
)"
fi
if [ -z "$NDK_DIR" ] || [ ! -d "$NDK_DIR" ]; then
    echo "Android NDK not found (checked ANDROID_NDK_HOME, ANDROID_NDK_LATEST_HOME, \$ANDROID_HOME/ndk)" >&2
    exit 1
fi

TOOLCHAIN_BIN="$NDK_DIR/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CC_aarch64_linux_android="$TOOLCHAIN_BIN/aarch64-linux-android28-clang"
export AR_aarch64_linux_android="$TOOLCHAIN_BIN/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CC_aarch64_linux_android"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_AR="$AR_aarch64_linux_android"

if [ ! -x "$CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER" ]; then
    echo "NDK linker not executable: $CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER" >&2
    exit 1
fi

if [ "$SKIP_KO" -eq 0 ]; then
    build_companion_lkms
fi

STAGE_DIR="$DIST_DIR/stage-$PROFILE"
OUT_ZIP="$DIST_DIR/ksuswitch-${VERSION}-${PROFILE}-arm64.zip"

rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR/bin"

echo "==> [1/4] Cross-compiling Rust CLI ($PROFILE, aarch64-linux-android)"
cd "$ROOT_DIR"
CARGO_ARGS=(build --locked --target aarch64-linux-android -p ksuswitch)
if [ "$PROFILE" = "release" ]; then
    CARGO_ARGS+=(--release)
fi
cargo "${CARGO_ARGS[@]}"

TARGET_OUT="${CARGO_TARGET_DIR:-$ROOT_DIR/target}/aarch64-linux-android/$PROFILE"
install -Dm755 "$TARGET_OUT/ksuswitch" "$STAGE_DIR/bin/ksuswitch"

echo "==> [2/4] Building WebUI with Bun"
(
    cd "$ROOT_DIR/webui"
    bun install --frozen-lockfile
    bun run build
)
cp -R "$ROOT_DIR/webui/dist" "$STAGE_DIR/webroot"

echo "==> [3/4] Staging module files and generating SHA-256 checksums"
cp -R "$ROOT_DIR/module/." "$STAGE_DIR/"

if [ -d "$KO_DIR" ] && compgen -G "$KO_DIR/*.ko" >/dev/null; then
    mkdir -p "$STAGE_DIR/ko"
    cp "$KO_DIR"/*.ko "$STAGE_DIR/ko/"
    echo "Bundled companion LKMs from $KO_DIR:"
    ls -lh "$STAGE_DIR/ko/"
fi

# Stamp version & versionCode into staged module.prop
python3 - "$STAGE_DIR/module.prop" "$VERSION" "$VERSION_CODE" <<'PY'
import sys
path, ver, code = sys.argv[1], sys.argv[2], sys.argv[3]
lines = []
with open(path, "r", encoding="utf-8") as f:
    for line in f:
        if line.startswith("version="):
            lines.append(f"version={ver}\n")
        elif line.startswith("versionCode="):
            lines.append(f"versionCode={code}\n")
        else:
            lines.append(line)
with open(path, "w", encoding="utf-8") as f:
    f.writelines(lines)
PY

chmod 0755 "$STAGE_DIR/bin/ksuswitch" "$STAGE_DIR"/*.sh

# Build canonical file inventory and per-file SHA-256 sidecars (for verify.sh)
python3 - "$STAGE_DIR" <<'PY'
import hashlib, os, sys
root = sys.argv[1]
files = []
for dirpath, _, filenames in os.walk(root):
    for fn in filenames:
        if fn == "files.list" or fn.endswith(".sha256"):
            continue
        rel = os.path.relpath(os.path.join(dirpath, fn), root).replace(os.sep, "/")
        files.append(rel)
files.sort()

def sha256_file(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()

list_path = os.path.join(root, "files.list")
with open(list_path, "w", encoding="utf-8", newline="\n") as f:
    for rel in files:
        f.write(rel + "\n")
        with open(os.path.join(root, rel + ".sha256"), "w", encoding="utf-8", newline="\n") as hf:
            hf.write(sha256_file(os.path.join(root, rel)) + "\n")

with open(list_path + ".sha256", "w", encoding="utf-8", newline="\n") as hf:
    hf.write(sha256_file(list_path) + "\n")
PY

echo "==> [4/4] Packaging KernelSU module ZIP"
rm -f "$OUT_ZIP" "${OUT_ZIP}.sha256"
(cd "$STAGE_DIR" && zip -q -r9 "$OUT_ZIP" .)
(cd "$DIST_DIR" && sha256sum "$(basename "$OUT_ZIP")" > "$(basename "${OUT_ZIP}.sha256")")

echo "==> Done: $OUT_ZIP"
ls -lh "$OUT_ZIP" "${OUT_ZIP}.sha256"
cat "${OUT_ZIP}.sha256"
