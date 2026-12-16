#!/bin/bash
# Installs cc3dsfs Revamped on a Linux desktop (X11 or Wayland): the
# program, a menu entry with its icon, and USB permissions so the capture
# boards can be opened without root.
#
# Everything is named cc3dsfs-revamped (command, menu entry, settings in
# ~/.config/cc3dsfs-revamped), so it sits alongside the original cc3dsfs.
#
# Usage (from a clone of the repo, or an extracted release archive):
#   sudo ./linux/install.sh              build (if needed) and install to /usr/local
#   sudo ./linux/install.sh --uninstall  remove it again
#
# Settings in ~/.config/cc3dsfs-revamped and screenshots in
# ~/Pictures/cc3dsfs are never touched.
set -euo pipefail

LINUX_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_DIR="$(dirname "$LINUX_DIR")"
PREFIX=/usr/local
NAME=cc3dsfs-revamped
RULES=/etc/udev/rules.d/70-$NAME.rules
UNINSTALL=0

for arg in "$@"; do
    case "$arg" in
        --uninstall) UNINSTALL=1 ;;
        --prefix=*) PREFIX="${arg#--prefix=}" ;;
        *) echo "Unknown option: $arg" >&2; exit 1 ;;
    esac
done

if [ "$(id -u)" -ne 0 ]; then
    echo "Run this with sudo: sudo $0 $*" >&2
    exit 1
fi

log() { echo "==> $*"; }

refresh_desktop() {
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" || true
}

reload_udev() {
    udevadm control --reload-rules
    udevadm trigger --subsystem-match=usb --action=change
}

# Earlier versions of this script installed under the original's name
# (cc3dsfs), hiding an installed original cc3dsfs. Remove those files, but
# only where they are this script's own.
remove_old_names() {
    local old_rules=/etc/udev/rules.d/70-cc3dsfs.rules
    if [ -e "$old_rules" ] && grep -q "linux/install.sh" "$old_rules"; then
        rm -f "$old_rules"
    fi
    local old_desktop="$PREFIX/share/applications/cc3dsfs.desktop"
    if [ -e "$old_desktop" ] && grep -q "^GenericName=Capture Board Viewer" "$old_desktop"; then
        rm -f "$old_desktop" "$PREFIX/share/icons/hicolor/256x256/apps/cc3dsfs.png"
        # Only ever installed together with that menu entry.
        rm -f "$PREFIX/bin/cc3dsfs"
    fi
}

if [ "$UNINSTALL" -eq 1 ]; then
    log "Removing cc3dsfs Revamped from $PREFIX"
    rm -f "$PREFIX/bin/$NAME" "$PREFIX/share/applications/$NAME.desktop" \
        "$PREFIX/share/icons/hicolor/256x256/apps/$NAME.png" "$RULES"
    remove_old_names
    reload_udev
    refresh_desktop
    log "Done. Your settings (~/.config/$NAME) were kept."
    exit 0
fi

# Use a prebuilt binary next to this script (release archive), otherwise build.
BINARY=""
if [ -x "$LINUX_DIR/cc3dsfs" ]; then
    BINARY="$LINUX_DIR/cc3dsfs"
    log "Using the prebuilt binary $BINARY"
elif [ -x "$REPO_DIR/target/release/cc3dsfs" ] && [ "${REBUILD:-0}" != 1 ]; then
    BINARY="$REPO_DIR/target/release/cc3dsfs"
    log "Using the already built $BINARY (set REBUILD=1 to build again)"
else
    BUILD_USER="${SUDO_USER:-root}"
    CARGO="$(sudo -u "$BUILD_USER" -H bash -lc 'command -v cargo || echo "$HOME/.cargo/bin/cargo"')"
    if [ ! -x "$CARGO" ]; then
        echo "No prebuilt binary and no Rust toolchain found." >&2
        echo "Install Rust from https://rustup.rs and the build dependencies listed in README.md, then run this again." >&2
        exit 1
    fi
    log "Building cc3dsfs as $BUILD_USER (this takes a few minutes)"
    sudo -u "$BUILD_USER" -H bash -c "cd '$REPO_DIR' && '$CARGO' build --release"
    BINARY="$REPO_DIR/target/release/cc3dsfs"
fi

# The icon is next to this script in a release archive, in assets/ in the repo.
ICON="$LINUX_DIR/$NAME.png"
[ -e "$ICON" ] || ICON="$REPO_DIR/assets/icon.png"

remove_old_names
log "Installing cc3dsfs Revamped to $PREFIX"
install -Dm 0755 "$BINARY" "$PREFIX/bin/$NAME"
install -Dm 0644 "$LINUX_DIR/$NAME.desktop" "$PREFIX/share/applications/$NAME.desktop"
install -Dm 0644 "$ICON" "$PREFIX/share/icons/hicolor/256x256/apps/$NAME.png"
refresh_desktop

log "Installing USB permissions for the capture boards ($RULES)"
install -Dm 0644 "$LINUX_DIR/70-$NAME.rules" "$RULES"
reload_udev

cat <<DONE

cc3dsfs Revamped installed. Start it from the application menu, or run: $NAME
If a board was already plugged in, unplug it and plug it back in.
Remove it with: sudo $0 --uninstall
DONE
