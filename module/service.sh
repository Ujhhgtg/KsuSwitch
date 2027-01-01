#!/system/bin/sh
MODDIR="${0%/*}"
DATA_DIR="/data/adb/ksuswitch"

mkdir -p "$DATA_DIR"
chmod 0700 "$DATA_DIR"

# Guarantee clean slate even if service.sh is replayed directly or after late-load / soft reboot.
sh "$MODDIR/emulated-soft-reboot.sh"

# Launch in a fresh shell so `$$` is the actual background waiter PID (POSIX subshell `$$` is parent).
/system/bin/sh -c '
    DATA_DIR="$1"
    MODDIR="$2"
    echo "$$" > "$DATA_DIR/service.lock"
    i=0
    while [ "$i" -lt 60 ]; do
        if /system/bin/cmd package list packages --user 0 >/dev/null 2>&1; then
            break
        fi
        sleep 1
        i=$((i + 1))
    done
    "$MODDIR/bin/ksuswitch" resume >>"$DATA_DIR/service.log" 2>&1
    rm -f "$DATA_DIR/service.lock"
' _ "$DATA_DIR" "$MODDIR" >/dev/null 2>&1 &
