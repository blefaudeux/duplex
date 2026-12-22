import Clutter from 'gi://Clutter';
import GLib from 'gi://GLib';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as Scripting from 'resource:///org/gnome/shell/ui/scripting.js';

export async function run() {
    if (Main.sessionMode.showCalendarEvents)
        throw new Error('Expected the isolated test session with calendar events disabled');
    const uuid = 'duplex@blefaudeux.github.io';
    const button = Main.panel.statusArea[uuid];
    if (!button)
        throw new Error('Duplex failed to load');
    const expect = async name => {
        for (let i = 0; i < 80; i++) {
            if (button.accessible_name === name)
                return;
            await Scripting.sleep(50);
        }
        throw new Error(`Expected "${name}", observed "${button.accessible_name}"`);
    };
    await expect('Start Duplex transcription');
    const extension = Main.extensionManager.lookup(uuid).stateObj;
    const seat = global.stage.context.get_backend().get_default_seat();
    const pointer = seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
    const click = async (target = button) => {
        // Let the panel reallocate after a label change before aiming the pointer.
        await Scripting.sleep(350);
        const [x, y] = target.get_transformed_position();
        const [width, height] = target.get_transformed_size();
        pointer.notify_absolute_motion(GLib.get_monotonic_time(), x + width / 2, y + height / 2);
        await Scripting.sleep(60);
        pointer.notify_button(GLib.get_monotonic_time(), 1, Clutter.ButtonState.PRESSED);
        pointer.notify_button(GLib.get_monotonic_time(), 1, Clutter.ButtonState.RELEASED);
    };
    const choose = async (key, value) => {
        await click(extension._options);
        await Scripting.sleep(350);
        if (!extension._options.menu.isOpen)
            throw new Error('Settings menu failed to open');
        if (value === 'af') {
            await click(extension._more);
            await Scripting.sleep(350);
        }
        await click(extension._choices[key].get(value));
        await Scripting.sleep(350);
        if (extension._settings.get_string(key) !== value)
            throw new Error(`Could not select ${key} ${value}`);
    };
    if (extension._summary.text !== 'Small · Auto')
        throw new Error('Unexpected default model or language');
    // The test recorder rejects the first launch.
    await click();
    await expect('Cancel Duplex startup');
    await expect('Start Duplex transcription');
    await choose('model', 'large-v3-turbo');
    await choose('language', 'af');
    await choose('language', 'fr');
    if (extension._summary.text !== 'Turbo · FR')
        throw new Error('Missing Turbo / French summary');
    await click();
    await expect('Stop Duplex and save transcript');
    const path = extension._session.path;
    await choose('model', 'small');
    await choose('language', 'en');
    const parakeet = GLib.getenv('PARAKEET') === '1';
    if (extension._choices.model.has('parakeet') !== parakeet)
        throw new Error('Wrong model options for this installation');
    if (parakeet) {
        await choose('model', 'parakeet');
        if (extension._summary.text !== 'Parakeet · Auto' ||
            extension._languageHeading.label.text !== 'Turbo fallback language')
            throw new Error('Parakeet must distinguish detection and fallback language');
    }
    if (extension._session.path !== path)
        throw new Error('Changing settings disturbed the active recording');
    await click();
    await expect('Finishing Duplex transcript');
    await expect('Start Duplex transcription');
    if (!GLib.file_test(path, GLib.FileTest.IS_REGULAR))
        throw new Error('Missing transcript');
    await click();
    await expect('Stop Duplex and save transcript');
    if (parakeet) {
        await choose('model', 'small');
        if (extension._summary.text !== 'Small · EN')
            throw new Error('Switching models lost the language setting');
        await click();
        await expect('Start Duplex transcription');
        await click();
        await expect('Stop Duplex and save transcript');
    }
    const secondPath = extension._session.path;
    Main.extensionManager.disableExtension(uuid);
    for (let i = 0; i < 80; i++) {
        if (!Main.panel.statusArea[uuid] && GLib.file_test(secondPath, GLib.FileTest.IS_REGULAR)) {
            Main.extensionManager.enableExtension(uuid);
            for (let j = 0; j < 80; j++) {
                const restored = Main.extensionManager.lookup(uuid)?.stateObj;
                if (restored?._summary?.text === 'Small · EN') {
                    console.log('Duplex panel test passed');
                    return;
                }
                await Scripting.sleep(50);
            }
            throw new Error('Settings did not survive re-enabling the extension');
        }
        await Scripting.sleep(50);
    }
    throw new Error('Disabling Duplex did not finish the transcript');
}

