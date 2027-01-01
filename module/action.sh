#!/system/bin/sh
MODDIR="${0%/*}"
echo "KsuSwitch: restoring default manager..."
"$MODDIR/bin/ksuswitch" restore
rc=$?
if [ "$rc" -eq 0 ]; then
    echo "KsuSwitch: default manager restored."
else
    echo "KsuSwitch: restore failed (exit $rc)."
fi
exit "$rc"
