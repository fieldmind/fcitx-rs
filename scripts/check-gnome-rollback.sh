#!/usr/bin/env bash
# Run after uninstall-user.sh and a fresh GNOME Wayland login.
set -euo pipefail
cd "$(dirname "$0")/.."
fail() { echo "check-gnome-rollback: $*" >&2; exit 1; }
case ":${XDG_CURRENT_DESKTOP:-}:" in
    *:GNOME:*) ;;
    *) fail 'GNOME desktop required' ;;
esac
[ "${XDG_SESSION_TYPE:-}" = wayland ] || fail 'Wayland login required'
prefix="$HOME/.local/share/fcitx-rs"
[ ! -e "$prefix" ] || fail 'user-local release is still installed'
[ ! -e "$HOME/.config/environment.d/60-fcitx-rs.conf" ] || \
    fail 'fcitx-rs environment registration remains'
[ ! -e "$HOME/.config/autostart/fcitx-rs.desktop" ] || \
    fail 'fcitx-rs autostart entry remains'
[ ! -e "$HOME/.local/share/applications/org.fcitx.FcitxSettings.desktop" ] || \
    fail 'fcitx-rs settings launcher remains'
[ "$(gsettings get org.gnome.desktop.interface gtk-im-module)" != "'fcitx-rs'" ] || \
    fail 'GNOME still selects fcitx-rs'
check_environment() {
    local label=$1 content=$2
    if grep -Eq '^GTK_(PATH|IM_MODULE|IM_MODULE_FILE)=.*fcitx-rs' <<<"$content"; then
        fail "$label still exports fcitx-rs"
    fi
}
check_environment 'this process' "$(env)"
manager_env=$(systemctl --user show-environment) || fail 'systemd user manager unavailable'
check_environment 'user manager' "$manager_env"
shell_pid=$(busctl --user list | awk '$1 == "org.gnome.Shell" {print $2; exit}')
[[ $shell_pid =~ ^[0-9]+$ ]] || fail 'GNOME Shell process not found'
shell_env=$(tr '\0' '\n' <"/proc/$shell_pid/environ")
check_environment 'GNOME Shell' "$shell_env"
[ ! -e "${XDG_RUNTIME_DIR:?}/fcitx-rs/socket" ] || fail 'daemon socket remains advertised'
mkdir -p target/tmp/gnome-rollback
cc tests/native-wayland-entry.c -o target/tmp/gnome-rollback/gtk4-entry \
    $(pkg-config --cflags --libs gtk4)
cc tests/gtk3-wayland-entry.c -o target/tmp/gnome-rollback/gtk3-entry \
    $(pkg-config --cflags --libs gtk+-3.0)
for family in gtk4 gtk3; do
    printf 'In the %s password field, type safe9 within 30 seconds.\n' "$family"
    env -u GTK_IM_MODULE GDK_BACKEND=wayland \
        FCITX_REJECT_CONTEXT=fcitx-rs FCITX_MANUAL_TEST=1 \
        FCITX_PASSWORD_TEST=1 FCITX_EXPECT_TEXT=safe9 \
        "target/tmp/gnome-rollback/$family-entry"
done
echo 'GNOME Wayland rollback passed: no fcitx-rs activation; GTK4 and GTK3 still type'
