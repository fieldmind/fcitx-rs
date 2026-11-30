#!/usr/bin/env bash
# Physical-key acceptance on GNOME Wayland using the installed release.
set -euo pipefail
cd "$(dirname "$0")/.."
pointer_only=0
shift_only=0
keyboard_only=0
focus_only=0
select_only=0
if [ "${1:-}" = --live ] && [ "${2:-}" = --pointer ] && [ "$#" -eq 2 ]; then
    pointer_only=1
    set -- --live
elif [ "${1:-}" = --live ] && [ "${2:-}" = --shift ] && [ "$#" -eq 2 ]; then
    shift_only=1
    set -- --live
elif [ "${1:-}" = --live ] && [ "${2:-}" = --keyboard ] && [ "$#" -eq 2 ]; then
    keyboard_only=1
    set -- --live
elif [ "${1:-}" = --live ] && [ "${2:-}" = --focus ] && [ "$#" -eq 2 ]; then
    focus_only=1
    set -- --live
elif [ "${1:-}" = --live ] && [ "${2:-}" = --select ] && [ "$#" -eq 2 ]; then
    select_only=1
    set -- --live
elif [ "$#" -gt 1 ]; then
    echo 'usage: check-gnome-wayland-manual.sh [--live [--keyboard|--pointer|--shift|--focus|--select]]' >&2
    exit 2
fi
case ":${XDG_CURRENT_DESKTOP:-}:" in
    *GNOME*) ;;
    *) echo 'GNOME desktop required' >&2; exit 2 ;;
esac
[ "${XDG_SESSION_TYPE:-}" = wayland ] || { echo 'Wayland session required' >&2; exit 2; }
if [ -f "$HOME/.local/share/fcitx-rs/.install-marker" ]; then
    prefix="$HOME/.local/share/fcitx-rs"
    activation="$prefix/scripts/activate-user.sh"
else
    prefix=/usr/lib/fcitx-rs
    activation="$prefix/scripts/activate-system.sh"
fi
[ -x "$prefix/bin/fcitxd" ] || { echo 'installed release daemon missing' >&2; exit 2; }
[ -f "$prefix/gtk4/4.0.0/linux/immodules/libfcitx_gtk4.so" ] || { echo 'installed GTK4 module missing' >&2; exit 2; }
[ -f "$prefix/gtk3/3.0.0/linux/immodules/libfcitx_gtk3.so" ] || { echo 'installed GTK3 module missing' >&2; exit 2; }
original_runtime="${XDG_RUNTIME_DIR:?}"
case "${WAYLAND_DISPLAY:?}" in
    /*) original_wayland="$WAYLAND_DISPLAY" ;;
    *) original_wayland="$original_runtime/$WAYLAND_DISPLAY" ;;
esac
mkdir -p target/tmp/gnome-wayland-manual
root=$(mktemp -d "$PWD/target/tmp/gnome-wayland-manual/session.XXXXXX")
confirm_visual() {
    local label=$1 question=$2 answer
    read -r -p "$question Type yes: " answer </dev/tty || {
        echo "$label was not visually confirmed" >&2
        return 1
    }
    [ "$answer" = yes ] || {
        echo "$label was not visually confirmed" >&2
        return 1
    }
    printf '%s confirmed\n' "$label" >>"$root/visual-confirmation.txt"
}
pointer="${XDG_RUNTIME_DIR:?}/fcitx-rs/socket"
app_pid=
monitor_pid=
select_daemon_pid=
select_runtime=
original_engine=
if [ "${1:-}" = '--live' ]; then
    scripts/check-live-session.sh --current
    # The launching terminal may retain checkout-local paths. Run test
    # fields with the environment ordinary user-manager apps inherit.
    manager_environment=$(systemctl --user show-environment)
    mapfile -t manager_env <<<"$manager_environment"
    app_env=(env -i "${manager_env[@]}" GDK_BACKEND=wayland)
    cleanup() {
        [ -z "$app_pid" ] || kill "$app_pid" 2>/dev/null || true
        [ -z "$monitor_pid" ] || kill "$monitor_pid" 2>/dev/null || true
        [ -z "$select_daemon_pid" ] || kill "$select_daemon_pid" 2>/dev/null || true
        [ -z "$select_runtime" ] || rm -rf -- "$select_runtime"
        # A failed restart must not leave the user's desktop without its IM.
        if [ ! -f "$pointer" ]; then
            "$activation" >"$root/recovery.out" 2>"$root/recovery.err" || true
        fi
        if [ -n "$original_engine" ]; then
            "$prefix/bin/fcitxd" engine "$original_engine" >/dev/null 2>&1 || true
        fi
    }
    trap cleanup EXIT
else
    [ -z "${1:-}" ] || { echo 'usage: check-gnome-wayland-manual.sh [--live]' >&2; exit 2; }
    mkdir -p "$root/runtime"
    chmod 700 "$root/runtime"
    printf 'version = 1\n' >"$root/config.toml"
    export XDG_RUNTIME_DIR="$root/runtime"
    export WAYLAND_DISPLAY="$original_wayland"
    export FCITX_RS_CONFIG="$root/config.toml"
    export GTK_PATH="$prefix/gtk4:$prefix/gtk3"
    export GTK_IM_MODULE_FILE="$prefix/gtk3/3.0.0/immodules.cache"
    export GTK_IM_MODULE=fcitx-rs
    pointer="$XDG_RUNTIME_DIR/fcitx-rs/socket"
    "$prefix/bin/fcitxd" run >"$root/daemon.out" 2>"$root/daemon.err" &
    daemon_pid=$!
    cleanup() {
        [ -z "$app_pid" ] || kill "$app_pid" 2>/dev/null || true
        [ -z "$monitor_pid" ] || kill "$monitor_pid" 2>/dev/null || true
        kill "$daemon_pid" 2>/dev/null || true
        [ -z "$app_pid" ] || wait "$app_pid" 2>/dev/null || true
        wait "$daemon_pid" 2>/dev/null || true
    }
    trap cleanup EXIT
    for attempt in {1..30}; do
        [ -e "$root/runtime/fcitx-rs/socket" ] && break
        sleep 0.1
    done
    [ -e "$root/runtime/fcitx-rs/socket" ] || { cat "$root/daemon.err" >&2; exit 1; }
    app_env=(env GDK_BACKEND=wayland)
fi
restart_daemon() {
    local old_socket old_pid
    old_socket=$(cat "$pointer")
    old_pid=${old_socket##*_}
    [[ $old_pid =~ ^[0-9]+$ ]] || { echo 'invalid daemon PID' >&2; return 1; }
    [ "$(readlink -f "/proc/$old_pid/exe" 2>/dev/null)" = "$prefix/bin/fcitxd" ] || {
        echo 'refusing to stop a daemon outside the installed release' >&2
        return 1
    }
    kill -TERM "$old_pid"
    for attempt in {1..30}; do
        [ ! -f "$pointer" ] && break
        sleep 0.1
    done
    [ ! -f "$pointer" ] || { echo 'old daemon did not stop' >&2; return 1; }
    if [ "${1:-}" = '--live' ]; then
        "$activation" >"$root/restart.out" 2>"$root/restart.err" || {
            cat "$root/restart.err" >&2
            return 1
        }
    else
        wait "$daemon_pid" 2>/dev/null || true
        "$prefix/bin/fcitxd" run >"$root/restart.out" 2>"$root/restart.err" &
        daemon_pid=$!
    fi
    for attempt in {1..30}; do
        [ -f "$pointer" ] && break
        sleep 0.1
    done
    [ -f "$pointer" ] || { cat "$root/restart.err" >&2; return 1; }
    local new_socket new_pid
    new_socket=$(cat "$pointer")
    [ "$new_socket" != "$old_socket" ] || {
        echo 'daemon did not publish a new socket' >&2
        return 1
    }
    new_pid=${new_socket##*_}
    [ "$(readlink -f "/proc/$new_pid/exe" 2>/dev/null)" = "$prefix/bin/fcitxd" ] || {
        echo 'restarted daemon is not the installed release' >&2
        return 1
    }
}
cc tests/native-wayland-entry.c -o target/tmp/gnome-wayland-manual/gtk4-entry \
    $(pkg-config --cflags --libs gtk4)
cc tests/gtk3-wayland-entry.c -o target/tmp/gnome-wayland-manual/gtk3-entry \
    $(pkg-config --cflags --libs gtk+-3.0)
if [ "$pointer_only" = 1 ]; then
    for family in gtk4 gtk3; do
        app="target/tmp/gnome-wayland-manual/$family-entry"
        printf 'In the %s window, type shi with the physical keyboard, then double-click the second candidate with the physical mouse. Complete this within 60 seconds.\n' "$family"
        if [ "$family" = gtk4 ]; then
            "${app_env[@]}" FCITX_EXPECT_CONTEXT=fcitx-rs \
                FCITX_MANUAL_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='市' "$app"
        else
            "${app_env[@]}" FCITX_MANUAL_TEST=1 \
                FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='市' "$app"
        fi
        confirm_visual "$family physical pointer selection" \
            "Did the $family candidate panel appear beside the caret and did your mouse select 市?"
    done
    echo 'GNOME Wayland physical-key and physical-pointer GTK4/GTK3 acceptance passed'
    exit 0
fi
if [ "$keyboard_only" = 1 ]; then
    original_engine=$("$prefix/bin/fcitxd" engine)
    "$prefix/bin/fcitxd" engine pinyin >/dev/null
    for family in gtk4 gtk3; do
        app="target/tmp/gnome-wayland-manual/$family-entry"
        printf 'In the %s window, type shi once, wait until the candidates appear, then press comma once. Use the physical keyboard and complete this within 60 seconds.\n' "$family"
        if [ "$family" = gtk4 ]; then
            "${app_env[@]}" FCITX_EXPECT_CONTEXT=fcitx-rs \
                FCITX_MANUAL_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='是，' "$app"
        else
            "${app_env[@]}" FCITX_MANUAL_TEST=1 \
                FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='是，' "$app"
        fi
    done
    echo 'GNOME Wayland physical keyboard composition passed in GTK4 and GTK3'
    exit 0
fi
if [ "$shift_only" = 1 ]; then
    original_engine=$("$prefix/bin/fcitxd" engine)
    "$prefix/bin/fcitxd" engine pinyin >/dev/null
    for family in gtk4 gtk3; do
        app="target/tmp/gnome-wayland-manual/$family-entry"
        transition_log="$root/$family-engine-transitions.txt"
        (while :; do "$prefix/bin/fcitxd" engine 2>/dev/null || true; sleep 0.05; done) \
            >"$transition_log" &
        monitor_pid=$!
        printf 'In the %s window, tap Shift to switch to ABC, type abc, tap Shift back to Pinyin, type Shift+X, then type shi. Pause until candidates appear, then type comma. Use the physical keyboard and complete this within 60 seconds.\n' "$family"
        if [ "$family" = gtk4 ]; then
            "${app_env[@]}" FCITX_EXPECT_CONTEXT=fcitx-rs \
                FCITX_MANUAL_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='abcX是，' "$app"
        else
            "${app_env[@]}" FCITX_MANUAL_TEST=1 \
                FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='abcX是，' "$app"
        fi
        kill "$monitor_pid" 2>/dev/null || true
        wait "$monitor_pid" 2>/dev/null || true
        monitor_pid=
        /usr/bin/python3 - "$transition_log" <<'PY'
import sys
from pathlib import Path
states = Path(sys.argv[1]).read_text().splitlines()
first_direct = states.index("direct") if "direct" in states else -1
if first_direct < 0 or "pinyin" not in states[first_direct + 1:]:
    raise SystemExit("physical Shift test did not observe ABC followed by Pinyin")
PY
        [ "$("$prefix/bin/fcitxd" engine)" = pinyin ] || {
            echo "$family Shift+letter changed the active input source" >&2
            exit 1
        }
    done
    echo 'GNOME Wayland physical Shift switching and source transitions passed in GTK4 and GTK3'
    exit 0
fi
if [ "$focus_only" = 1 ]; then
    original_engine=$("$prefix/bin/fcitxd" engine)
    "$prefix/bin/fcitxd" engine pinyin >/dev/null
    for family in gtk4 gtk3; do
        app="target/tmp/gnome-wayland-manual/$family-entry"
        printf 'In the %s window, type shi, in the first field, press Tab, then type shi, in the second field. Use the physical keyboard and complete this within 60 seconds.\n' "$family"
        if [ "$family" = gtk4 ]; then
            "${app_env[@]}" FCITX_EXPECT_CONTEXT=fcitx-rs \
                FCITX_MANUAL_TEST=1 FCITX_FOCUS_TEST=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='是，' "$app"
        else
            "${app_env[@]}" FCITX_MANUAL_TEST=1 FCITX_FOCUS_TEST=1 \
                FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，' "$app"
        fi
    done
    echo 'GNOME Wayland physical keyboard focus transfer passed in GTK4 and GTK3'
    exit 0
fi
if [ "$select_only" = 1 ]; then
    for family in gtk4 gtk3; do
        app="target/tmp/gnome-wayland-manual/$family-entry"
        select_runtime=$(mktemp -d /tmp/fcitx-rs-select.XXXXXX)
        printf 'version = 1\n' >"$select_runtime/config.toml"
        env XDG_RUNTIME_DIR="$select_runtime" WAYLAND_DISPLAY=fcitx-no-compositor \
            FCITX_RS_CONFIG="$select_runtime/config.toml" "$prefix/bin/fcitxd" run \
            >"$select_runtime/daemon.out" 2>"$select_runtime/daemon.err" &
        select_daemon_pid=$!
        for attempt in {1..50}; do
            [ -f "$select_runtime/fcitx-rs/socket" ] && break
            sleep 0.1
        done
        [ -f "$select_runtime/fcitx-rs/socket" ] || {
            cat "$select_runtime/daemon.err" >&2
            exit 1
        }
        printf 'In the %s window, type shi, press Right once to highlight 市, then press Space. Use the physical keyboard and complete this within 60 seconds.\n' "$family"
        if [ "$family" = gtk4 ]; then
            "${app_env[@]}" XDG_RUNTIME_DIR="$select_runtime" \
                WAYLAND_DISPLAY="$original_wayland" FCITX_RS_CONFIG="$select_runtime/config.toml" \
                FCITX_EXPECT_CONTEXT=fcitx-rs \
                FCITX_MANUAL_TEST=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='市' "$app"
        else
            "${app_env[@]}" XDG_RUNTIME_DIR="$select_runtime" \
                WAYLAND_DISPLAY="$original_wayland" FCITX_RS_CONFIG="$select_runtime/config.toml" \
                FCITX_MANUAL_TEST=1 FCITX_CHECK_PREEDIT=1 \
                FCITX_EXPECT_TEXT='市' "$app"
        fi
        kill "$select_daemon_pid" 2>/dev/null || true
        wait "$select_daemon_pid" 2>/dev/null || true
        select_daemon_pid=
        rm -rf -- "$select_runtime"
        select_runtime=
    done
    echo 'GNOME Wayland physical keyboard candidate navigation passed in GTK4 and GTK3'
    exit 0
fi
if [ "${FCITX_MANUAL_ONLY_RESTART:-0}" != 1 ]; then
for family in gtk4 gtk3; do
    printf 'In the %s window, type shi, in the first field, click the second field, then type shi, again. Complete this within 60 seconds.\n' "$family"
    if [ "$family" = gtk4 ]; then
        "${app_env[@]}" FCITX_EXPECT_CONTEXT=fcitx-rs \
            FCITX_MANUAL_TEST=1 FCITX_FOCUS_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
            FCITX_EXPECT_TEXT='是，' target/tmp/gnome-wayland-manual/gtk4-entry
    else
        "${app_env[@]}" FCITX_MANUAL_TEST=1 \
            FCITX_FOCUS_TEST=1 FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，' \
            target/tmp/gnome-wayland-manual/gtk3-entry
    fi
    confirm_visual "$family panel position" \
        "Did the $family candidate panel appear beside the caret in both fields?"
    printf 'In the %s password field, type the test string safe9.\n' "$family"
    if [ "$family" = gtk4 ]; then
        "${app_env[@]}" FCITX_EXPECT_CONTEXT=fcitx-rs \
            FCITX_MANUAL_TEST=1 FCITX_PASSWORD_TEST=1 FCITX_EXPECT_TEXT='safe9' \
            target/tmp/gnome-wayland-manual/gtk4-entry
    else
        "${app_env[@]}" FCITX_MANUAL_TEST=1 \
            FCITX_PASSWORD_TEST=1 FCITX_EXPECT_TEXT='safe9' \
            target/tmp/gnome-wayland-manual/gtk3-entry
    fi
    printf 'In the %s field containing α是β, wait for the text to appear, then type shi, at the caret after 是.\n' "$family"
    if [ "$family" = gtk4 ]; then
        "${app_env[@]}" FCITX_EXPECT_CONTEXT=fcitx-rs FCITX_MANUAL_TEST=1 \
            FCITX_SURROUND_TEST=1 FCITX_CHECK_POPUP=1 \
            FCITX_EXPECT_TEXT='α是是，β' target/tmp/gnome-wayland-manual/gtk4-entry
    else
        "${app_env[@]}" FCITX_MANUAL_TEST=1 FCITX_SURROUND_TEST=1 \
            FCITX_CHECK_POPUP=1 FCITX_EXPECT_TEXT='α是是，β' \
            target/tmp/gnome-wayland-manual/gtk3-entry
    fi
done
fi
for family in gtk4 gtk3; do
    app="target/tmp/gnome-wayland-manual/$family-entry"
    output="$root/$family-restart-app.out"
    error="$root/$family-restart-app.err"
    printf 'In the %s window, type shi, once and wait. The script will restart fcitx-rs, then prompt you to type shi, again in the same field.\n' "$family"
    if [ "$family" = gtk4 ]; then
        "${app_env[@]}" FCITX_EXPECT_CONTEXT=fcitx-rs \
            FCITX_MANUAL_TEST=1 FCITX_RESTART_TEST=1 FCITX_CHECK_POPUP=1 \
            FCITX_CHECK_PREEDIT=1 FCITX_EXPECT_TEXT='是，是，' \
            "$app" >"$output" 2>"$error" &
    else
        "${app_env[@]}" FCITX_MANUAL_TEST=1 FCITX_RESTART_TEST=1 \
            FCITX_CHECK_POPUP=1 FCITX_CHECK_PREEDIT=1 \
            FCITX_EXPECT_TEXT='是，是，' "$app" >"$output" 2>"$error" &
    fi
    app_pid=$!
    for attempt in {1..300}; do
        grep -q '^FIRST_COMMIT_READY$' "$output" && break
        kill -0 "$app_pid" 2>/dev/null || break
        sleep 0.1
    done
    if ! grep -q '^FIRST_COMMIT_READY$' "$output"; then
        cat "$output" "$error" >&2
        echo "$family first commit was not observed before restart" >&2
        exit 1
    fi
    restart_daemon "${1:-}"
    printf '%s daemon restarted. Type shi, again in the same field now.\n' "$family"
    wait "$app_pid" || { cat "$output" "$error" >&2; exit 1; }
    app_pid=
    cat "$output"
done
if [ "${FCITX_MANUAL_ONLY_RESTART:-0}" = 1 ]; then
    echo 'GTK4 and GTK3 same-field daemon restart acceptance passed'
else
    if [ "${1:-}" = '--live' ]; then
        confirm_visual 'GNOME top-bar input-source indicator' \
            'Is the fcitx-rs input-source indicator visible in the GNOME top bar?'
    fi
    echo 'GNOME Wayland physical-key GTK4 and GTK3 acceptance passed'
fi
