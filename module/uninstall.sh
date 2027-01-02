#!/system/bin/sh
MODDIR="${0%/*}"
sh "$MODDIR/emulated-soft-reboot.sh" || exit 1
# The CLI removes the state directory only after a successful restore.
exec "$MODDIR/bin/ksuswitch" uninstall
