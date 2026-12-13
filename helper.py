"""Agent-local DSH native JSONL helper.

Capabilities never appear because a tool exists: system input is only
reported when the session explicitly enabled it and the compositor offers
the virtual input protocols.
"""
import base64
import hashlib
import json
import os
from pathlib import Path
import secrets
import select
import sys
import time

import dbus

import annotate
from icons import icon_for
import input_uinput
import input_wlr
import naming
import portal
import virtualscreen
import toplevel
from portal import Refusal

SPI = 'org.a11y.atspi.'
REGISTRY = (SPI + 'Registry', '/org/a11y/atspi/accessible/root')
DBUS = 'org.freedesktop.DBus'
DBUS_PATH = '/org/freedesktop/DBus'
ACTIONS = {'listActions', 'performAction', 'invoke', 'click', 'setValue'}
DISCOVERY = {'listApps', 'findApps', 'getApp'}
STATUS = {'getCapabilities', 'permissionStatus'}
INPUT = {'typeText', 'pressKey', 'sendKeyEvent', 'mouseMove', 'toggleMouse', 'paste'}


class BusLost(Exception):
    """Transport failure, not an unreadable node in an otherwise live tree."""


def system_input(params):
    return params.get('useSystemInput') is True


def digest(*parts):
    return hashlib.sha256(json.dumps(parts).encode()).hexdigest()


def action_names(names):
    # Preserve DoAction indices and reserve even names occurring later in the
    # list. A real action called 'action0' must not shadow an anonymous one.
    reserved = set(names)
    seen = set()
    result = []
    for index, name in enumerate(names):
        if not name.strip() or name in seen:
            name = f'action{index}'
            while name in reserved:
                name = '_' + name
            reserved.add(name)
        seen.add(name)
        result.append(name)
    return result


def check_cancelled():
    # NativeClient sends at most one operation at a time. The only other
    # frame while it is pending is cancellation. Never queue input behind it.
    if select.select([sys.stdin], [], [], 0)[0]:
        raise Refusal('NATIVE_CANCELLED', 'Request interrupted; inspect fresh state')


class InputChannel:
    """uinput first: it is compositor-independent. wlr protocols are the fallback."""

    def __init__(self):
        self.kind = None
        self.layout_reader = None
        self.pointer = None
        self.keyboard = None
        try:
            self.layout_reader = input_wlr.VirtualInput()
        except (input_wlr.InputError, ImportError, OSError):
            self.layout_reader = None
        if input_uinput.available():
            self.pointer = input_uinput.UinputPointer()
            self.keyboard = input_uinput.UinputKeyboard()
            self.kind = 'uinput'
        elif self.layout_reader is not None:
            self.pointer = self.layout_reader
            self.keyboard = self.layout_reader
            self.kind = 'wlr-virtual'
        else:
            raise Refusal('UNSUPPORTED_OPERATION', 'No usable input backend for this session')
        # Let the compositor enumerate a freshly created kernel device.
        time.sleep(0.6)

    def layout(self):
        if self.layout_reader is None:
            raise Refusal('UNSUPPORTED_OPERATION', 'Window placement needs a Wayland layout')
        return self.layout_reader.layout()

    def move_fraction(self, fx, fy):
        self.pointer.move_fraction(fx, fy)

    def button(self, name, pressed):
        self.pointer.button(name, pressed)

    def type_text(self, text):
        self.keyboard.type_text(text)

    def press(self, name, modifiers=()):
        self.keyboard.press(name, modifiers)

    def key_event(self, name, pressed, modifiers=()):
        self.keyboard.key_event(name, pressed, modifiers)

    def close(self):
        for device in (self.pointer, self.keyboard):
            if device is not None and device is not self.layout_reader:
                try:
                    device.close()
                except Exception:
                    pass
        if self.layout_reader is not None:
            try:
                self.layout_reader.close()
            except Exception:
                pass
        self.pointer = self.keyboard = self.layout_reader = None


class VirtualSeat:
    """The virtual screen's own seat: pointer and keys exist only inside it."""

    def __init__(self, world):
        session = world.start()
        saved = {key: os.environ.get(key) for key in ('WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR')}
        os.environ.update(session.env())
        try:
            self.device = input_wlr.VirtualInput()
        finally:
            for key, value in saved.items():
                if value is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = value

    def layout(self):
        return self.device.layout()

    def move_fraction(self, fx, fy):
        self.device.move_fraction(fx, fy)

    def button(self, name, pressed):
        self.device.button(name, pressed)

    def type_text(self, text):
        self.device.type_text(text)

    def press(self, name, modifiers=()):
        self.device.press(name, modifiers)

    def key_event(self, name, pressed, modifiers=()):
        self.device.key_event(name, pressed, modifiers)

    def close(self):
        try:
            self.device.close()
        except Exception:
            pass


class World:
    """One computer-use world: its own accessibility bus, screen and seat.

    The real world is the user's desktop, which the agent shares and can only
    drive through consented applications. The virtual world is a headless
    screen the agent owns outright; it runs the user's own files, and only the
    screen, the input seat and the session buses are separate.
    """

    def __init__(self, label, factory=None):
        self.label = label
        self.factory = factory
        self.bus = None
        self.bus_id = None
        self.session = None

    @property
    def virtual(self):
        return self.factory is not None

    @property
    def display_name(self):
        return '虚拟屏' if self.virtual else '真机'

    def start(self):
        """Start the virtual screen on first use, not at helper startup."""
        if self.factory is not None and self.session is None:
            self.session = self.factory()
        return self.session

    def connect(self, timeout):
        if self.bus is not None:
            return self.bus
        address = None
        if self.virtual:
            # The virtual screen hands out its accessibility bus directly; the
            # org.a11y.Bus lookup only exists on a shared desktop bus.
            address = self.start().atspi_address
        if not address:
            session = dbus.SessionBus(private=True)
            try:
                address = session.call_blocking(
                    'org.a11y.Bus', '/org/a11y/bus', 'org.a11y.Bus', 'GetAddress', '', [], timeout=timeout)
            finally:
                session.close()
        bus = dbus.bus.BusConnection(address)
        bus.set_exit_on_disconnect(False)
        try:
            self.bus_id = bus.call_blocking(DBUS, DBUS_PATH, DBUS, 'GetId', '', [], timeout=timeout)
        except (dbus.DBusException, OSError):
            bus.close()
            raise
        self.bus = bus
        return bus

    def close(self):
        if self.bus is not None:
            try:
                self.bus.close()
            except Exception:
                pass
            self.bus = None
        if self.session is not None:
            self.session.close()
            self.session = None


class Desktop:
    def __init__(self, timeout, capture_timeout=25, limit=16 * 1024 * 1024, visual=True):
        self.timeout = timeout
        self.capture_timeout = capture_timeout
        self.image_limit = max(0, limit - 1024) * 3 // 4
        self.visual_discovery = visual
        self.frames = {}
        self.apps = {}
        self.snapshots = {}
        self.worlds = {'real': World('real')}
        self.active = self.worlds['real']
        self.inputs = {}
        self.annotations = annotate.Annotations()
        self.preview = annotate.Preview()
        self.rows = {}
        self.barren = set()

    def enable_virtual(self, size='1280x720'):
        """Provide the virtual screen in addition to the real desktop."""
        width, height = (int(part) for part in size.split('x', 1))
        self.worlds['virtual'] = World('virtual', factory=lambda: virtualscreen.Session(width, height).start())

    # The real desktop keeps the pre-existing attribute names so callers (and
    # tests) that predate the virtual screen still address the same bus.
    @property
    def bus(self):
        return self.worlds['real'].bus

    @bus.setter
    def bus(self, value):
        self.worlds['real'].bus = value

    @property
    def bus_id(self):
        return self.worlds['real'].bus_id

    @bus_id.setter
    def bus_id(self, value):
        self.worlds['real'].bus_id = value

    def world_list(self):
        return [self.worlds['real']] + [self.worlds['virtual']] if 'virtual' in self.worlds \
            else [self.worlds['real']]

    def scope(self, world):
        self.active = world
        return world

    def close(self):
        for device in self.inputs.values():
            try:
                device.close()
            except Exception:
                pass
        self.inputs.clear()
        self.annotations.close()
        self.preview.close()
        for world in self.worlds.values():
            world.close()

    def offer_preview(self):
        """Mirror the virtual screen on the user's desktop once it exists."""
        world = self.worlds.get('virtual')
        if world is not None and world.session is not None:
            self.preview.start(world.session.display, world.session.runtime,
                               world.session.width, world.session.height)

    def annotate(self, world, pid, handle, params, root, name):
        """Show the user which window the agent is working in.

        On the user's own desktop that is a frame around the window. On the
        virtual screen it is the preview panel, which switches from the whole
        screen to the one window at its own resolution and ratio, titled with
        the application name and the world it belongs to.
        """
        if not world.virtual and not self.annotations.available:
            return
        wid = params.get('windowId')
        row = self.rows.get(wid)
        if row is None:
            candidates = [item for item in self.rows.values()
                          if item['appName'] == name and item['isOnScreen']
                          and item['bounds']['width'] > 0 and item['bounds']['height'] > 0]
            if not candidates:
                return
            row = max(candidates, key=lambda item: item['bounds']['width'] * item['bounds']['height'])
        bounds = row['bounds']
        if world.virtual:
            self.offer_preview()
            if bounds['width'] > 0 and bounds['height'] > 0:
                self.preview.focus(name, bounds)
            return
        self.annotations.window(pid, row['title'], (bounds['width'], bounds['height']))

    def rpc(self, ref, interface, method, signature, args):
        check_cancelled()
        bus = self.active.connect(self.timeout)
        try:
            return bus.call_blocking(*ref, interface, method, signature, args, timeout=self.timeout)
        except (dbus.DBusException, OSError) as error:
            if (not bus.get_is_connected() or isinstance(error, ConnectionError) or
                    isinstance(error, dbus.DBusException) and error.get_dbus_name() == DBUS + '.Error.Disconnected'):
                raise BusLost from error
            raise

    def call(self, ref, interface, method, signature='', *args):
        return self.rpc(ref, SPI + interface, method, signature, args)

    def name(self, ref):
        return str(self.rpc(ref, DBUS + '.Properties', 'Get', 'ss', [SPI + 'Accessible', 'Name']))

    def children(self, ref):
        # Never follow an embedded subtree into a different application's bus connection.
        return [(peer, path) for peer, path in self.call(ref, 'Accessible', 'GetChildren') if peer == ref[0]]

    def frames_only(self, ref):
        """True when every frame exposes no readable child node."""
        try:
            frames = self.children(ref)
            for frame in frames:
                for child in self.children(frame):
                    if child[1] == '/org/a11y/atspi/null':
                        continue
                    try:
                        if self.call(child, 'Accessible', 'GetRoleName'):
                            return False
                    except BusLost:
                        raise
                    except dbus.DBusException:
                        continue
            return True
        except BusLost:
            raise
        except dbus.DBusException:
            return False

    def identity(self, ref):
        peer, path = ref
        pid = int(self.rpc((DBUS, DBUS_PATH), DBUS, 'GetConnectionUnixProcessID', 's', [peer]))
        exe = os.readlink(f'/proc/{pid}/exe')
        # Bind consent to the unique connection, not the advertised name or a
        # shared interpreter. A bus restart or another process requires consent.
        return pid, exe, digest('linux-atspi', self.active.bus_id, peer, path, pid, exe)

    def discover(self):
        for world in self.world_list():
            # Enumerating applications must not boot the virtual screen: its
            # session starts when an application is launched or observed there.
            if world.virtual and world.session is None:
                continue
            for entry in self.discover_world(world):
                yield entry

    def discover_world(self, world):
        self.scope(world)
        for peer, path in self.call(REGISTRY, 'Accessible', 'GetChildren'):
            if not peer.startswith(':') or path != REGISTRY[1]:
                continue
            ref = (peer, path)
            try:
                pid, exe, key = self.identity(ref)
                name = self.name(ref) or Path(exe).name
            except (dbus.DBusException, OSError):
                continue  # disconnected, or no verifiable executable
            yield dict(id=key, identity=key, name=name, isRunning=True, pid=pid), ref, exe, world

    def visual_windows(self, world):
        """Compositor windows of one world; never boots the virtual screen."""
        if world.virtual and world.session is None:
            return []
        try:
            return toplevel.windows(world.session if world.virtual else None)
        except (Refusal, virtualscreen.VirtualScreenError):
            return []

    def visual_entry(self, world, pid, rows):
        """One window-backed application row and the data its handle needs."""
        main = max(rows, key=lambda row: row['width'] * row['height'])
        base = (main.get('title') or main.get('app') or str(pid)).strip()
        label = naming.world_name(base, f'{world.display_name}·视觉')
        key = digest('linux-visual', world.label, pid, main.get('app'))
        row = dict(id=key, identity=None, name=label, isRunning=True, pid=pid)
        description = dict(world=world, pid=pid, app=main.get('app'), name=label, key=key, base=base)
        return row, description

    def visual_rows(self, atspi):
        """Discover windows whose processes expose no AT-SPI root."""
        if not self.visual_discovery:
            return []
        known = {}
        for row, _, _, world in atspi:
            known.setdefault(world.label, set()).add(row['pid'])
        found = []
        for world in self.world_list():
            if world.virtual and world.session is None:
                continue
            windows = self.visual_windows(world)
            hidden = known.get(world.label, set())
            for pid in sorted({row['pid'] for row in windows if row['pid'] not in hidden}):
                rows = [row for row in windows if row['pid'] == pid]
                found.append(self.visual_entry(world, pid, rows))
        return found

    def discovery(self, method, params):
        query = params.get('query') or ''
        if query.isspace():
            raise Refusal('INVALID_QUERY', 'Enter a non-blank application query')
        atspi = [entry for entry in self.discover() if entry[0]['id'] not in self.barren]
        visual = self.visual_rows(atspi)
        if method != 'getApp':
            matches = []
            for row, _, _, world in atspi:
                if query.casefold() in row['name'].casefold():
                    # Naming the world is the only honest way for the agent to
                    # know whether a click can reach the user's own screen.
                    label = naming.world_name(row['name'], world.display_name)
                    matches.append(dict(row, name=label, displayName=label))
            for row, _ in visual:
                if query.casefold() in row['name'].casefold():
                    matches.append(dict(row, displayName=row['name']))
            virtual = self.worlds.get('virtual')
            if virtual is not None:
                running = {row['name'].casefold() for row, _, _, _ in atspi}
                running |= {description['base'].casefold() for _, description in visual}
                for entry in virtualscreen.desktop_entries().values():
                    if (query.casefold() in entry['name'].casefold()
                            and entry['name'].casefold() not in running):
                        label = naming.world_name(entry['name'], virtual.display_name)
                        matches.append(dict(id=entry['id'], identity=None,
                                            name=label, displayName=label,
                                            isRunning=False))
            if query and len(matches) > params['maxAppMatches']:
                raise Refusal('TOO_MANY_MATCHES', 'Use a more specific application query')
            return matches
        selector = params['selector']
        matches = [dict(row=row, ref=ref, exe=exe, world=world) for row, ref, exe, world in atspi
                   if selector in (row['id'], str(row['pid']), row['name'])]
        matches += [dict(row=row, visual=description, world=description['world'])
                    for row, description in visual
                    if selector in (row['id'], str(row['pid']), row['name'])]
        if not matches and self.worlds.get('virtual') is not None:
            launched = self.launch_in_session(selector)
            if launched is not None:
                matches = [launched]
        if len(matches) != 1:
            raise Refusal('APP_NOT_FOUND' if not matches else 'AMBIGUOUS_APP', 'Select one running app by id')
        match = matches[0]
        row, world = match['row'], match['world']
        if 'visual' not in match and self.frames_only(match['ref']):
            rows = [raw for raw in self.visual_windows(world) if raw['pid'] == row['pid']]
            if rows:
                row, description = self.visual_entry(world, row['pid'], rows)
                self.barren.add(match['row']['id'])
                match = dict(row=row, visual=description, world=world)
        self.scope(world)
        handle = secrets.token_hex(16)
        if 'visual' in match:
            description = match['visual']
            self.apps[handle] = dict(kind='visual', world=world, pid=description['pid'],
                                     app=description['app'], name=row['name'],
                                     base=description['base'], key=row['id'])
            try:
                exe = os.readlink(f"/proc/{description['pid']}/exe")
            except OSError:
                exe = ''
        else:
            self.apps[handle] = dict(kind='atspi', ref=match['ref'], key=row['id'],
                                     name=row['name'], world=world)
            exe = match['exe']
        result = dict(appHandle=handle, name=row['name'], running=True,
                      authorization=dict(id=row['id'], name=row['name'], executablePath=exe, persistable=False))
        if icon := icon_for(exe):
            result['applicationIcon'] = icon
        return result

    def launch_in_session(self, selector):
        """Start one installed desktop entry inside the virtual screen."""
        world = self.worlds.get('virtual')
        if world is None:
            return None
        entries = [entry for entry in virtualscreen.desktop_entries().values()
                   if selector in (entry['id'], entry['name'], entry['id'] + '.desktop',
                                   naming.world_name(entry['name'], world.display_name))]
        if len(entries) != 1:
            return None
        known = {row['id'] for row, _, _, _ in self.discover_world(world)}
        known_pids = {row['pid'] for row, _, _, _ in self.discover_world(world)}
        known_pids |= {row['pid'] for row in self.visual_windows(world)}
        try:
            world.start().launch_entry(entries[0])
        except OSError as error:
            raise Refusal('APP_NOT_FOUND', f"{entries[0]['name']} cannot start its executable") from error
        self.offer_preview()
        deadline = time.monotonic() + min(self.timeout, 25)
        while time.monotonic() < deadline:
            for row, ref, exe, found in self.discover_world(world):
                if row['id'] not in known:
                    return dict(row=row, ref=ref, exe=exe, world=found)
            windows = self.visual_windows(world)
            for pid in sorted({row['pid'] for row in windows if row['pid'] not in known_pids}):
                rows = [row for row in windows if row['pid'] == pid]
                row, description = self.visual_entry(world, pid, rows)
                return dict(row=row, visual=description, world=world)
            time.sleep(0.2)
        return None

    def windows(self, root, name):
        result = {}
        for ref in self.children(root):
            try:
                title = self.name(ref)
                state = self.call(ref, 'Accessible', 'GetState')[0]
            except dbus.DBusException:
                continue
            try:
                x, y, w, h = self.call(ref, 'Component', 'GetExtents', 'u', 0)
            except dbus.DBusException:
                x = y = w = h = 0
            wid = digest(*ref)
            row = dict(windowId=wid, appName=name, title=title,
                       bounds=dict(x=x, y=y, width=max(0, w), height=max(0, h)),
                       isOnScreen=bool(state & (1 << 25)), onCurrentSpace=None)
            result[wid] = (ref, row)
            self.rows[wid] = row
        return result

    def actions(self, ref):
        interfaces = self.call(ref, 'Accessible', 'GetInterfaces')
        if SPI + 'Action' not in interfaces:
            return []
        names = [str(item[0]) for item in self.call(ref, 'Action', 'GetActions')]
        # Chrome's bulk reply can contain only empty localized strings, while
        # GetName exposes the canonical 'press' and 'showContextMenu' actions.
        for index, name in enumerate(names):
            if not name.strip():
                try:
                    names[index] = str(self.call(ref, 'Action', 'GetName', 'i', index))
                except dbus.DBusException as error:
                    if error.get_dbus_name() not in (DBUS + '.Error.UnknownMethod', DBUS + '.Error.NotSupported'):
                        raise
                    break
        return names

    def observe(self, params, root, windows):
        handle, wid = params['appHandle'], params.get('windowId')
        if wid is not None and wid not in windows:
            raise Refusal('WINDOW_NOT_FOUND', 'Refresh the window list')
        start = windows[wid][0] if wid else root
        limit, depth = min(params['maxElements'], 10000), min(params['maxDepth'], 100)
        lines, nodes, seen = [], {}, set()
        truncated = unreadable = False

        def visit(ref, ancestors):
            nonlocal truncated, unreadable
            if ref in seen:
                return
            seen.add(ref)
            try:
                role = str(self.call(ref, 'Accessible', 'GetRoleName'))
                name = self.name(ref)
                element = f'e{len(nodes) + 1}'
                nodes[element] = (ancestors + [ref], role, name)
                label = '  ' * len(ancestors) + f'[{element}] {role} ' + json.dumps(name, ensure_ascii=False)
                lines.append(label)
                interfaces = self.call(ref, 'Accessible', 'GetInterfaces')
                if SPI + 'EditableText' in interfaces:
                    lines[-1] += ' editable'
                if SPI + 'Text' in interfaces and 'password' not in role.lower():
                    text = self.call(ref, 'Text', 'GetText', 'ii', 0, 4096)
                    if text and text != name:
                        lines[-1] += ' text=' + json.dumps(text, ensure_ascii=False)
                if params.get('details'):
                    lines[-1] += ' actions=' + json.dumps(action_names(self.actions(ref)), ensure_ascii=False)
                if role == 'menu' and not params.get('includeMenus'):
                    return
                for child in self.children(ref):
                    if len(seen) >= limit or len(ancestors) >= depth:
                        truncated = True
                        break
                    visit(child, ancestors + [ref])
            except dbus.DBusException:
                unreadable = True

        visit(start, [])
        snapshot = secrets.token_hex(16)
        self.snapshots[handle] = snapshot, wid, nodes
        return dict(appHandle=handle, windowId=wid, snapshotId=snapshot, tree='\n'.join(lines),
                    windows=[row for _, row in windows.values()], truncated=truncated, hasUnreadableElements=unreadable)

    # -- window-backed applications without AT-SPI -------------------------
    def visual_window_rows(self, entry):
        """Contract rows and compositor data for one visual handle."""
        world = entry['world']
        rows = {}
        for raw in self.visual_windows(world):
            if raw['pid'] != entry['pid']:
                continue
            stable = raw.get('id') or [raw.get('title'), raw['x'], raw['y'], raw['width'], raw['height']]
            wid = digest('linux-visual-window', world.label, entry['pid'], stable)
            rows[wid] = (dict(windowId=wid, appName=entry['name'], title=raw.get('title') or '',
                              bounds=dict(x=raw['x'], y=raw['y'], width=raw['width'], height=raw['height']),
                              isOnScreen=bool(raw.get('visible', True)) and not raw.get('minimized', False),
                              onCurrentSpace=None), raw)
        return rows

    def visual_capture(self, entry, raw):
        world = entry['world']
        size = (raw['width'], raw['height'])
        if world.virtual:
            identifier = f"virtual:{raw['x']},{raw['y']} {raw['width']}x{raw['height']}"
            return portal.validate_image(world.session.capture(identifier, self.capture_timeout), size)
        return toplevel.capture(raw['id'], size, self.capture_timeout, self.image_limit, check_cancelled)

    def visual_tree(self, entry):
        return (f'window {json.dumps(entry["base"], ensure_ascii=False)} — no accessibility tree; '
                'use getScreenshot and coordinate clicks')

    def visual_seat(self, world, params):
        if world.virtual:
            session = world.start()
            if session.seat is None:
                raise Refusal('UNSUPPORTED_OPERATION', 'The virtual screen has no input seat')
            return session.seat
        return self.virtual_input(params)

    def visual_frame(self, params, entry, rows):
        """The captured window a point operation may use."""
        world = entry['world']
        frame = self.frames.get(params['appHandle'])
        wid = params.get('windowId') or (frame[0] if frame else None)
        if wid is None:
            if len(rows) != 1:
                raise Refusal('SCREENSHOT_REQUIRED', 'Capture one window first')
            wid = next(iter(rows))
        if wid not in rows:
            raise Refusal('WINDOW_NOT_FOUND', 'Refresh the selected application windows')
        contract, raw = rows[wid]
        if not world.virtual and not system_input(params):
            raise Refusal('UNSUPPORTED_OPERATION', 'System input is not enabled for this session')
        if frame is None or frame[0] != wid or frame[1] != raw.get('id') or frame[2] != raw:
            raise Refusal('SCREENSHOT_REQUIRED', 'Point input requires a fresh verified frame')
        return wid, contract, raw

    def visual_point(self, params, entry, rows):
        wid, contract, raw = self.visual_frame(params, entry, rows)
        bounds = contract['bounds']
        x, y = float(params['x']), float(params['y'])
        if params.get('relative'):
            x, y = x * bounds['width'], y * bounds['height']
        if not (0 <= x <= bounds['width'] and 0 <= y <= bounds['height']):
            raise Refusal('INVALID_ARGUMENT', 'Point outside the window')
        seat = self.visual_seat(entry['world'], params)
        left, top, width, height = seat.layout()
        if width <= 0 or height <= 0:
            raise Refusal('UNSUPPORTED_OPERATION', 'Unknown layout size for pointer input')
        absolute = (raw['x'] + x, raw['y'] + y)
        seat.move_fraction((absolute[0] - left) / width, (absolute[1] - top) / height)
        if not entry['world'].virtual and self.annotations.available:
            self.annotations.pointer(absolute[0], absolute[1], 'move')
        return wid, absolute, seat

    def visual_operation(self, method, params, entry):
        handle = params['appHandle']
        rows = self.visual_window_rows(entry)
        if method == 'listWindows':
            return [contract for contract, _ in rows.values()]
        if method == 'getState':
            wid = params.get('windowId')
            if wid is not None and wid not in rows:
                raise Refusal('WINDOW_NOT_FOUND', 'Refresh the window list')
            snapshot = secrets.token_hex(16)
            self.snapshots[handle] = snapshot, wid, {}
            return dict(appHandle=handle, windowId=wid, snapshotId=snapshot, tree=self.visual_tree(entry),
                        windows=[contract for contract, _ in rows.values()], truncated=False)
        if method == 'screenshot':
            wid = params.get('windowId')
            if wid is None:
                if len(rows) != 1:
                    raise Refusal('WINDOW_NOT_FOUND', 'Capture one window at a time')
                wid = next(iter(rows))
            if wid not in rows:
                raise Refusal('WINDOW_NOT_FOUND', 'Refresh the selected application windows')
            contract, raw = rows[wid]
            png, w, h = self.visual_capture(entry, raw)
            again = self.visual_window_rows(entry).get(wid)
            if again is None or again[1] != raw:
                raise Refusal('WINDOW_CHANGED', 'Window replaced during capture')
            self.frames[handle] = (wid, again[1].get('id'), dict(again[1]))
            return dict(mimeType='image/png', data=base64.b64encode(png).decode('ascii'),
                        pixelWidth=w, pixelHeight=h, bounds=contract['bounds'], windowId=wid,
                        coordinateSpace='window-points')
        if method == 'mouseMove':
            self.visual_point(params, entry, rows)
            return dict(dispatched=True, hoverRoute='system-pointer', systemPointerMoved=True)
        if method == 'click':
            _, _, seat = self.visual_point(params, entry, rows)
            button = params.get('mouseButton', 'left')
            count = params.get('clickCount', 1)
            hold = params.get('holdMs', 20) / 1000
            for _ in range(count):
                seat.button(button, True)
                time.sleep(hold)
                seat.button(button, False)
                time.sleep(0.03)
            return dict(dispatched=True)
        if method in ('typeText', 'pressKey', 'sendKeyEvent', 'toggleMouse'):
            if not entry['world'].virtual and not system_input(params):
                raise Refusal('UNSUPPORTED_OPERATION', 'System input is not enabled for this session')
            seat = self.visual_seat(entry['world'], params)
            if method == 'typeText':
                seat.type_text(params['text'])
            elif method == 'pressKey':
                seat.press(params['key'], params.get('modifiers') or ())
            elif method == 'sendKeyEvent':
                seat.key_event(params['key'], params['direction'] == 'down', params.get('modifiers') or ())
            else:
                seat.button(params['mouseButton'], params['direction'] == 'down')
            return dict(dispatched=True)
        if method == 'paste':
            raise Refusal('UNSUPPORTED_OPERATION', 'Clipboard paste is unavailable; use typeText instead')
        raise Refusal('UNSUPPORTED_OPERATION',
                      'This window has no accessibility tree; use getScreenshot and coordinate clicks')

    def act(self, method, params, root):
        snapshot, wid, nodes = self.snapshots.get(params['appHandle'], (None, None, {}))
        element = params.get('elementId')
        stale = Refusal('STALE_SNAPSHOT', 'Read the selected accessibility tree again')
        if snapshot != params.get('snapshotId') or wid != params.get('windowId') or element not in nodes:
            raise stale
        chain, role, name = nodes[element]
        # A live object may have been moved or recycled since the observation.
        parent = root
        for child in chain:
            if child != root and child not in self.children(parent):
                raise stale
            parent = child
        ref = chain[-1]
        if role != self.call(ref, 'Accessible', 'GetRoleName') or name != self.name(ref):
            raise stale
        if method == 'setValue':
            if not isinstance(params['value'], str) or SPI + 'EditableText' not in self.call(ref, 'Accessible', 'GetInterfaces'):
                raise Refusal('NOT_EDITABLE', 'setValue requires editable text and a string')
            return dict(dispatched=bool(self.call(ref, 'EditableText', 'SetTextContents', 's', params['value'])))
        return self.dispatch(method, params, ref, role)

    def dispatch(self, method, params, ref, role):
        raw = self.actions(ref)
        actions = action_names(raw)
        if method == 'listActions':
            return actions
        if method == 'performAction':
            if 'argument' in params or params['action'] not in actions:
                raise Refusal('INVALID_ACTION', 'Use an exact listed action without arguments')
            index = actions.index(params['action'])
        else:
            # Do not use the first arbitrary GTK action (e.g. window.close or clipboard.cut).
            index = next((i for i, action in enumerate(actions)
                          if action.casefold() in ('click', 'press', 'activate', 'toggle', 'open')), None)
            if index is None and role in ('button', 'push button') and len(raw) == 1 and not raw[0].strip():
                index = 0
            if index is None:
                return dict(dispatched=False)
        return dict(dispatched=bool(self.call(ref, 'Action', 'DoAction', 'i', index)))

    def visual_window(self, root, name, wid):
        windows = self.windows(root, name)
        window = windows.get(wid)
        if not window:
            raise Refusal('WINDOW_NOT_FOUND', 'Refresh the selected application windows')
        def signature(row):
            return row['title'], row['bounds']['width'], row['bounds']['height']
        row = window[1]
        if not row['isOnScreen'] or min(signature(row)[1:]) <= 0:
            raise Refusal('WINDOW_CHANGED', 'A visible window with known dimensions is required')
        if sum(signature(other) == signature(row) for _, other in windows.values()) != 1:
            raise Refusal('WINDOW_CHANGED', 'Ambiguous accessibility windows')
        return window

    def visual(self, method, params, root, name, key, pid):
        handle, wid = params['appHandle'], params.get('windowId')
        frame = self.frames.pop(handle, None)
        window = self.visual_window(root, name, wid)
        ref, row = window
        bounds = row['bounds']
        size = bounds['width'], bounds['height']
        session = self.active.session
        if method == 'screenshot':
            mode = toplevel.backend(session)
            identifier = None
            if mode == 'portal':
                png, w, h = portal.capture(size, self.capture_timeout, self.image_limit, check_cancelled)
            elif mode in ('verified', 'virtual'):
                identifier = toplevel.resolve(pid, row['title'], size, session)
                png, w, h = toplevel.capture(identifier, size, self.capture_timeout, self.image_limit,
                                             check_cancelled, session)
                if identifier != toplevel.resolve(pid, row['title'], size, session):
                    raise Refusal('WINDOW_CHANGED', 'Window replaced during capture')
            else:
                raise Refusal('UNSUPPORTED_OPERATION', 'No verified single-window capture provider')
            if self.identity(root)[2] != key or self.visual_window(root, name, wid) != window:
                raise Refusal('WINDOW_CHANGED', 'Window changed during sharing; image discarded')
            if identifier:
                self.frames[handle] = window, identifier
            return dict(mimeType='image/png', data=base64.b64encode(png).decode('ascii'),
                        pixelWidth=w, pixelHeight=h, bounds=bounds, windowId=wid, coordinateSpace='window-points')

        # The shared Host already maps screenshot pixels to window units.
        # Hit testing stays on the approved peer. A portal frame deliberately
        # cannot authorize a point operation: the picker provides no PID.
        if frame is None:
            raise Refusal('SCREENSHOT_REQUIRED', 'Point input requires a fresh verified frame, not a portal selection')
        if window != frame[0] or toplevel.resolve(pid, row['title'], size, session) != frame[1]:
            raise Refusal('WINDOW_CHANGED', 'Window changed since capture')
        x, y = params['x'], params['y']
        if not (0 <= x < size[0] and 0 <= y < size[1]):
            raise Refusal('INVALID_ARGUMENT', 'Point outside the window')
        x, y = int(x), int(y)
        try:
            hit = tuple(self.call(ref, 'Component', 'GetAccessibleAtPoint', 'iiu', x, y, 1))
            if hit[0] != root[0] or hit == ref:
                return dict(dispatched=False)
            # Require a path back to this window, not just the same application.
            parent = hit
            target = hit
            role = self.call(hit, 'Accessible', 'GetRoleName')
            for depth in range(64):
                parent = tuple(self.rpc(parent, DBUS + '.Properties', 'Get', 'ss', [SPI + 'Accessible', 'Parent']))
                if parent == ref:
                    break
                if parent[0] != root[0] or parent == root:
                    return dict(dispatched=False)
                # GTK often returns the text label filling the button.
                # Only promote that direct child, never search arbitrary ancestors.
                if depth == 0 and role == 'label':
                    role = self.call(parent, 'Accessible', 'GetRoleName')
                    if role not in ('button', 'push button'):
                        return dict(dispatched=False)
                    target = parent
            else:
                return dict(dispatched=False)
            left, top, width, height = self.call(target, 'Component', 'GetExtents', 'u', 1)
            if not (left <= x < left + width and top <= y < top + height):
                return dict(dispatched=False)
            if tuple(self.call(ref, 'Component', 'GetAccessibleAtPoint', 'iiu', x, y, 1)) != hit:
                raise Refusal('WINDOW_CHANGED', 'Point target changed')
        except dbus.DBusException:
            return dict(dispatched=False)
        if not session and self.annotations.available:
            try:
                _, origin_x, origin_y = toplevel.placement(pid, row['title'], size, None)
                self.annotations.pointer(origin_x + x, origin_y + y, 'click')
            except Refusal:
                pass
        return self.dispatch('click', params, target, role)

    def virtual_input(self, params=None):
        # The virtual screen is the Agent's own seat: driving it cannot move the
        # user's pointer or take the user's focus, so it does not need the
        # shared desktop's explicit system-input switch.
        if not self.active.virtual and not system_input(params or {}):
            raise Refusal('UNSUPPORTED_OPERATION', 'System input is not enabled for this session')
        world = self.active
        device = self.inputs.get(world.label)
        if device is None:
            try:
                device = VirtualSeat(world) if world.virtual else InputChannel()
            except input_wlr.InputError as error:
                raise Refusal(error.code, str(error)) from error
            self.inputs[world.label] = device
        return device

    def layout_point(self, origin, row, params):
        bounds = row['bounds']
        x, y = float(params['x']), float(params['y'])
        if params.get('relative'):
            x, y = x * bounds['width'], y * bounds['height']
        if not (0 <= x <= bounds['width'] and 0 <= y <= bounds['height']):
            raise Refusal('INVALID_ARGUMENT', 'Point outside the window')
        return origin[0] + x, origin[1] + y

    def element_center(self, params, key):
        snapshot, wid, nodes = self.snapshots.get(params['appHandle'], (None, None, {}))
        element = params.get('elementId')
        if snapshot != params.get('snapshotId') or wid != params.get('windowId') or element not in nodes:
            raise Refusal('STALE_SNAPSHOT', 'Read the selected accessibility tree again')
        ref = nodes[element][0][-1]
        left, top, width, height = self.call(ref, 'Component', 'GetExtents', 'u', 1)
        if width <= 0 or height <= 0:
            raise Refusal('WINDOW_CHANGED', 'The element has no visible area')
        return left + width / 2, top + height / 2

    def inject(self, method, params, root, name, key, pid):
        device = self.virtual_input(params)
        if method == 'typeText':
            device.type_text(params['text'])
            return dict(dispatched=True)
        if method == 'paste':
            raise Refusal('UNSUPPORTED_OPERATION', 'Clipboard paste is unavailable; use typeText instead')
        if method == 'pressKey':
            device.press(params['key'], params.get('modifiers') or ())
            return dict(dispatched=True)
        if method == 'sendKeyEvent':
            device.key_event(params['key'], params['direction'] == 'down', params.get('modifiers') or ())
            return dict(dispatched=True)
        if method == 'toggleMouse':
            device.button(params['mouseButton'], params['direction'] == 'down')
            return dict(dispatched=True)
        window = self.visual_window(root, name, params.get('windowId'))
        row = window[1]
        size = row['bounds']['width'], row['bounds']['height']
        # Wayland clients do not learn their global position, so the approved
        # toolkit extents cannot locate the window on screen.
        pid = self.identity(root)[0]
        _, origin_x, origin_y = toplevel.placement(pid, row['title'], size, self.active.session)
        origin = (origin_x, origin_y)
        if 'elementId' in params:
            x, y = self.element_center(params, key)
            x, y = origin[0] + x, origin[1] + y
        else:
            x, y = self.layout_point(origin, row, params)
        if not self.active.virtual and self.annotations.available:
            self.annotations.pointer(x, y, 'click' if method == 'click' else 'move')
        left, top, width, height = device.layout()
        if width <= 0 or height <= 0:
            raise Refusal('UNSUPPORTED_OPERATION', 'Unknown layout size for pointer input')
        device.move_fraction((x - left) / width, (y - top) / height)
        if method == 'mouseMove':
            return dict(dispatched=True, hoverRoute='system-pointer', systemPointerMoved=True)
        if self.frames.get(params['appHandle'], (None,))[0] != window:
            raise Refusal('SCREENSHOT_REQUIRED', 'Point input requires a fresh verified frame')
        button = params.get('mouseButton', 'left')
        hold = int(params.get('holdMs') or 0) / 1000
        for _ in range(int(params.get('clickCount') or 1)):
            device.button(button, True)
            time.sleep(max(0.02, hold))
            device.button(button, False)
            time.sleep(0.05)
        return dict(dispatched=True)

    def request(self, method, params):
        # Only retry operations independent of old peers. Even reads with an
        # app handle need fresh consent; never replay possibly dispatched input.
        for attempt in range(2):
            try:
                return self.operation(method, params)
            except BusLost:
                self.apps.clear()
                self.snapshots.clear()
                self.frames.clear()
                bus, self.bus = self.bus, None
                bus.close()
                if method not in STATUS | DISCOVERY:
                    raise Refusal('APP_ACCESS_REVOKED', 'AT-SPI disconnected; select the app and inspect fresh state')
                if not attempt:
                    continue
                if method in STATUS:
                    return self.status(method, False)
                raise Refusal('ACCESSIBILITY_ERROR', 'AT-SPI disconnected again')

    def status(self, method, available):
        virtual = self.worlds.get('virtual') is not None
        system = available and (
            input_uinput.available() or input_wlr.available() or virtual)
        status = dict(accessibility=available,
                      screenRecording=available and (bool(toplevel.backend()) or virtual),
                      systemInput=system)
        if method == 'permissionStatus':
            return dict(platform='linux', helper=dict(name='AT-SPI'), **status)
        return dict(permissions=status, sessionLocked=None)

    def operation(self, method, params):
        if method in STATUS:
            self.scope(self.worlds['real'])
            try:
                self.call(REGISTRY, 'Accessible', 'GetChildren')
            except (OSError, dbus.DBusException):
                return self.status(method, False)
            return self.status(method, True)
        if method in DISCOVERY:
            return self.discovery(method, params)
        if method == 'applicationIcons':
            return {path: icon for path in dict.fromkeys(params['paths']) if (icon := icon_for(path))}
        if method == 'getActionSchema':
            return dict(type='object', properties=dict(argument={'not': {}}), required=[], additionalProperties=False)
        if method not in ACTIONS | {'getState', 'listWindows', 'screenshot'} | INPUT:
            raise Refusal('UNSUPPORTED_OPERATION', 'Only advertised Linux operations are available')
        handle = params.get('appHandle')
        if handle not in self.apps:
            raise Refusal('APP_ACCESS_REQUIRED', 'Select the application first')
        entry = self.apps[handle]
        if isinstance(entry, dict) and entry.get('kind') == 'visual':
            self.scope(entry['world'])
            return self.visual_operation(method, params, entry)
        system = bool(params.get('useSystemInput'))
        if method not in INPUT and not (method == 'click' and system) and (
                system or (method == 'click' and (params.get('modifiers') or params.get('holdMs')
                                                  or params.get('clickCount', 1) != 1
                                                  or params.get('mouseButton', 'left') != 'left'))):
            raise Refusal('UNSUPPORTED_OPERATION', 'Use system input for modifiers, hold and repeated clicks')
        if isinstance(entry, dict):
            root, key, name, world = entry['ref'], entry['key'], entry['name'], entry['world']
        else:
            root, key, name, world = entry
        self.scope(world)
        pid, _, actual = self.identity(root)
        if actual != key:
            raise Refusal('APP_ACCESS_REVOKED', 'Application changed; select it again')
        if method in INPUT or (method == 'click' and system):
            result = self.inject(method, params, root, name, key, pid)
        elif method == 'screenshot' or (method == 'click' and 'elementId' not in params):
            result = self.visual(method, params, root, name, key, pid)
        elif method in ACTIONS:
            if method != 'listActions':
                self.frames.pop(handle, None)
            result = self.act(method, params, root)
        elif method == 'listWindows':
            result = [row for _, row in self.windows(root, name).values()]
        else:
            self.snapshots.pop(handle, None)
            result = self.observe(params, root, self.windows(root, name))
        # Annotate after the operation so the window cache it refreshed is used.
        self.annotate(world, pid, handle, params, root, name)
        return result


def main():
    limit = int(sys.argv[2])
    deadline = int(sys.argv[3]) / 1000 if len(sys.argv) > 3 else 30
    desktop = Desktop(int(sys.argv[1]) / 1000, max(0.1, deadline - 1), limit)
    # Both worlds are always offered: the real desktop for taking over running
    # applications, and a virtual screen for work the user's screen need not
    # show. The virtual screen starts on first use, not at startup.
    desktop.enable_virtual(os.environ.get('DSH_CUA_VIRTUAL_SCREEN_SIZE', '1280x720'))
    try:
        for line in sys.stdin:
            if not line.strip():
                continue
            frame = json.loads(line)
            if frame.get('type') == 'cancel':
                continue
            reply = {'id': frame['id']}
            try:
                reply['result'] = desktop.request(frame['method'], frame['params'])
            except Refusal as error:
                reply['error'] = dict(code=error.code, message=str(error))
            except input_wlr.InputError as error:
                reply['error'] = dict(code=error.code, message=str(error))
            except (dbus.DBusException, OSError, ValueError, TypeError, OverflowError):
                reply['error'] = dict(code='ACCESSIBILITY_ERROR', message='Check AT-SPI availability and refresh the application')
            data = json.dumps(reply, ensure_ascii=False).encode()
            if len(data) + 1 > limit:
                data = json.dumps(dict(id=frame['id'], error=dict(code='NATIVE_RESPONSE_LIMIT', message='Reduce tree limits'))).encode()
            sys.stdout.buffer.write(data + b'\n')
            sys.stdout.buffer.flush()
    finally:
        desktop.close()


if __name__ == '__main__':
    main()
