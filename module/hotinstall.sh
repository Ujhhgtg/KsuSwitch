#!/system/bin/sh
MODDIR="${0%/*}"
DATA_DIR="/data/adb/ksuswitch"

mkdir -p "$DATA_DIR"
chmod 0700 "$DATA_DIR"

# Hot-install runs on an already-booted device; clean stale watchdogs and verify/replay immediately.
sh "$MODDIR/emulated-soft-reboot.sh"
exec "$MODDIR/bin/ksuswitch" completed >>"$DATA_DIR/service.log" 2>&1
