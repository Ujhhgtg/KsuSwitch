#!/system/bin/sh
# Runs during `ksud late-load` before `service.sh`.
# Clean any stale watchdog/waiter and mark unfinished trials for rollback so `service.sh`
# replays cleanly right away.
MODDIR="${0%/*}"
exec sh "$MODDIR/emulated-soft-reboot.sh"
