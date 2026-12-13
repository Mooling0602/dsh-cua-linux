"""Offline regressions for the virtual screen and the two-world routing."""
from io import BytesIO
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from cua_linux import cli
from cua_linux.desktop import Desktop
from cua_linux.errors import Refusal
from cua_linux.input.channels import VirtualSeat
from cua_linux.session import virtualscreen
from cua_linux.world import World


class DesktopEntryTests(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.TemporaryDirectory()
        apps = Path(self.root.name, 'applications')
        apps.mkdir()
        self.apps = apps
        os.environ['XDG_DATA_DIRS'] = self.root.name
        self.addCleanup(os.environ.pop, 'XDG_DATA_DIRS', None)
        self.addCleanup(self.root.cleanup)

    def write(self, name, body):
        (self.apps / name).write_text(body)

    def test_parses_a_plain_application(self):
        self.write('probe.desktop', '[Desktop Entry]\nType=Application\nName=Probe\nExec=/bin/probe --flag %U\n')
        entry = virtualscreen.desktop_entries()['probe']
        self.assertEqual(entry['name'], 'Probe')
        self.assertEqual(entry['argv'], ['/bin/probe', '--flag'])

    def test_hidden_and_terminal_entries_are_not_launchable(self):
        self.write('hidden.desktop', '[Desktop Entry]\nType=Application\nName=Hidden\nExec=/bin/x\nNoDisplay=true\n')
        self.write('term.desktop', '[Desktop Entry]\nType=Application\nName=Term\nExec=/bin/x\nTerminal=true\n')
        entries = virtualscreen.desktop_entries()
        self.assertNotIn('hidden', entries)
        self.assertNotIn('term', entries)

    def test_duplicate_ids_keep_the_first_data_directory(self):
        self.write('probe.desktop', '[Desktop Entry]\nType=Application\nName=First\nExec=/bin/one\n')
        other = tempfile.TemporaryDirectory()
        self.addCleanup(other.cleanup)
        apps = Path(other.name, 'applications')
        apps.mkdir()
        (apps / 'probe.desktop').write_text('[Desktop Entry]\nType=Application\nName=Second\nExec=/bin/two\n')
        os.environ['XDG_DATA_DIRS'] = f'{self.root.name}:{other.name}'
        self.assertEqual(virtualscreen.desktop_entries()['probe']['name'], 'First')


class SessionPlacementTests(unittest.TestCase):
    def setUp(self):
        self.session = virtualscreen.Session(1280, 720)
        self.addCleanup(self.session.close)

    def test_floating_dialog_uses_client_area_not_bordered_container(self):
        node = dict(pid=42, name='Dialog', rect=dict(x=345, y=275, width=590, height=171),
                    window_rect=dict(x=2, y=0, width=586, height=169))
        self.session.swaymsg = Mock(return_value=json.dumps(dict(floating_nodes=[node])))
        self.assertEqual(self.session.placement(42, 'Dialog', (586, 169)),
                         ('virtual:347,275 586x169', 347, 275))
        with self.assertRaises(Refusal) as caught:
            self.session.placement(42, 'Dialog', (590, 171))
        self.assertEqual(caught.exception.code, 'WINDOW_CHANGED')

    def test_partial_start_is_reaped_even_on_termination(self):
        with patch.object(self.session, '_start', side_effect=SystemExit(0)), self.assertRaises(SystemExit):
            self.session.start()
        self.assertFalse(Path(self.session.runtime).exists())
        self.assertTrue(self.session._log.closed)

    def test_last_app_exit_waits_for_forked_windows_and_ignores_query_failures(self):
        s = self.session
        s.sway = Mock()
        s.sway.poll.return_value = None
        s.apps = [Mock()]
        s.apps[0].poll.return_value = None
        self.assertFalse(s.finished())
        s.apps[0].poll.return_value = 0
        s.windows = Mock(side_effect=[[dict(pid=10)], Refusal('SCREENSHOT_FAILED', 'timeout'), []])
        with patch('time.monotonic', side_effect=[0, 2, 3, 5, 6, 8]):
            self.assertEqual([s.finished() for _ in range(6)], [False] * 5 + [True])
        s.sway.poll.return_value = 0
        self.assertTrue(s.finished())

    def test_never_descend_into_active_document_portal(self):
        with patch('os.path.ismount', return_value=True), patch('time.monotonic', side_effect=[0, 1, 2]), \
                patch('shutil.rmtree') as remove:
            self.session.close()
            remove.assert_not_called()

    def test_placement_claims_the_one_window_matching_pid_and_size(self):
        self.session.windows = Mock(return_value=[
            dict(pid=7, title='Probe', x=10, y=20, width=300, height=200),
            dict(pid=7, title='Menu', x=0, y=0, width=100, height=100),
        ])
        identifier, x, y = self.session.placement(7, 'Probe', (300, 200))
        self.assertEqual((x, y), (10, 20))
        self.assertEqual(identifier, 'virtual:10,20 300x200')

    def test_ambiguous_or_missing_windows_are_refused(self):
        self.session.windows = Mock(return_value=[
            dict(pid=7, title='Probe', x=0, y=0, width=300, height=200),
            dict(pid=7, title='Probe', x=400, y=0, width=300, height=200),
        ])
        with self.assertRaises(virtualscreen.VirtualScreenError) as caught:
            self.session.placement(7, 'Probe', (300, 200))
        self.assertEqual(caught.exception.code, 'WINDOW_CHANGED')

    def test_capture_refuses_foreign_identifiers(self):
        with self.assertRaises(virtualscreen.VirtualScreenError):
            self.session.capture('umbriel:abc', 5)


class ChannelTests(unittest.TestCase):
    def test_changed_dialog_does_not_disconnect_the_next_request(self):
        frames = [json.dumps(dict(id=i, method=method, params={}))
                  for i, method in enumerate(('screenshot', 'listWindows'))]
        output = BytesIO()
        with patch.object(cli, 'Desktop') as desktop, patch.object(cli, 'requests', return_value=frames), \
                patch.object(cli.signal, 'signal'), patch.object(cli.sys, 'argv', ['helper', '500', '65536']), \
                patch.object(cli.sys, 'stdout', Mock(buffer=output)):
            desktop.return_value.request.side_effect = [
                virtualscreen.VirtualScreenError('WINDOW_CHANGED', 'Ambiguous dialog'), []]
            cli.main()
        failed, succeeded = map(json.loads, output.getvalue().splitlines())
        self.assertEqual(failed['error']['code'], 'WINDOW_CHANGED')
        self.assertEqual(succeeded, dict(id=1, result=[]))
        desktop.return_value.close.assert_called_once()


class WorldRoutingTests(unittest.TestCase):
    def setUp(self):
        self.desktop = Desktop(1, visual=False)
        self.enterContext(patch('cua_linux.desktop.check_cancelled'))

    def test_virtual_world_starts_only_when_used(self):
        factory = Mock()
        world = World('virtual', factory=factory)
        self.assertFalse(world.virtual is False)
        self.assertEqual(factory.call_count, 0)
        self.assertIsNone(world.session)

    def test_virtual_cleanup_preserves_real_handles_and_input(self):
        d = self.desktop
        d.enable_virtual()
        world = d.scope(d.worlds['virtual'])
        world.session = session = Mock()
        d.preview = Mock()
        d.apps = {label: dict(world=w) for label, w in d.worlds.items()}
        d.frames = dict.fromkeys(d.apps)
        d.snapshots = dict.fromkeys(d.apps)
        real, private = Mock(), Mock()
        d.inputs = dict(real=real, virtual=private)
        d.close_virtual()
        d.preview.close.assert_called_once()
        session.close.assert_called_once()
        private.close.assert_called_once()
        real.close.assert_not_called()
        for cache in (d.inputs, d.apps, d.frames, d.snapshots):
            self.assertEqual(list(cache), ['real'])
        self.assertIs(d.active, d.worlds['real'])
        self.assertIsNone(world.session)
        d.close_virtual()
        session.close.assert_called_once()

    def test_dialog_preview_uses_compositor_origin(self):
        d = self.desktop
        d.enable_virtual()
        world = d.worlds['virtual']
        world.session = Mock()
        world.session.placement.return_value = ('virtual:347,275 586x169', 347, 275)
        d.preview = Mock()
        d.rows['dialog'] = dict(title='Dialog', bounds=dict(x=0, y=0, width=586, height=169))
        d.annotate(world, 42, 'h', {'windowId': 'dialog'}, None, 'Dolphin')
        d.preview.focus.assert_called_once_with('Dolphin', dict(x=347, y=275, width=586, height=169))

    def test_enable_virtual_registers_without_starting_it(self):
        self.desktop.enable_virtual('800x600')
        self.assertEqual([world.label for world in self.desktop.world_list()], ['real', 'virtual'])
        self.assertIsNone(self.desktop.worlds['virtual'].session)

    def test_app_grant_keeps_its_world(self):
        self.desktop.enable_virtual()
        virtual = self.desktop.worlds['virtual']
        self.desktop.apps['h'] = (('peer', '/root'), 'id', 'app', virtual)
        self.desktop.scope(virtual)
        self.assertEqual(self.desktop.active.label, 'virtual')

    def test_virtual_seat_is_not_the_shared_seat(self):
        self.desktop.enable_virtual()
        session = Mock()
        session.env.return_value = dict(os.environ, WAYLAND_DISPLAY='wayland-9', XDG_RUNTIME_DIR='/tmp/x')
        world = self.desktop.worlds['virtual']
        world.session = session
        with patch('cua_linux.input.channels.wlr.VirtualInput') as device:
            seat = VirtualSeat(world)
        seat.move_fraction(0.5, 0.5)
        device.return_value.move_fraction.assert_called_once_with(0.5, 0.5)
        # The shared process environment is left exactly as it was.
        self.assertNotEqual(os.environ.get('WAYLAND_DISPLAY'), 'wayland-9')


class BackdropTests(unittest.TestCase):
    def setUp(self):
        self.addCleanup(os.environ.pop, 'DSH_CUA_VIRTUAL_SCREEN_BG', None)

    def test_light_and_dark_preferences_pick_white_and_black(self):
        with patch.object(virtualscreen, 'color_scheme', return_value=2):
            self.assertEqual(virtualscreen.preferred_background(), virtualscreen.LIGHT)
        with patch.object(virtualscreen, 'color_scheme', return_value=1):
            self.assertEqual(virtualscreen.preferred_background(), virtualscreen.DARK)
        with patch.object(virtualscreen, 'color_scheme', return_value=None):
            self.assertEqual(virtualscreen.preferred_background(), virtualscreen.DARK)

    def test_override_wins_and_invalid_values_fall_back(self):
        os.environ['DSH_CUA_VIRTUAL_SCREEN_BG'] = '#123ABC'
        self.assertEqual(virtualscreen.preferred_background(), '#123abc')
        os.environ['DSH_CUA_VIRTUAL_SCREEN_BG'] = 'blue'
        with patch.object(virtualscreen, 'color_scheme', return_value=1):
            self.assertEqual(virtualscreen.preferred_background(), virtualscreen.DARK)
        self.assertEqual(virtualscreen.preferred_background('#ffffff'), virtualscreen.LIGHT)


class ThemeTests(unittest.TestCase):
    def setUp(self):
        for key in ('GTK_THEME', 'DSH_CUA_VIRTUAL_SCREEN_THEME', 'DSH_CUA_VIRTUAL_SCREEN_GTK_THEME'):
            os.environ.pop(key, None)
            self.addCleanup(os.environ.pop, key, None)

    def test_explicit_theme_wins(self):
        os.environ['GTK_THEME'] = 'Breeze'
        self.assertEqual(virtualscreen.host_gtk_theme(), 'Breeze')
        os.environ['DSH_CUA_VIRTUAL_SCREEN_GTK_THEME'] = 'Adwaita'
        self.assertEqual(virtualscreen.host_gtk_theme(), 'Adwaita')

    def test_theme_comes_from_the_desktop_setting(self):
        with patch.object(virtualscreen, '_gsettings', return_value='adw-gtk3'), \
                patch.object(virtualscreen, 'color_scheme', return_value=2):
            self.assertEqual(virtualscreen.host_gtk_theme(), 'adw-gtk3')

    def test_dark_variant_is_chosen_when_the_theme_ships_one(self):
        with tempfile.TemporaryDirectory() as root:
            Path(root, 'adw-gtk3-dark').mkdir()
            with patch.object(virtualscreen, '_gsettings', return_value='adw-gtk3'), \
                    patch.object(virtualscreen, 'color_scheme', return_value=1), \
                    patch.object(virtualscreen, 'theme_dirs', return_value=[root]):
                self.assertEqual(virtualscreen.host_gtk_theme(), 'adw-gtk3-dark')

    def test_adoption_can_be_switched_off(self):
        os.environ['DSH_CUA_VIRTUAL_SCREEN_THEME'] = '0'
        self.assertIsNone(virtualscreen.host_gtk_theme())

    def test_session_env_carries_the_theme(self):
        session = virtualscreen.Session(1280, 720)
        self.addCleanup(session.close)
        session.gtk_theme = 'adw-gtk3'
        session.display, session.swaysock = 'wayland-1', '/tmp/sway.sock'
        session.bus_address = 'unix:path=/tmp/session'
        session.atspi_address = 'unix:path=/tmp/at-spi'
        self.assertEqual(session.env()['GTK_THEME'], 'adw-gtk3')


class EnvironmentTests(unittest.TestCase):
    def test_accessibility_services_fall_back_to_distro_paths(self):
        with patch.dict(os.environ, {}, clear=True), \
                patch.object(virtualscreen.glob, 'glob', return_value=[]), \
                patch.object(virtualscreen.os.path, 'isdir',
                             side_effect=lambda path: path == '/usr/share/dbus-1/accessibility-services'):
            self.assertEqual(virtualscreen.atspi_services(),
                             '/usr/share/dbus-1/accessibility-services')

    def test_session_env_enables_toolkit_accessibility(self):
        session = virtualscreen.Session(1280, 720)
        self.addCleanup(session.close)
        session.display, session.swaysock = 'wayland-1', '/tmp/sway.sock'
        session.bus_address = 'unix:path=/tmp/session'
        session.atspi_address = 'unix:path=/tmp/at-spi'
        env = session.env()
        self.assertEqual(env['GTK_A11Y'], 'atspi')
        self.assertEqual(env['AT_SPI_BUS_ADDRESS'], 'unix:path=/tmp/at-spi')
        self.assertEqual(env['DBUS_SESSION_BUS_ADDRESS'], 'unix:path=/tmp/session')


if __name__ == '__main__':
    unittest.main()
