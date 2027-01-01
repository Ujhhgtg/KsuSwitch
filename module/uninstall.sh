#!/system/bin/sh
MODDIR="${0%/*}"
DATA_DIR="/data/adb/ksuswitch"

sh "$MODDIR/emulated-soft-reboot.sh"
if [ -x "$MODDIR/bin/ksuswitch" ]; then
    "$MODDIR/bin/ksuswitch" uninstall >/dev/null 2>&1 || true
fi
rm -rf "$DATA_DIR"
