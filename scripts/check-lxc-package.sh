#!/usr/bin/env bash
# Exercise a local .deb inside LXC, nested in Docker when host LXC is absent.
set -euo pipefail
cd "$(dirname "$0")/.."
[ "$#" -ge 1 ] && [ "$#" -le 2 ] || { echo 'usage: check-lxc-package.sh NEW_DEB [OLD_DEB]' >&2; exit 2; }
package=$(realpath -e "$1")
prior_package=
if [ "$#" -ge 2 ]; then
    prior_package=$(realpath -e "$2")
fi
mkdir -p target/tmp
work=$(mktemp -d "$PWD/target/tmp/lxc-package.XXXXXX")
export_id=
cleanup() {
    [ -z "$export_id" ] || docker rm -f "$export_id" >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT

docker build -q -t fcitx-rs-lxc-host:26.10 -f tests/lxc/host.Dockerfile tests/lxc >/dev/null
docker build -q -t fcitx-rs-lxc-guest:26.10 -f tests/lxc/guest.Dockerfile tests/lxc >/dev/null
export_id=$(docker create fcitx-rs-lxc-guest:26.10)
docker export "$export_id" >"$work/rootfs.tar"
docker rm "$export_id" >/dev/null
export_id=

mount_prior=()
if [ -n "$prior_package" ]; then
    mount_prior=(--mount "type=bind,src=$prior_package,dst=/tmp/fcitx-rs-old.deb,readonly")
fi
docker run --rm -i --privileged --cgroupns=host --network none \
    --mount "type=bind,src=$work/rootfs.tar,dst=/tmp/rootfs.tar,readonly" \
    --mount "type=bind,src=$package,dst=/tmp/fcitx-rs.deb,readonly" \
    "${mount_prior[@]}" \
    --mount "type=bind,src=$PWD/debian/tests/smoke,dst=/tmp/fcitx-rs-smoke,readonly" \
    fcitx-rs-lxc-host:26.10 bash -s <<'OUTER'
set -euo pipefail
name=fcitx-rs-package
rootfs="/var/lib/lxc/$name/rootfs"
mkdir -p "$rootfs"
tar -xf /tmp/rootfs.tar -C "$rootfs"
cp /tmp/fcitx-rs.deb "$rootfs/tmp/fcitx-rs.deb"
[ ! -f /tmp/fcitx-rs-old.deb ] || cp /tmp/fcitx-rs-old.deb "$rootfs/tmp/fcitx-rs-old.deb"
cp /tmp/fcitx-rs-smoke "$rootfs/tmp/fcitx-rs-smoke"
cat >"/var/lib/lxc/$name/config" <<CONFIG
lxc.uts.name = $name
lxc.rootfs.path = dir:$rootfs
lxc.mount.auto = proc:mixed sys:ro cgroup:mixed
lxc.net.0.type = none
lxc.apparmor.profile = unconfined
CONFIG
stop_guest() { lxc-stop -k -n "$name" >/dev/null 2>&1 || true; }
trap stop_guest EXIT
lxc-start -n "$name" -d -l WARN -o /tmp/lxc.log -- /bin/sleep infinity || {
    tail -80 /tmp/lxc.log >&2
    exit 1
}
for attempt in {1..30}; do
    [ "$(lxc-info -n "$name" -s -H)" = RUNNING ] && break
    sleep 0.1
done
[ "$(lxc-info -n "$name" -s -H)" = RUNNING ] || {
    tail -80 /tmp/lxc.log >&2
    exit 1
}
lxc-attach -n "$name" -- bash -s <<'GUEST'
set -euo pipefail
rm -f /etc/dpkg/dpkg.cfg.d/excludes
if [ -f /tmp/fcitx-rs-old.deb ]; then
    dpkg -i /tmp/fcitx-rs-old.deb
    old_version=$(dpkg-query -W -f='${Version}' fcitx-rs)
    new_version=$(dpkg-deb -f /tmp/fcitx-rs.deb Version)
    dpkg --compare-versions "$new_version" gt "$old_version"
    package_user=$(mktemp -d /tmp/fcitx-rs-user.XXXXXX)
    mkdir -p "$package_user/home/.config" "$package_user/runtime"
    chmod 700 "$package_user/runtime"
    export HOME="$package_user/home" XDG_CONFIG_HOME="$package_user/home/.config"
    export XDG_RUNTIME_DIR="$package_user/runtime" XDG_CURRENT_DESKTOP=TEST
    export WAYLAND_DISPLAY=fcitx-no-compositor FCITX_USER_ROOT="$package_user/home"
    /usr/lib/fcitx-rs/scripts/activate-system.sh
    old_socket=$(cat "$XDG_RUNTIME_DIR/fcitx-rs/socket")
    apt-get install -y /tmp/fcitx-rs.deb
    /usr/lib/fcitx-rs/scripts/activate-system.sh
    new_socket=$(cat "$XDG_RUNTIME_DIR/fcitx-rs/socket")
    test "$new_socket" != "$old_socket"
    new_pid=${new_socket##*_}
    test "$(readlink "/proc/$new_pid/exe")" = /usr/lib/fcitx-rs/bin/fcitxd
else
    dpkg -i /tmp/fcitx-rs.deb
fi
test "$(dpkg-query -W -f='${Version}' fcitx-rs)" = \
    "$(dpkg-deb -f /tmp/fcitx-rs.deb Version)"
verification=$(dpkg -V fcitx-rs)
[ -z "$verification" ] || { printf '%s\n' "$verification" >&2; exit 1; }
test -f /usr/share/doc/fcitx-rs/THIRD-PARTY-RUST.md
test -x /usr/lib/fcitx-rs/scripts/system-session-bridge.py
sh /tmp/fcitx-rs-smoke
if [ ! -f /tmp/fcitx-rs-old.deb ]; then
    package_user=$(mktemp -d /tmp/fcitx-rs-user.XXXXXX)
    mkdir -p "$package_user/home/.config" "$package_user/runtime"
    chmod 700 "$package_user/runtime"
    export HOME="$package_user/home" XDG_CONFIG_HOME="$package_user/home/.config"
    export XDG_RUNTIME_DIR="$package_user/runtime" XDG_CURRENT_DESKTOP=TEST
    export WAYLAND_DISPLAY=fcitx-no-compositor FCITX_USER_ROOT="$package_user/home"
    /usr/lib/fcitx-rs/scripts/activate-system.sh
fi
test -f "$HOME/.config/fcitx-rs/system-package/enabled"
/usr/lib/fcitx-rs/bin/fcitxd status | grep -q '^running:'
/usr/lib/fcitx-rs/scripts/deactivate-system.sh
test ! -e "$HOME/.config/fcitx-rs/system-package/enabled"
dpkg --purge fcitx-rs
test ! -e /usr/lib/fcitx-rs/bin/fcitxd
echo 'LXC package install, file verification, activation, deactivation, IPC conversion, and purge passed'
GUEST
OUTER
