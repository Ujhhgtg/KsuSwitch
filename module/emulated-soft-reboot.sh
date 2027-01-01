#!/system/bin/sh
# KernelSU invokes this stage BEFORE stopping Android during an emulated soft reboot
# (shared 5-second timeout across all modules). We also reuse it from post-fs-data.sh,
# late-load.sh, service.sh, hotinstall.sh, and uninstall.sh so repeated soft reboots,
# late-load runs, and module updates always stop stale watchdogs/waiters and mark any
# unconfirmed trial for rollback while preserving confirmed selections.

MODDIR="${0%/*}"
DATA_DIR="/data/adb/ksuswitch"

stop_by_lock() {
    lockfile="$1"
    [ -f "$lockfile" ] || return 0

    if command -v fuser >/dev/null 2>&1; then
        fuser -k -TERM "$lockfile" 2>/dev/null || true
    fi

    pid="$(head -n 1 "$lockfile" 2>/dev/null)"
    case "$pid" in
        ''|*[!0-9]*) pid="" ;;
    esac
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
        kill -TERM "$pid" 2>/dev/null || true
    fi
}

is_lock_held() {
    lockfile="$1"
    [ -f "$lockfile" ] || return 1
    if command -v fuser >/dev/null 2>&1; then
        fuser -s "$lockfile" 2>/dev/null && return 0
    fi
    pid="$(head -n 1 "$lockfile" 2>/dev/null)"
    case "$pid" in
        ''|*[!0-9]*) return 1 ;;
    esac
    kill -0 "$pid" 2>/dev/null
}

force_kill_by_lock() {
    lockfile="$1"
    [ -f "$lockfile" ] || return 0
    if command -v fuser >/dev/null 2>&1; then
        fuser -k -KILL "$lockfile" 2>/dev/null || true
    fi
    pid="$(head -n 1 "$lockfile" 2>/dev/null)"
    case "$pid" in
        ''|*[!0-9]*) return 0 ;;
    esac
    kill -KILL "$pid" 2>/dev/null || true
}

WATCH_LOCK="$DATA_DIR/watch.lock"
SERVICE_LOCK="$DATA_DIR/service.lock"
MONITOR_LOCK="$DATA_DIR/monitor.lock"

stop_by_lock "$WATCH_LOCK"
stop_by_lock "$SERVICE_LOCK"
stop_by_lock "$MONITOR_LOCK"

# Keep graceful shutdown within 1s because KernelSU shares a 5s deadline across modules.
attempt=0
while is_lock_held "$WATCH_LOCK" || is_lock_held "$SERVICE_LOCK" || is_lock_held "$MONITOR_LOCK"; do
    if [ "$attempt" -ge 10 ]; then
        force_kill_by_lock "$WATCH_LOCK"
        force_kill_by_lock "$SERVICE_LOCK"
        force_kill_by_lock "$MONITOR_LOCK"
        break
    fi
    sleep 0.1
    attempt=$((attempt + 1))
done

rm -f "$WATCH_LOCK" "$SERVICE_LOCK" "$MONITOR_LOCK"

if [ -x "$MODDIR/bin/ksuswitch" ]; then
    "$MODDIR/bin/ksuswitch" prepare >/dev/null 2>&1 || true
fi

exit 0
