import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

const SOURCES = [
    ['pinyin', '拼音 Pinyin', '拼', '拼音'],
    ['aosp-pinyin', 'AOSP Pinyin', '安', 'AOSP 拼音'],
    ['wubi', '五笔 Wubi 86', '五', '五笔'],
    ['direct', 'Keyboard (ABC)', 'A', 'ABC'],
];

export default class FcitxRsIndicator extends Extension {
    enable() {
        this._refreshing = false;
        this._hostCheckActive = false;
        this._active = null;
        this._noticeId = 0;
        this._daemon = GLib.build_filenamev([
            GLib.get_home_dir(), '.local', 'share', 'fcitx-rs', 'bin', 'fcitxd',
        ]);
        this._settings = GLib.build_filenamev([
            GLib.get_home_dir(), '.local', 'share', 'fcitx-rs', 'bin', 'fcitx-settings',
        ]);
        if (!GLib.file_test(this._daemon, GLib.FileTest.IS_EXECUTABLE)) {
            this._daemon = '/usr/lib/fcitx-rs/bin/fcitxd';
            this._settings = '/usr/lib/fcitx-rs/bin/fcitx-settings';
        }
        this._indicator = new PanelMenu.Button(0.0, this.metadata.name, false);
        this._label = new St.Label({text: '×', y_align: Clutter.ActorAlign.CENTER});
        this._indicator.add_child(this._label);
        this._sourceItems = new Map();
        for (const [id, label] of SOURCES) {
            this._sourceItems.set(id, this._indicator.menu.addAction(label, () => {
                this._setEngine(id);
            }));
        }
        this._indicator.menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
        this._indicator.menu.addAction('Settings…', () => {
            this._launch([this._settings]);
        });
        this._indicator.menu.connect('open-state-changed', (_menu, open) => {
            if (open) this._refreshSources();
        });
        Main.panel.addToStatusArea(this.uuid, this._indicator);
        // Hide this fallback only when a host has our Rust tray item.
        this._watchId = Gio.bus_watch_name(
            Gio.BusType.SESSION,
            'org.kde.StatusNotifierWatcher',
            Gio.BusNameWatcherFlags.NONE,
            () => this._checkStatusHost(),
            () => {
                if (this._indicator) this._indicator.visible = true;
            },
        );
        this._pollId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 250, () => {
            this._refresh();
            return GLib.SOURCE_CONTINUE;
        });
        this._hostPollId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, () => {
            this._checkStatusHost();
            return GLib.SOURCE_CONTINUE;
        });
        this._refresh();
        this._refreshSources();
    }

    disable() {
        if (this._watchId) Gio.bus_unwatch_name(this._watchId);
        this._watchId = 0;
        if (this._pollId) GLib.source_remove(this._pollId);
        this._pollId = 0;
        if (this._hostPollId) GLib.source_remove(this._hostPollId);
        this._hostPollId = 0;
        if (this._noticeId) GLib.source_remove(this._noticeId);
        this._noticeId = 0;
        this._indicator?.destroy();
        this._indicator = null;
        this._label = null;
        this._sourceItems = null;
    }

    _launch(args, done = null) {
        try {
            const process = Gio.Subprocess.new(args,
                Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_SILENCE);
            process.communicate_utf8_async(null, null, (source, result) => {
                try {
                    const [ok, output] = source.communicate_utf8_finish(result);
                    done?.(ok && source.get_successful() ? output.trim() : null);
                } catch (error) {
                    done?.(null);
                }
            });
        } catch (error) {
            done?.(null);
        }
    }

    _setEngine(engine) {
        this._launch([this._daemon, 'engine', engine], () => this._refresh());
    }

    _checkStatusHost() {
        const indicator = this._indicator;
        if (!indicator || this._hostCheckActive) return;
        this._hostCheckActive = true;
        const finish = visible => {
            if (this._indicator !== indicator) return;
            indicator.visible = visible;
            this._hostCheckActive = false;
        };
        Gio.DBus.session.call(
            'org.kde.StatusNotifierWatcher', '/StatusNotifierWatcher',
            'org.freedesktop.DBus.Properties', 'GetAll',
            new GLib.Variant('(s)', ['org.kde.StatusNotifierWatcher']),
            new GLib.VariantType('(a{sv})'), Gio.DBusCallFlags.NONE,
            1000, null, (connection, result) => {
                try {
                    const properties = connection.call_finish(result).deep_unpack()[0];
                    if (!properties.IsStatusNotifierHostRegistered.deep_unpack()) {
                        finish(true);
                        return;
                    }
                    const items = properties.RegisteredStatusNotifierItems.deep_unpack()
                        .filter(item => item.startsWith('org.kde.StatusNotifierItem-'));
                    this._findRustTray(items, 0, finish);
                } catch (error) {
                    finish(true);
                }
            },
        );
    }

    _findRustTray(items, index, finish) {
        if (index === items.length) {
            finish(true);
            return;
        }
        const [service, ...path] = items[index].split('/');
        Gio.DBus.session.call(
            service, path.length ? `/${path.join('/')}` : '/StatusNotifierItem',
            'org.freedesktop.DBus.Properties', 'Get',
            new GLib.Variant('(ss)', ['org.kde.StatusNotifierItem', 'Id']),
            new GLib.VariantType('(v)'), Gio.DBusCallFlags.NONE,
            1000, null, (connection, result) => {
                try {
                    const id = connection.call_finish(result).deep_unpack()[0].deep_unpack();
                    if (id === 'fcitx-rs') {
                        finish(false);
                        return;
                    }
                } catch (error) {
                    // A disappearing item is not evidence that our tray is visible.
                }
                this._findRustTray(items, index + 1, finish);
            },
        );
    }

    _refresh() {
        if (!this._indicator || this._refreshing) return;
        this._refreshing = true;
        this._launch([this._daemon, 'engine'], active => {
            this._refreshing = false;
            if (!this._indicator) return;
            const source = SOURCES.find(([id]) => id === active);
            const changed = this._active !== null && this._active !== active;
            this._active = active;
            if (changed) {
                if (this._noticeId) GLib.source_remove(this._noticeId);
                this._label.text = source?.[3] ?? '×';
                this._noticeId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 1200, () => {
                    if (this._label) this._label.text = source?.[2] ?? '×';
                    this._noticeId = 0;
                    return GLib.SOURCE_REMOVE;
                });
            } else if (!this._noticeId) {
                this._label.text = source?.[2] ?? '×';
            }
            for (const [id, label] of SOURCES) {
                this._sourceItems.get(id).label.text = `${active === id ? '✓ ' : ''}${label}`;
            }
        });
    }

    _refreshSources() {
        if (!this._indicator) return;
        this._launch([this._daemon, 'engine', '--list'], listed => {
            if (!this._indicator) return;
            const enabled = new Set(listed?.split('\n') ?? []);
            for (const [id] of SOURCES) {
                this._sourceItems.get(id).visible = enabled.has(id);
            }
        });
    }
}
