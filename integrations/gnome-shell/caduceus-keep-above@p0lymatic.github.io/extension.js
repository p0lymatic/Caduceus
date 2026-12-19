import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const ACTIONS = new Map([
    ['Caduceus Spotlight', 'spotlight-always-on-top'],
    ['Caduceus Overlay', 'overlay-always-on-top'],
]);

// Mutter ignores the above layer for maximized windows. Keep the pointer's
// work area and click-through surface intact while using a normal window.
function fitOverlay(win) {
    const {x, y, width, height} = win.get_work_area_current_monitor();
    const frame = win.get_frame_rect();
    if (frame.x !== x || frame.y !== y || frame.width !== width || frame.height !== height)
        win.move_resize_frame(false, x, y, width, height);
}

function setMaximized(win, maximize) {
    const method = maximize ? 'maximize' : 'unmaximize';
    // GNOME 49 dropped the flags argument.
    if (win[method].length)
        win[method](Meta.MaximizeFlags.BOTH);
    else
        win[method]();
}

export default class CaduceusKeepAbove extends Extension {
    enable() {
        this._windows = new Map();
        this._mapId = global.window_manager.connect('map',
            (_manager, actor) => this._track(actor.meta_window));
        for (const actor of global.get_window_actors())
            this._track(actor.meta_window);
    }

    _track(win) {
        if (!win || this._windows.has(win) || win.get_gtk_application_id() !== 'poly.caduceus.app')
            return;
        const name = ACTIONS.get(win.get_title());
        const bus = win.get_gtk_unique_bus_name();
        const path = win.get_gtk_application_object_path();
        if (!name || !bus || !path)
            return;

        // Bind to this window's GTK process, including secondary instances.
        const actions = Gio.DBusActionGroup.get(Gio.DBus.session, bus, path);
        // An empty input region stops pointer events, but Mutter can still
        // assign keyboard focus during the map. Only undo that one change.
        const previous = global.display.focus_window;
        let focusId = 0;
        if (name === 'overlay-always-on-top' && previous && previous !== win) {
            focusId = GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
                focusId = 0;
                if (win.has_focus() && previous.get_compositor_private() &&
                    previous.showing_on_its_workspace())
                    previous.focus(global.get_current_time());
                return GLib.SOURCE_REMOVE;
            });
        }
        let pinned = false;
        let resizeId = 0;
        let sizeId = 0;
        const release = restore => {
            if (restore && pinned)
                win.unmake_above();
            pinned = false;
            if (resizeId) {
                global.display.disconnect(resizeId);
                win.disconnect(sizeId);
                resizeId = 0;
                if (restore)
                    setMaximized(win, true);
            }
        };
        const update = () => {
            const above = actions.get_action_state(name)?.get_boolean() ?? false;
            if (!above) {
                release(true);
                return;
            }
            if (name === 'overlay-always-on-top' && !resizeId) {
                // Wayland may deliver the pre-maximize size one frame later.
                sizeId = win.connect('size-changed', () => fitOverlay(win));
                resizeId = global.display.connect('workareas-changed', () => fitOverlay(win));
                setMaximized(win, false);
                fitOverlay(win);
            }
            if (!win.is_above()) {
                win.make_above();
                pinned = true;
            }
        };
        const ids = ['action-added', 'action-state-changed', 'action-removed'].map(
            signal => actions.connect(`${signal}::${name}`, update));
        const unmanaged = win.connect('unmanaged', () => this._windows.get(win)?.(false));
        this._windows.set(win, restore => {
            if (focusId)
                GLib.Source.remove(focusId);
            for (const id of ids)
                actions.disconnect(id);
            win.disconnect(unmanaged);
            this._windows.delete(win);
            // Preserve a pin the user had already applied in the window menu.
            release(restore);
        });
        // The first query starts asynchronous discovery of the GTK actions.
        update();
    }

    disable() {
        global.window_manager.disconnect(this._mapId);
        for (const release of this._windows.values())
            release(true);
        this._windows = null;
    }
}
