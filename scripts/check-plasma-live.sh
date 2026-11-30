#!/usr/bin/env bash
# Physical-key acceptance in an installed Plasma Wayland session.
set -euo pipefail
cd "$(dirname "$0")/.."
fail() { echo "check-plasma-live: $*" >&2; exit 1; }
confirm_panel() {
    local family=$1 answer
    read -r -p "$family: did the candidate panel appear beside the caret in every tested field? Type yes: " answer </dev/tty || \
        fail "$family panel position was not confirmed"
    [ "$answer" = yes ] || fail "$family panel position was not confirmed"
    printf '%s: candidate panel beside caret confirmed\n' "$family" \
        >>target/tmp/plasma-live/visual-confirmation.txt
}
case ":${XDG_CURRENT_DESKTOP:-}:" in
    *:KDE:*|*:PLASMA:*) ;;
    *) fail 'Plasma desktop required' ;;
esac
[ "${XDG_SESSION_TYPE:-}" = wayland ] || fail 'Wayland session required'
command -v kreadconfig6 >/dev/null || fail 'kreadconfig6 is required'
prefix="$HOME/.local/share/fcitx-rs"
desktop="$HOME/.local/share/applications/org.fcitx.FcitxKWin.desktop"
[ "$(cat "$prefix/.install-marker" 2>/dev/null)" = 'fcitx-rs user installation v1' ] || fail 'installed release missing'
for program in fcitxd fcitx-kwin fcitx-tray; do
    [ -x "$prefix/bin/$program" ] || fail "installed $program missing"
done
[ -f "$desktop" ] || fail 'KWin launcher missing'
selected=$(kreadconfig6 --file kwinrc --group Wayland --key InputMethod)
[ "$selected" = "$desktop" ] || fail "KWin selected '$selected'; select $desktop in Plasma Virtual Keyboard settings and start a fresh Plasma session"
pointer="${XDG_RUNTIME_DIR:?}/fcitx-rs/socket"
daemon_pid=
check_daemon() {
    local socket pid count
    [ -f "$pointer" ] || fail 'daemon socket pointer missing'
    socket=$(cat "$pointer")
    [ -S "$socket" ] || fail 'daemon socket missing'
    pid=${socket##*_}
    [[ $pid =~ ^[0-9]+$ ]] || fail 'invalid daemon PID'
    [ "$(readlink -f "/proc/$pid/exe" 2>/dev/null)" = "$prefix/bin/fcitxd" ] || fail 'socket owner is not the installed daemon'
    count=$(pgrep -u "$(id -u)" -xc fcitxd || true)
    [ "$count" = 1 ] || fail "expected one daemon, found $count"
    daemon_pid=$pid
}
check_daemon
adapter_count=0
for pid in $(pgrep -u "$(id -u)" -x fcitx-kwin || true); do
    [ "$(readlink -f "/proc/$pid/exe" 2>/dev/null)" = "$prefix/bin/fcitx-kwin" ] || fail "adapter PID $pid is not the installed release"
    adapter_count=$((adapter_count + 1))
done
[ "$adapter_count" = 1 ] || fail "expected one KWin adapter, found $adapter_count"

for package in gtk4 gtk+-3.0 Qt6Widgets; do
    pkg-config --exists "$package" || fail "$package development files are required to build the test fields"
done
mkdir -p target/tmp/plasma-live
: >target/tmp/plasma-live/visual-confirmation.txt
cc -std=c11 -Wall -Wextra -Werror tests/native-wayland-entry.c \
    $(pkg-config --cflags --libs gtk4) -o target/tmp/plasma-live/gtk4-entry
cc -std=c11 -Wall -Wextra -Werror tests/gtk3-wayland-entry.c \
    $(pkg-config --cflags --libs gtk+-3.0) -o target/tmp/plasma-live/gtk3-entry
c++ -std=c++17 -fPIC -Wall -Wextra -Werror tests/kwin-qt-entry.cpp \
    $(pkg-config --cflags --libs Qt6Widgets) -o target/tmp/plasma-live/qt-entry

printf 'Qt: type shi, in the field using the physical keyboard. Check that the candidate panel appears beside the caret.\n'
env QT_QPA_PLATFORM=wayland FCITX_MANUAL_TEST=1 \
    target/tmp/plasma-live/qt-entry
confirm_panel Qt
printf 'Qt engine switch: press Ctrl+Space, type a, press Ctrl+Space again, then type shi,. The field should read a是，.\n'
env QT_QPA_PLATFORM=wayland FCITX_MANUAL_TEST=1 FCITX_EXPECT_QT_TEXT='a是，' \
    target/tmp/plasma-live/qt-entry
for family in gtk4 gtk3; do
    printf '%s: type shi, in the first field, click the second field, then type shi, again. Check panel placement in both fields.\n' "$family"
    env -u GTK_IM_MODULE GDK_BACKEND=wayland FCITX_EXPECT_CONTEXT=wayland \
        FCITX_MANUAL_TEST=1 FCITX_FOCUS_TEST=1 FCITX_CHECK_PREEDIT=1 \
        FCITX_EXPECT_TEXT='是，' "target/tmp/plasma-live/$family-entry"
    confirm_panel "$family"
done

output=target/tmp/plasma-live/gtk4-restart.out
error=target/tmp/plasma-live/gtk4-restart.err
app_pid=
cleanup() {
    [ -z "$app_pid" ] || kill "$app_pid" 2>/dev/null || true
    [ -f "$pointer" ] || scripts/activate-user.sh >/dev/null 2>&1 || true
}
trap cleanup EXIT
printf 'GTK4 restart: type shi, once and wait; after the restart prompt, type shi, again in the same field.\n'
env -u GTK_IM_MODULE GDK_BACKEND=wayland FCITX_EXPECT_CONTEXT=wayland \
    FCITX_MANUAL_TEST=1 FCITX_RESTART_TEST=1 FCITX_CHECK_PREEDIT=1 \
    FCITX_EXPECT_TEXT='是，是，' target/tmp/plasma-live/gtk4-entry >"$output" 2>"$error" &
app_pid=$!
for attempt in {1..300}; do
    grep -q '^FIRST_COMMIT_READY$' "$output" && break
    kill -0 "$app_pid" 2>/dev/null || break
    sleep 0.1
done
grep -q '^FIRST_COMMIT_READY$' "$output" || { cat "$output" "$error" >&2; fail 'first GTK4 commit was not observed'; }
kill -TERM "$daemon_pid"
for attempt in {1..50}; do
    [ ! -f "$pointer" ] && break
    sleep 0.1
done
[ ! -f "$pointer" ] || fail 'daemon did not stop'
scripts/activate-user.sh >/dev/null
check_daemon
printf 'Daemon restarted. Type shi, again in the GTK4 field now.\n'
wait "$app_pid" || { cat "$output" "$error" >&2; fail 'same-field restart typing failed'; }
app_pid=
cat "$output"
echo 'Plasma physical-key Qt/GTK typing, visible panel placement, engine switch, focus, and daemon restart checks passed.'
