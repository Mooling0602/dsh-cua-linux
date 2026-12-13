"""Agent-local DSH native JSONL helper; no system input or screen capture."""
import hashlib
import json
import os
from pathlib import Path
import secrets
import select
import sys

import dbus

SPI = 'org.a11y.atspi.'
REGISTRY = (SPI + 'Registry', '/org/a11y/atspi/accessible/root')
DBUS = 'org.freedesktop.DBus'
DBUS_PATH = '/org/freedesktop/DBus'
ACTIONS = {'listActions', 'performAction', 'invoke', 'click', 'setValue'}
DISCOVERY = {'listApps', 'findApps', 'getApp'}
STATUS = {'getCapabilities', 'permissionStatus'}


class Refusal(Exception):
    def __init__(self, code, message):
        self.code = code
        super().__init__(message)


class BusLost(Exception):
    """Transport failure, not an unreadable node in an otherwise live tree."""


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


class Desktop:
    def __init__(self, timeout):
        self.timeout = timeout
        self.bus = None
        self.apps = {}
        self.snapshots = {}

    def connect(self):
        if self.bus is None:
            session = dbus.SessionBus(private=True)
            try:
                address = session.call_blocking(
                    'org.a11y.Bus', '/org/a11y/bus', 'org.a11y.Bus', 'GetAddress', '', [], timeout=self.timeout)
            finally:
                session.close()
            bus = dbus.bus.BusConnection(address)
            bus.set_exit_on_disconnect(False)
            try:
                self.bus_id = bus.call_blocking(DBUS, DBUS_PATH, DBUS, 'GetId', '', [], timeout=self.timeout)
            except (dbus.DBusException, OSError):
                bus.close()
                raise
            self.bus = bus
        return self.bus

    def rpc(self, ref, interface, method, signature, args):
        check_cancelled()
        bus = self.connect()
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

    def identity(self, ref):
        peer, path = ref
        pid = int(self.rpc((DBUS, DBUS_PATH), DBUS, 'GetConnectionUnixProcessID', 's', [peer]))
        exe = os.readlink(f'/proc/{pid}/exe')
        # Bind consent to the unique connection, not the advertised name or a
        # shared interpreter. A bus restart or another process requires consent.
        return pid, exe, digest('linux-atspi', self.bus_id, peer, path, pid, exe)

    def discover(self):
        for peer, path in self.call(REGISTRY, 'Accessible', 'GetChildren'):
            if not peer.startswith(':') or path != REGISTRY[1]:
                continue
            ref = (peer, path)
            try:
                pid, exe, key = self.identity(ref)
                name = self.name(ref) or Path(exe).name
            except (dbus.DBusException, OSError):
                continue  # disconnected, or no verifiable executable
            yield dict(id=key, identity=key, name=name, isRunning=True, pid=pid), ref, exe

    def discovery(self, method, params):
        query = params.get('query') or ''
        if query.isspace():
            raise Refusal('INVALID_QUERY', 'Enter a non-blank application query')
        if method != 'getApp':
            matches = [row for row, _, _ in self.discover() if query.casefold() in row['name'].casefold()]
            if query and len(matches) > params['maxAppMatches']:
                raise Refusal('TOO_MANY_MATCHES', 'Use a more specific application query')
            return matches
        selector = params['selector']
        matches = [(row, ref, exe) for row, ref, exe in self.discover()
                   if selector in (row['id'], str(row['pid']), row['name'])]
        if len(matches) != 1:
            raise Refusal('APP_NOT_FOUND' if not matches else 'AMBIGUOUS_APP', 'Select one running app by id')
        row, ref, exe = matches[0]
        handle = secrets.token_hex(16)
        self.apps[handle] = (ref, row['id'], row['name'])
        return dict(appHandle=handle, name=row['name'], running=True,
                    authorization=dict(id=row['id'], name=row['name'], executablePath=exe, persistable=False))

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
            result[wid] = (ref, dict(windowId=wid, appName=name, title=title,
                                     bounds=dict(x=x, y=y, width=max(0, w), height=max(0, h)),
                                     isOnScreen=bool(state & (1 << 25)), onCurrentSpace=None))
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

    def request(self, method, params):
        # Only retry operations independent of old peers. Even reads with an
        # app handle need fresh consent; never replay possibly dispatched input.
        for attempt in range(2):
            try:
                return self.operation(method, params)
            except BusLost:
                self.apps.clear()
                self.snapshots.clear()
                bus, self.bus = self.bus, None
                bus.close()
                if method not in STATUS | DISCOVERY:
                    raise Refusal('APP_ACCESS_REVOKED', 'AT-SPI disconnected; select the app and inspect fresh state')
                if not attempt:
                    continue
                if method in STATUS:
                    return self.status(method, False)
                raise Refusal('ACCESSIBILITY_ERROR', 'AT-SPI disconnected again')

    @staticmethod
    def status(method, available):
        status = dict(accessibility=available, screenRecording=False)
        if method == 'permissionStatus':
            return dict(platform='linux', helper=dict(name='AT-SPI'), **status)
        return dict(permissions=status, sessionLocked=None)

    def operation(self, method, params):
        if method in STATUS:
            try:
                self.call(REGISTRY, 'Accessible', 'GetChildren')
            except (OSError, dbus.DBusException):
                return self.status(method, False)
            return self.status(method, True)
        if method in DISCOVERY:
            return self.discovery(method, params)
        if method == 'applicationIcons':
            return {}
        if method == 'getActionSchema':
            return dict(type='object', properties=dict(argument={'not': {}}), required=[], additionalProperties=False)
        if (method not in ACTIONS | {'getState', 'listWindows'} or params.get('useSystemInput') or
                (method == 'click' and ('elementId' not in params or params.get('modifiers') or params.get('holdMs')
                                        or params.get('clickCount', 1) != 1 or params.get('mouseButton', 'left') != 'left'))):
            raise Refusal('UNSUPPORTED_OPERATION', 'Only advertised Linux accessibility operations are available')
        handle = params.get('appHandle')
        if handle not in self.apps:
            raise Refusal('APP_ACCESS_REQUIRED', 'Select the application first')
        root, key, name = self.apps[handle]
        if self.identity(root)[2] != key:
            raise Refusal('APP_ACCESS_REVOKED', 'Application changed; select it again')
        if method in ACTIONS:
            return self.act(method, params, root)
        if method == 'listWindows':
            return [row for _, row in self.windows(root, name).values()]
        self.snapshots.pop(handle, None)
        return self.observe(params, root, self.windows(root, name))


def main():
    desktop = Desktop(int(sys.argv[1]) / 1000)
    limit = int(sys.argv[2])
    for line in sys.stdin:
        frame = json.loads(line)
        if frame.get('type') == 'cancel':
            continue
        reply = {'id': frame['id']}
        try:
            reply['result'] = desktop.request(frame['method'], frame['params'])
        except Refusal as error:
            reply['error'] = dict(code=error.code, message=str(error))
        except (dbus.DBusException, OSError, ValueError, TypeError, OverflowError):
            reply['error'] = dict(code='ACCESSIBILITY_ERROR', message='Check AT-SPI availability and refresh the application')
        data = json.dumps(reply, ensure_ascii=False).encode()
        if len(data) + 1 > limit:
            data = json.dumps(dict(id=frame['id'], error=dict(code='NATIVE_RESPONSE_LIMIT', message='Reduce tree limits'))).encode()
        sys.stdout.buffer.write(data + b'\n')
        sys.stdout.buffer.flush()


if __name__ == '__main__':
    main()
