// SPDX-License-Identifier: GPL-2.0-or-later
import Atk from 'gi://Atk';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';

import {launcher} from './checkout.js';

export default class DuplexExtension extends Extension {
    enable() {
        this._button = new PanelMenu.Button(0, 'Start Duplex transcription', true);
        this._button.accessible_role = Atk.Role.PUSH_BUTTON;
        const box = new St.BoxLayout({style: 'spacing: 5px;'});
        this._icon = new St.Icon({style_class: 'system-status-icon'});
        this._label = new St.Label({y_align: Clutter.ActorAlign.CENTER});
        box.add_child(this._icon);
        box.add_child(this._label);
        this._button.add_child(box);

        const click = new Clutter.ClickGesture();
        click.connect('recognize', () => this._toggle());
        this._button.add_action(click);
        this._button.connect('key-press-event', (_actor, event) => {
            if (![Clutter.KEY_space, Clutter.KEY_Return, Clutter.KEY_KP_Enter]
                .includes(event.get_key_symbol()))
                return Clutter.EVENT_PROPAGATE;
            this._toggle();
            return Clutter.EVENT_STOP;
        });
        this._idle();
        Main.panel.addToStatusArea(this.uuid, this._button);
    }

    _display(icon, label, name, recording = false) {
        this._icon.icon_name = icon;
        this._icon.style = recording ? 'color: #ff6868;' : null;
        this._label.text = label;
        this._label.visible = label.length > 0;
        this._button.accessible_name = name;
    }

    _idle() {
        this._clearTimer();
        this._session = null;
        this._display('audio-input-microphone-symbolic', '', 'Start Duplex transcription');
    }

    _clearTimer() {
        if (this._timer) {
            GLib.Source.remove(this._timer);
            this._timer = 0;
        }
    }

    _toggle() {
        if (this._session) {
            this._stop();
            return;
        }
        const stamp = GLib.DateTime.new_now_local().format('%Y-%m-%d_%H-%M-%S');
        const path = GLib.build_filenamev([GLib.get_home_dir(), 'Documents', `Duplex-${stamp}.md`]);
        try {
            // Fixed argv, no shell interpolation. The launcher execs the recorder
            // in the same process, so SIGINT reaches only this recording.
            const child = Gio.Subprocess.new(
                [...launcher, 'record', '--output', path],
                Gio.SubprocessFlags.STDERR_PIPE | Gio.SubprocessFlags.STDOUT_SILENCE);
            const session = {
                child, path, connected: new Set(), stopping: false, lastLine: '',
                stream: new Gio.DataInputStream({base_stream: child.get_stderr_pipe()}),
            };
            this._session = session;
            this._display('media-record-symbolic', 'Starting…', 'Cancel Duplex startup', true);
            this._readStatus(session);
        } catch (error) {
            this._idle();
            Main.notifyError('Could not start Duplex', error.message);
        }
    }

    _readStatus(session) {
        session.stream.read_line_async(GLib.PRIORITY_DEFAULT, null, (stream, result) => {
            let line;
            try {
                [line] = stream.read_line_finish_utf8(result);
            } catch (error) {
                session.lastLine = error.message;
                if (this._session === session)
                    this._stop();
                stream.close(null);
                line = null;
            }
            if (line === null) {
                this._wait(session);
                return;
            }
            if (line.trim())
                session.lastLine = line.trim();
            if (this._session === session && !session.stopping) {
                const route = /^(Microphone|Speakers) connected to /.exec(line);
                if (route) {
                    session.connected.add(route[1]);
                    if (session.connected.size === 2 && !this._timer)
                        this._recording();
                }
                if (line.includes('interrupted ('))
                    Main.notify('Duplex is reconnecting', line);
            }
            this._readStatus(session);
        });
    }

    _recording() {
        const start = GLib.get_monotonic_time();
        const tick = () => {
            const elapsed = Math.floor((GLib.get_monotonic_time() - start) / 1000000);
            const seconds = String(elapsed % 60).padStart(2, '0');
            this._display('media-playback-stop-symbolic',
                `${Math.floor(elapsed / 60)}:${seconds}`, 'Stop Duplex and save transcript', true);
            return GLib.SOURCE_CONTINUE;
        };
        tick();
        this._timer = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 1, tick);
    }

    _stop() {
        const session = this._session;
        if (!session || session.stopping)
            return;
        session.stopping = true;
        this._clearTimer();
        if (session.connected.size)
            this._display('document-save-symbolic', 'Saving…', 'Finishing Duplex transcript');
        else
            this._display('process-stop-symbolic', 'Canceling…', 'Canceling Duplex startup');
        // SIGTERM also cancels a launcher that is still waiting for authorization.
        // Once capture starts, SIGINT flushes the last partial audio window.
        session.child.send_signal(session.connected.size ? 2 : 15);
    }

    _wait(session) {
        session.child.wait_async(null, (child, result) => {
            child.wait_finish(result);
            if (this._session !== session)
                return;
            this._idle();
            if (child.get_successful())
                Main.notify('Duplex transcript saved', session.path);
            else if (!session.stopping || session.connected.size > 0)
                Main.notifyError('Duplex stopped', session.lastLine || 'Recording failed');
        });
    }

    disable() {
        this._stop();
        this._session = null;
        this._clearTimer();
        this._button.destroy();
        this._button = this._label = this._icon = null;
    }
}

