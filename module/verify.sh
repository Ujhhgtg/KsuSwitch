#!/system/bin/sh
# Verified package extraction for KsuSwitch (aligned with KsuPrompt verify.sh).

abort_verify() {
    ui_print "*********************************************************"
    ui_print "! $1"
    ui_print "! This ZIP may be corrupted; please re-download and retry"
    abort    "*********************************************************"
}

ks_verify_path() {
    case "$1" in
        ''|/*|*/|*//*|*[!A-Za-z0-9_./+-]*|*.sha256)
            abort_verify "Invalid package file name: $1" ;;
    esac
    case "/$1/" in
        */../*|*/./*)
            abort_verify "Invalid package file name: $1" ;;
    esac
}

# extract <zip> <relative-file> <target-dir>
extract() {
    verify_zip="$1"
    verify_file="$2"
    verify_dir="$3"
    ks_verify_path "$verify_file"
    verify_path="$verify_dir/$verify_file"
    verify_hash_path="$KS_VERIFY_DIR/hashes/$verify_file.sha256"

    unzip -o "$verify_zip" "$verify_file" -d "$verify_dir" >/dev/null 2>&1 ||
        abort_verify "Unable to extract $verify_file"
    if [ ! -f "$verify_path" ] || [ -L "$verify_path" ]; then
        abort_verify "Missing package file: $verify_file"
    fi

    unzip -o "$verify_zip" "$verify_file.sha256" -d "$KS_VERIFY_DIR/hashes" >/dev/null 2>&1 ||
        abort_verify "Unable to extract $verify_file.sha256"
    if [ ! -f "$verify_hash_path" ] || [ -L "$verify_hash_path" ]; then
        abort_verify "Missing checksum: $verify_file"
    fi

    read -r verify_hash < "$verify_hash_path"
    verify_hash="${verify_hash%% *}"
    [ "${#verify_hash}" -eq 64 ] || abort_verify "Invalid checksum length for $verify_file"
    case "$verify_hash" in
        *[!0-9a-f]*) abort_verify "Invalid checksum hex for $verify_file" ;;
    esac

    (cd "$verify_dir" && printf '%s  %s\n' "$verify_hash" "$verify_file" | sha256sum -c - >/dev/null 2>&1) ||
        abort_verify "Failed to verify $verify_file"
}

ks_verify_package() {
    ui_print "- Verifying package integrity (SHA-256)"
    mkdir -p "$KS_VERIFY_DIR/hashes" || abort_verify "Cannot create verify directory"

    extract "$ZIPFILE" "files.list" "$KS_VERIFY_DIR"
    [ -s "$KS_VERIFY_DIR/files.list" ] || abort_verify "Empty files.list"

    while IFS= read -r package_file || [ -n "$package_file" ]; do
        [ -n "$package_file" ] || continue
        case "$package_file" in
            files.list)
                abort_verify "Invalid files.list entry" ;;
            customize.sh|verify.sh)
                extract "$ZIPFILE" "$package_file" "$KS_VERIFY_DIR" ;;
            *)
                extract "$ZIPFILE" "$package_file" "$MODPATH" ;;
        esac
    done < "$KS_VERIFY_DIR/files.list"

    ui_print "- All package files verified"
}
