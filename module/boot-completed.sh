#!/system/bin/sh
MODDIR="${0%/*}"
DATA_DIR="/data/adb/ksuswitch"

mkdir -p "$DATA_DIR"
chmod 0700 "$DATA_DIR"

exec "$MODDIR/bin/ksuswitch" completed >>"$DATA_DIR/service.log" 2>&1
