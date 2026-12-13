"""A virtual screen: a compositor, a bus and a seat of its own.

Applications started here appear on a headless output instead of the user's
desktop, so agent input can never move the user's pointer or take the user's
focus. Nothing here touches /dev/input: pointing comes from the wlroots
virtual pointer protocol.

This is a screen, not a data sandbox: applications read and write the user's
own files and settings. Only the accessibility bus (org.a11y.Bus) and
single-instance activation are its own, so a "second WeChat" does not resolve
to the copy already running on the user's desktop.
"""
import glob
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import stat
import subprocess
import tempfile
import time

from ..errors import Refusal

DARK = '#000000'
LIGHT = '#ffffff'


class VirtualScreenError(Refusal):
    """Report an operation failure without tearing down the JSONL channel."""


def _find(name, patterns):
    found = shutil.which(name)
    if found:
        return found
    for pattern in patterns:
        for candidate in sorted(glob.glob(pattern)):
            if os.access(candidate, os.X_OK):
                return candidate
    raise VirtualScreenError('UNSUPPORTED_OPERATION', f'{name} is not installed')


def color_scheme():
    """The desktop's light or dark preference, if it publishes one."""
    try:
        import dbus
        session = dbus.SessionBus(private=True)
        try:
            settings = session.get_object('org.freedesktop.portal.Desktop',
                                          '/org/freedesktop/portal/desktop')
            value = settings.Read('org.freedesktop.appearance', 'color-scheme',
                                  dbus_interface='org.freedesktop.portal.Settings')
            return int(value)
        finally:
            session.close()
    except Exception:
        return None


def preferred_background(chosen=None):
    """A solid backdrop behind the private desktop: white in light mode,
    black in dark mode. Transparent or blur-behind applications (terminals,
    launchers) need something real underneath, and the compositor's own grey
    shows through as a washed-out band none of them asked for."""
    chosen = (chosen if chosen is not None else os.environ.get('DSH_CUA_VIRTUAL_SCREEN_BG', '')).strip()
    if re.fullmatch(r'#[0-9a-fA-F]{6}', chosen):
        return chosen.lower()
    return LIGHT if color_scheme() == 2 else DARK


def theme_dirs():
    """Where GTK themes can live: the shared data dirs plus the user's own."""
    parts = [part for part in _data_dirs().split(':') if part]
    for part in ('~/.local/share/themes', '~/.themes'):
        parts.append(os.path.expanduser(part))
    return [os.path.join(part, 'themes') for part in parts]


def _gsettings(key):
    try:
        result = subprocess.run(['gsettings', 'get', 'org.gnome.desktop.interface', key],
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, timeout=2, text=True)
    except (OSError, subprocess.SubprocessError):
        return None
    return result.stdout.strip().strip("'") or None


def host_gtk_theme():
    """The user's GTK theme, so a shared-desktop-looking window is not a
    surprise inside the virtual screen. GTK inside a bare compositor has no
    xsettings daemon to ask, and its dconf backend cannot reach the virtual
    screen's bus, so the answer has to be handed over as GTK_THEME."""
    if os.environ.get('DSH_CUA_VIRTUAL_SCREEN_THEME', '1').casefold() in ('0', 'false', 'off'):
        return None
    chosen = os.environ.get('DSH_CUA_VIRTUAL_SCREEN_GTK_THEME') or os.environ.get('GTK_THEME')
    if chosen:
        return chosen
    name = _gsettings('gtk-theme')
    if not name:
        return None
    if color_scheme() == 1:
        for directory in theme_dirs():
            if os.path.isdir(os.path.join(directory, name + '-dark')):
                return name + '-dark'
    return name


def sway_binary():
    return _find('sway', ['/nix/store/*-sway-*/bin/sway'])


def swaymsg_binary():
    return _find('swaymsg', ['/nix/store/*-sway-*/bin/swaymsg'])


def atspi_services():
    override = os.environ.get('DSH_CUA_ATSPI_SERVICES')
    candidates = [override] if override else []
    candidates += ['/usr/share/dbus-1/accessibility-services',
                   '/usr/local/share/dbus-1/accessibility-services']
    candidates += sorted(glob.glob('/nix/store/*-at-spi2-core-*/share/dbus-1/accessibility-services'))
    for candidate in candidates:
        if candidate and os.path.isdir(candidate):
            return candidate
    raise VirtualScreenError('UNSUPPORTED_OPERATION', 'The accessibility registry is not installed')


def grim_binary():
    return _find('grim', ['/nix/store/*-grim-*/bin/grim'])


def available():
    try:
        sway_binary(), grim_binary(), _find('dbus-daemon', [])
    except VirtualScreenError:
        return False
    return bool(os.environ.get('XDG_RUNTIME_DIR'))


def _data_dirs():
    """Data directories that also expose this helper's at-spi activation file."""
    current = os.environ.get('XDG_DATA_DIRS') or '/usr/local/share:/usr/share'
    extra = os.environ.get('DSH_CUA_ATSPI_DATA')
    parts = [part for part in current.split(':') if part]
    if extra and extra not in parts:
        parts.insert(0, extra)
    return ':'.join(parts)


def _application_dirs():
    seen, result = set(), []
    candidates = [os.environ.get('XDG_DATA_DIRS', ''), '/run/current-system/sw/share',
                  '/nix/var/nix/profiles/default/share', str(Path.home() / '.local/share'),
                  '/usr/share', '/usr/local/share']
    for entry in candidates:
        for root in entry.split(':'):
            if root and root not in seen:
                seen.add(root)
                result.append(os.path.join(root, 'applications'))
    return [path for path in result if os.path.isdir(path)]


def _parse_desktop(path):
    """Return (id, name, argv) for one launchable desktop entry, or None."""
    try:
        with open(path, encoding='utf-8', errors='replace') as handle:
            lines = handle.read().splitlines()
    except OSError:
        return None
    in_group = False
    fields = {}
    for line in lines:
        stripped = line.strip()
        if stripped.startswith('['):
            in_group = stripped == '[Desktop Entry]'
            continue
        if not in_group or '=' not in stripped or stripped.startswith('#'):
            continue
        key, value = stripped.split('=', 1)
        fields.setdefault(key.strip(), value.strip())
    if fields.get('Type') != 'Application' or fields.get('NoDisplay') == 'true':
        return None
    if fields.get('Terminal') == 'true':
        return None
    try_exec = fields.get('TryExec')
    if try_exec and not shutil.which(try_exec):
        return None
    name, command = fields.get('Name'), fields.get('Exec')
    if not name or not command:
        return None
    argv = [part for part in shlex.split(command) if not part.startswith('%')]
    if not argv:
        return None
    entry_id = os.path.basename(path)[:-len('.desktop')] if path.endswith('.desktop') else os.path.basename(path)
    return dict(id=entry_id, name=name, argv=argv, path=path)


def desktop_entries():
    """Installed launchable applications, keyed by desktop id."""
    found = {}
    for directory in _application_dirs():
        for path in sorted(glob.glob(os.path.join(directory, '**', '*.desktop'), recursive=True)):
            entry = _parse_desktop(path)
            if entry and entry['id'] not in found:
                found[entry['id']] = entry
    return found


class Session:
    """One headless wlroots session with a fixed output size."""

    def __init__(self, width=1280, height=720, background=None):
        self.width, self.height = width, height
        self.background = background
        self.gtk_theme = None
        self.runtime = tempfile.mkdtemp(prefix='dsh-desktop-')
        self.display = None
        self.swaysock = None
        self.bus_address = None
        self.sway = None
        self.bus = None
        self.a11y = None
        self.atspi_address = None
        self.apps = []
        self._empty_since = None
        self.seat = None
        self._log = tempfile.TemporaryFile()

    # -- lifecycle ---------------------------------------------------------
    def _base_env(self):
        return dict(os.environ, XDG_RUNTIME_DIR=self.runtime, XDG_DATA_DIRS=_data_dirs(),
                    DBUS_SESSION_BUS_ADDRESS=self.bus_address or '',
                    AT_SPI_BUS_ADDRESS=self.atspi_address or '',
                    XDG_SESSION_TYPE='wayland', XDG_CURRENT_DESKTOP='sway',
                    XDG_SESSION_DESKTOP='sway')

    def env(self):
        if self.display is None or self.bus_address is None:
            raise VirtualScreenError('UNSUPPORTED_OPERATION', 'The virtual screen is not running')
        # Toolkits only expose accessibility when a session says it is wanted.
        env = dict(self._base_env(), WAYLAND_DISPLAY=self.display, SWAYSOCK=self.swaysock,
                   AT_SPI_BUS_ADDRESS=self.atspi_address or '',
                   GTK_A11Y='atspi', NO_AT_BRIDGE='0',
                   QT_LINUX_ACCESSIBILITY_ALWAYS_ON='1')
        if self.gtk_theme:
            env['GTK_THEME'] = self.gtk_theme
        return env

    def start(self, timeout=20):
        try:
            return self._start(timeout)
        except BaseException:
            # World.start has not received the session yet, even on SIGTERM.
            self.close()
            raise

    def _start(self, timeout):
        self.background = preferred_background(self.background)
        self.gtk_theme = host_gtk_theme()
        with open(os.path.join(self.runtime, 'sway.conf'), 'w') as handle:
            handle.write('default_border none\n')
            handle.write(f'output HEADLESS-1 bg {self.background} solid_color\n')
        self._start_bus()
        env = dict(self._base_env(), WLR_BACKENDS='headless', WLR_HEADLESS_OUTPUTS='1',
                   WLR_LIBINPUT_NO_DEVICES='1', WLR_RENDERER_ALLOW_SOFTWARE='1',
                   LIBGL_ALWAYS_SOFTWARE='1')
        for key in ('WAYLAND_DISPLAY', 'DISPLAY', 'SWAYSOCK'):
            env.pop(key, None)
        self.sway = subprocess.Popen(
            [sway_binary(), '-d', '-c', os.path.join(self.runtime, 'sway.conf')],
            env=env, stdout=self._log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            sockets = sorted(name for name in os.listdir(self.runtime)
                             if name.startswith('wayland-') and not name.endswith('.lock')
                             and stat.S_ISSOCK(os.stat(os.path.join(self.runtime, name)).st_mode))
            if sockets:
                self.display = sockets[-1]
                self._wait_ready()
                self._start_accessibility()
                self._hold_seat()
                return self
            if self.sway.poll() is not None:
                raise VirtualScreenError('SCREENSHOT_FAILED', "The virtual screen's compositor exited during startup")
            time.sleep(0.05)
        raise VirtualScreenError('SCREENSHOT_FAILED', "The virtual screen's compositor did not start")

    def _hold_seat(self):
        """Keep a keyboard and pointer on the seat for the session's lifetime.

        Chromium-family applications abort when a seat cannot provide either
        capability, and the Agent may never enable input in this session, so
        the session itself holds both devices instead of waiting for a click.
        """
        saved = {key: os.environ.get(key) for key in ('WAYLAND_DISPLAY', 'XDG_RUNTIME_DIR')}
        os.environ.update(WAYLAND_DISPLAY=self.display, XDG_RUNTIME_DIR=self.runtime)
        try:
            from ..input import wlr
            self.seat = wlr.VirtualInput()
            self.seat.hold_seat()
        except Exception:
            # A screen without input devices stays usable for accessible apps.
            self.seat = None
        finally:
            for key, value in saved.items():
                if value is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = value

    def _start_bus(self):
        daemon = _find('dbus-daemon', [])
        # Activated portals can outlive their bus. Keep them in a private group.
        self.bus = subprocess.Popen([daemon, '--session', '--nofork', '--print-address=1'],
                                    process_group=0,
                                    env=dict(os.environ, XDG_RUNTIME_DIR=self.runtime,
                                             XDG_DATA_DIRS=_data_dirs()),
                                    stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                    stdin=subprocess.DEVNULL, text=True)
        line = self.bus.stdout.readline().strip()
        if not line.startswith('unix:') and not line.startswith('tcp:'):
            raise VirtualScreenError('UNSUPPORTED_OPERATION', 'The session bus did not start')
        self.bus_address = line

    def _start_accessibility(self):
        """Run a private accessibility bus with its own registry.

        The upstream launcher hands the bus to dbus-broker, whose activation
        goes through systemd; a headless virtual screen has no user manager,
        so the registry would never start. A plain dbus-daemon activates the
        registry directly, and AT_SPI_BUS_ADDRESS lets clients skip the
        org.a11y.Bus lookup entirely.
        """
        socket = os.path.join(self.runtime, 'at-spi', 'bus_0')
        os.makedirs(os.path.dirname(socket), mode=0o700)
        # Known before the daemon starts, so the registry it activates inherits it.
        self.atspi_address = f'unix:path={socket}'
        config = os.path.join(self.runtime, 'at-spi.conf')
        with open(config, 'w') as handle:
            handle.write(f'''<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>accessibility</type>
  <listen>unix:path={socket}</listen>
  <auth>EXTERNAL</auth>
  <servicedir>{atspi_services()}</servicedir>
  <policy context="default">
    <allow user="*"/>
    <allow send_destination="*"/>
    <allow receive_type="method_call"/>
    <allow receive_type="method_return"/>
    <allow receive_type="error"/>
    <allow receive_type="signal"/>
    <allow own="*"/>
  </policy>
</busconfig>
''')
        daemon = _find('dbus-daemon', [])
        self.a11y = subprocess.Popen([daemon, '--config-file=' + config, '--nofork', '--print-address=1'],
                                     env=self._base_env(), stdin=subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=self._log, text=True)
        line = self.a11y.stdout.readline().strip()
        if not line.startswith('unix:'):
            raise VirtualScreenError('UNSUPPORTED_OPERATION', 'The accessibility bus did not start')
        self.atspi_address = line

    def _wait_ready(self):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            candidates = sorted(glob.glob(os.path.join(self.runtime, 'sway-ipc.*.sock')))
            if candidates:
                self.swaysock = candidates[0]
                try:
                    self.swaymsg(f'output HEADLESS-1 resolution {self.width}x{self.height}')
                    self.swaymsg(f'output HEADLESS-1 bg {self.background} solid_color')
                    return
                except (OSError, subprocess.SubprocessError):
                    pass
            time.sleep(0.1)
        raise VirtualScreenError('SCREENSHOT_FAILED', "The virtual screen's compositor never answered")

    def finished(self):
        """Do not mistake a launcher that forked a GUI for a closed app."""
        if self.sway.poll() is not None:
            return True
        if any(app.poll() is None for app in self.apps):
            return False
        now = time.monotonic()
        if self._empty_since is None:
            self._empty_since = now
        elif now - self._empty_since >= 2:
            self._empty_since = None
            try:
                return not self.windows()
            except (Refusal, ValueError, OSError):
                return False  # A failed query is not evidence that the screen is empty.
        return False

    def close(self):
        if self.seat is not None:
            try:
                self.seat.close()
            except Exception:
                pass
            self.seat = None
        # All children share one deadline inside NativeClient's shutdown grace.
        children = [p for p in (*self.apps, self.a11y, self.sway, self.bus) if p is not None]
        for process in children:
            if process.poll() is not None:
                continue
            if process is self.bus:
                try:
                    os.killpg(process.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            else:
                process.terminate()
        deadline = time.monotonic() + 1
        for process in children:
            try:
                process.wait(timeout=max(0, deadline - time.monotonic()))
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
            if process.stdout is not None:
                process.stdout.close()
        self.apps.clear()
        self.a11y = self.sway = self.bus = None
        self._log.close()
        # Never recurse into a live document portal. Its FUSE mount can take
        # a moment to disappear after the private bus stops.
        deadline = time.monotonic() + 0.75
        while os.path.ismount(os.path.join(self.runtime, 'doc')):
            if time.monotonic() >= deadline:
                return
            time.sleep(0.025)
        shutil.rmtree(self.runtime, ignore_errors=True)

    # -- applications ------------------------------------------------------
    def launch(self, argv, env=None):
        child = subprocess.Popen(argv, env=env or self.env(), stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL,
                                 start_new_session=True)
        self.apps.append(child)
        self._empty_since = None
        return child

    def launch_entry(self, entry):
        return self.launch(entry['argv'])

    # -- compositor queries ------------------------------------------------
    def swaymsg(self, *args):
        try:
            result = subprocess.run([swaymsg_binary(), *args], env=self.env(),
                                    stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                    stderr=subprocess.DEVNULL, timeout=10)
        except subprocess.TimeoutExpired as error:
            raise VirtualScreenError('SCREENSHOT_FAILED', 'Virtual compositor timed out') from error
        if result.returncode != 0:
            raise VirtualScreenError('SCREENSHOT_FAILED', "The virtual screen's compositor did not answer")
        return result.stdout.decode()

    def windows(self):
        found = []

        def walk(node):
            for key in ('nodes', 'floating_nodes'):
                for child in node.get(key, []):
                    walk(child)
            if (node.get('pid') or 0) > 0:
                rect = node['rect']
                # Sway's rect includes server-side borders on floating dialogs.
                # window_rect is the AT-SPI client area, relative to rect.
                client = node.get('window_rect')
                if client and client['width'] > 0 and client['height'] > 0:
                    rect = dict(x=rect['x'] + client['x'], y=rect['y'] + client['y'],
                                width=client['width'], height=client['height'])
                found.append(dict(pid=node['pid'],
                                  app=node.get('app_id') or node.get('window_properties', {}).get('class'),
                                  title=node.get('name'), x=rect['x'], y=rect['y'],
                                  width=rect['width'], height=rect['height'], id=node.get('id')))

        walk(json.loads(self.swaymsg('-t', 'get_tree')))
        return found

    def placement(self, pid, title, size):
        """Trusted screen position of the one window this PID and size identify."""
        matches = [row for row in self.windows()
                   if row['pid'] == pid and (row['width'], row['height']) == tuple(size)
                   and (title is None or row['title'] == title)]
        if len(matches) != 1:
            raise VirtualScreenError('WINDOW_CHANGED', 'No unique window matches the approved process')
        row = matches[0]
        return f"virtual:{row['x']},{row['y']} {row['width']}x{row['height']}", row['x'], row['y']

    def capture(self, identifier, timeout):
        if not identifier.startswith('virtual:'):
            raise VirtualScreenError('UNSUPPORTED_OPERATION', 'Unrecognized window identifier')
        geometry = identifier[len('virtual:'):]
        result = subprocess.run([grim_binary(), '-g', geometry, '-'], env=self.env(),
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, timeout=timeout)
        if result.returncode != 0:
            raise VirtualScreenError('SCREENSHOT_FAILED', 'The virtual screen did not return an image')
        return result.stdout

    def logs(self):
        self._log.seek(0)
        return self._log.read().decode(errors='replace')[-3000:]
