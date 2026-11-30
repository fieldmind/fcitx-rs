Name:           fcitx-rs
Version:        %{?fcitx_version}%{!?fcitx_version:0.2.0}
Release:        1%{?dist}
Summary:        Standalone Rust input method for GNOME Wayland
License:        LGPL-2.1-or-later
URL:            https://github.com/fieldmind/fcitx-rs
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  make
BuildRequires:  pkgconf-pkg-config
BuildRequires:  gtk3-devel
BuildRequires:  gtk4-devel
BuildRequires:  wayland-devel
BuildRequires:  libxkbcommon-devel
BuildRequires:  glib2-devel
BuildRequires:  cairo-devel
BuildRequires:  pango-devel
BuildRequires:  qt6-qtbase-devel
BuildRequires:  qt6-qtbase-private-devel
Requires:       python3
Requires:       python3-gobject
Requires:       dconf
Requires:       gnome-shell
Requires:       gtk3
Requires:       gtk4
Requires:       qt6-qtbase-gui

%description
fcitx-rs is a standalone Rust input method with Pinyin, Wubi, and keyboard
sources. Its GTK and Qt client modules connect directly to its own daemon.

%prep
%autosetup

%build
cargo build --release --locked \
    -p fcitx-daemon -p fcitx-tray -p fcitx-settings \
    -p fcitx-gtk3 -p fcitx-gtk4
QT6_PLUGIN_OUT="$PWD/target/qt6-plugin" scripts/build-qt6-plugin.sh

%install
FCITX_QT6_PREBUILT="$PWD/target/qt6-plugin" \
    scripts/stage-system-package.sh %{buildroot}

%check
target/release/fcitxd --version

%files
%license LICENSE
/usr/lib/fcitx-rs
/usr/lib/systemd/user-environment-generators/60-fcitx-rs
/usr/share/fcitx-rs
/usr/share/doc/fcitx-rs
/usr/share/applications/org.fcitx.*.desktop
/usr/share/gnome-shell/extensions/indicator@fcitx-rs.local
%config(noreplace) /etc/xdg/autostart/fcitx-rs.desktop
