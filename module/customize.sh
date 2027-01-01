#!/system/bin/sh
SKIPUNZIP=1

if [ "$ARCH" != "arm64" ]; then
    abort "! KsuSwitch only supports arm64 devices (detected: $ARCH)"
fi
if [ "$API" -lt 28 ]; then
    abort "! KsuSwitch requires Android 9+ (API 28+, detected: $API)"
fi

KS_VERIFY_DIR="$TMPDIR/.ksuswitch_verify"
rm -rf "$KS_VERIFY_DIR"
mkdir -p "$KS_VERIFY_DIR" || abort "! Failed to create temporary verify directory"

unzip -o "$ZIPFILE" "verify.sh" "verify.sh.sha256" -d "$KS_VERIFY_DIR" >/dev/null 2>&1 ||
    abort "! Failed to extract verify.sh"
[ -f "$KS_VERIFY_DIR/verify.sh" ] && [ -f "$KS_VERIFY_DIR/verify.sh.sha256" ] ||
    abort "! Missing verify.sh or verify.sh.sha256"
read -r verify_sh_hash < "$KS_VERIFY_DIR/verify.sh.sha256"
verify_sh_hash="${verify_sh_hash%% *}"
(cd "$KS_VERIFY_DIR" && printf '%s  verify.sh\n' "$verify_sh_hash" | sha256sum -c - >/dev/null 2>&1) ||
    abort "! Failed to verify verify.sh"

. "$KS_VERIFY_DIR/verify.sh"

ks_verify_package

VERSION="$(grep_prop version "$MODPATH/module.prop")"
ui_print "- Installing KsuSwitch ${VERSION:-$MODVER}"
ui_print "- Preserving configuration and trusted signers under /data/adb/ksuswitch"

mkdir -p /data/adb/ksuswitch
chmod 0700 /data/adb/ksuswitch

RELEASE="$(uname -r)"
ui_print "- Kernel release: $RELEASE"
KMI_VER="$(printf '%s\n' "$RELEASE" | sed -n 's/^\([0-9]*\.[0-9]*\)\.[0-9]*-\(android[0-9]*\)-.*/\2-\1/p')"
KMI_GEN="$(printf '%s\n' "$RELEASE" | sed -n 's/^\([0-9]*\.[0-9]*\)\.[0-9]*-\(android[0-9]*\)-\([0-9]*\)-.*/\2-\1-kg\3/p')"

if [ -n "$KMI_VER" ]; then
    ui_print "- Detected GKI KMI: $KMI_VER"
    if [ -n "$KMI_GEN" ] && [ -f "$MODPATH/ko/ksu_mgr_switch-$KMI_GEN.ko" ]; then
        ui_print "- Matched companion LKM: ksu_mgr_switch-$KMI_GEN.ko"
    elif [ -f "$MODPATH/ko/ksu_mgr_switch-$KMI_VER.ko" ]; then
        ui_print "- Matched companion LKM: ksu_mgr_switch-$KMI_VER.ko"
    elif [ -f "$MODPATH/ko/ksu_mgr_switch.ko" ]; then
        ui_print "- Using custom companion LKM: ksu_mgr_switch.ko"
    else
        ui_print "- No bundled companion LKM for $KMI_VER (native backends remain available)"
    fi
else
    ui_print "- Non-GKI kernel detected (native backends or custom ko/ksu_mgr_switch.ko)"
fi

set_perm_recursive "$MODPATH" 0 0 0755 0644
set_perm "$MODPATH/bin/ksuswitch" 0 0 0755
for script in "$MODPATH"/*.sh; do
    [ -f "$script" ] && set_perm "$script" 0 0 0755
done

rm -rf "$KS_VERIFY_DIR"

if [ "$KSU_HAS_HOT_INSTALL" = true ]; then
    export MODULE_HOT_INSTALL_REQUEST=true
    export MODULE_HOT_RUN_SCRIPT=hotinstall.sh
fi
