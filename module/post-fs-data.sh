#!/system/bin/sh
# Runs at boot and during KernelSU emulated soft reboot while Android (zygote) is stopped.
# Guard with `! -S /dev/socket/zygote` so a slow concurrent soft-reboot replay never kills
# freshly-started processes after Android has already started.
MODDIR="${0%/*}"
if [ ! -S "/dev/socket/zygote" ]; then
    exec sh "$MODDIR/emulated-soft-reboot.sh"
fi
exit 0
