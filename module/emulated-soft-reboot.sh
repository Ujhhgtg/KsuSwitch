#!/system/bin/sh
# KernelSU invokes this stage BEFORE stopping Android during an emulated soft reboot
# (shared 5-second timeout across all modules). We also reuse it from post-fs-data.sh,
# late-load.sh, service.sh, hotinstall.sh, and uninstall.sh so repeated soft reboots,
# late-load runs, and module updates always stop stale watchdogs/waiters and mark any
# unconfirmed trial for rollback while preserving confirmed selections.

MODDIR="${0%/*}"
DATA_DIR="/data/adb/ksuswitch"

BOOT_ID="$(cat /proc/sys/kernel/random/boot_id)" || exit 1

# A PID may belong to a different process after a crash or reboot. For
# legacy PID-only files also require the matching KsuSwitch command line.
lock_owner() {
    lockfile="$DATA_DIR/$1.lock"
    [ -f "$lockfile" ] || return 1
    {
        read -r pid || return 1
        read -r boot || boot=""
    } < "$lockfile"
    case "$pid" in
        ''|*[!0-9]*) return 1 ;;
    esac
    [ "$pid" -gt 1 ] || return 1
    [ -z "$boot" ] || [ "$boot" = "$BOOT_ID" ] || return 1
    args="$(tr '\000' ' ' 2>/dev/null < "/proc/$pid/cmdline")" || return 1
    case "$1:$args" in
        "watch:$MODDIR/bin/ksuswitch watch "*|"monitor:$MODDIR/bin/ksuswitch monitor ") return 0 ;;
        "service:/system/bin/sh $MODDIR/service.sh --wait ") return 0 ;;
        "service:/system/bin/sh -c "*" _ $DATA_DIR $MODDIR ") return 0 ;;
        *) return 1 ;;
    esac
}

signal_workers() {
    for worker in watch service monitor; do
        if lock_owner "$worker"; then
            kill "-$1" "$pid" 2>/dev/null || true
        fi
    done
}

signal_workers TERM
attempt=0
while lock_owner watch || lock_owner service || lock_owner monitor; do
    if [ "$attempt" -ge 10 ]; then
        signal_workers KILL
        break
    fi
    sleep 0.1
    attempt=$((attempt + 1))
done

rm -f "$DATA_DIR/watch.lock" "$DATA_DIR/service.lock" "$DATA_DIR/monitor.lock"

if [ -x "$MODDIR/bin/ksuswitch" ]; then
    "$MODDIR/bin/ksuswitch" prepare >/dev/null 2>&1 || true
fi

exit 0
