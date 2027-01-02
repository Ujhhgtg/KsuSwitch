#!/system/bin/sh
MODDIR="${0%/*}"
DATA_DIR="/data/adb/ksuswitch"

if [ "$1" = "--wait" ]; then
    {
        echo "$$"
        cat /proc/sys/kernel/random/boot_id
    } > "$DATA_DIR/service.lock"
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
    exit 0
fi

mkdir -p "$DATA_DIR"
chmod 0700 "$DATA_DIR"
sh "$MODDIR/emulated-soft-reboot.sh" || exit 1
/system/bin/sh "$MODDIR/service.sh" --wait >/dev/null 2>&1 &
