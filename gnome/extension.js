// SPDX-License-Identifier: GPL-2.0-or-later
import Atk from 'gi://Atk';
import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

import {hasParakeet, launcher} from './checkout.js';

// Whisper language codes supported by the pinned whisper.cpp revision.
// Auto, English and French are displayed directly in the main menu.
const OTHER_LANGUAGES = [
    'zh de es ru ko ja pt tr pl ca nl ar sv it id hi fi vi he uk el ms cs ro da',
    'hu ta no th ur hr bg lt la mi ml cy sk te fa lv bn sr az sl kn et mk br eu',
    'is hy ne mn bs kk sq sw gl mr pa si km sn yo so af oc ka be tg sd gu am yi',
    'lo uz fo ht ps tk nn mt sa lb my bo tl mg as tt haw ln ha ba jw su yue',
].join(' ').split(' ');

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
        this._buildOptions();
        Main.panel.addToStatusArea(this.uuid, this._button);
    }

    _buildOptions() {
        this._settings = this.getSettings();
        // Keep a saved Parakeet selection usable after switching to a
        // Whisper-only installation, including the CPU-only package.
        if (!hasParakeet && this._settings.get_string('model') === 'parakeet')
            this._settings.set_string('model', 'large-v3-turbo');
        this._options = new PanelMenu.Button(0.5, 'Duplex model and language');
        const box = new St.BoxLayout({style: 'spacing: 3px;'});
        this._summary = new St.Label({y_align: Clutter.ActorAlign.CENTER});
        box.add_child(this._summary);
        box.add_child(new St.Icon({icon_name: 'pan-down-symbolic', icon_size: 12}));
        this._options.add_child(box);

        const {menu} = this._options;
        this._choices = {model: new Map(), language: new Map()};
        const choice = (parent, key, value, title) => {
            const item = parent.addAction(title, () => {
                if (key === 'model' && value === 'small' &&
                    this._settings.get_string('language') === 'yue')
                    this._settings.set_string('language', 'auto');
                this._settings.set_string(key, value);
            });
            this._choices[key].set(value, item);
        };

        menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem('Model for next recording'));
        choice(menu, 'model', 'small', 'Small  ·  Efficient');
        choice(menu, 'model', 'large-v3-turbo', 'Large v3 Turbo  ·  High quality');
        if (hasParakeet)
            choice(menu, 'model', 'parakeet', 'Parakeet TDT v3  ·  Auto language');
        this._languageHeading = new PopupMenu.PopupSeparatorMenuItem('Spoken language');
        menu.addMenuItem(this._languageHeading);
        choice(menu, 'language', 'auto', 'Detect automatically');
        choice(menu, 'language', 'en', 'English');
        choice(menu, 'language', 'fr', 'French');
        this._more = new PopupMenu.PopupSubMenuMenuItem('More languages');
        menu.addMenuItem(this._more);
        const names = new Intl.DisplayNames(['en'], {type: 'language'});
        const languages = OTHER_LANGUAGES.map(code => [code, names.of(code)]);
        languages.sort((a, b) => a[1].localeCompare(b[1]));
        for (const [code, name] of languages)
            choice(this._more.menu, 'language', code, name);

        this._changedId = this._settings.connect('changed', () => this._syncOptions());
        this._syncOptions();
        Main.panel.addToStatusArea(`${this.uuid}-options`, this._options);
    }

    _syncOptions() {
        const model = this._settings.get_string('model');
        const language = this._settings.get_string('language');
        const parakeet = model === 'parakeet';
        const turbo = model === 'large-v3-turbo';
        this._languageHeading.label.text = parakeet ? 'Turbo fallback language' : 'Spoken language';
        this._choices.language.get('yue').visible = turbo || parakeet;
        for (const [key, items] of Object.entries(this._choices)) {
            const selected = this._settings.get_string(key);
            for (const [id, item] of items) {
                item.setOrnament(id === selected
                    ? PopupMenu.Ornament.DOT : PopupMenu.Ornament.NO_DOT);
            }
        }
        const current = this._choices.language.get(language)?.label.text;
        this._more.label.text = OTHER_LANGUAGES.includes(language)
            ? `More languages · ${current}` : 'More languages';
        const tag = language === 'auto' ? 'Auto' : language.toUpperCase();
        this._summary.text = parakeet ? 'Parakeet · Auto' : `${turbo ? 'Turbo' : 'Small'} · ${tag}`;
        this._options.accessible_name = parakeet
            ? `Parakeet, automatic detection, Turbo fallback language ${current}`
            : `Duplex settings for next recording, ${model}, ${current}`;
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
        const path = GLib.build_filenamev([GLib.get_home_dir(), 'Documents', 'duplex', `Duplex-${stamp}.md`]);
        try {
            // Fixed argv, no shell interpolation. The launcher execs the recorder
            // in the same process, so SIGINT reaches only this recording.
            const child = Gio.Subprocess.new(
                [...launcher, 'record', '--model', this._settings.get_string('model'),
                    '--language', this._settings.get_string('language'), '--output', path],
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
                if (line.startsWith('Switched to Whisper Turbo'))
                    Main.notify('Duplex is using the fallback model', line);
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
        this._settings.disconnect(this._changedId);
        this._options.destroy();
        this._settings = this._options = this._summary = this._choices = this._more = this._languageHeading = null;
        this._button.destroy();
        this._button = this._label = this._icon = null;
    }
}

