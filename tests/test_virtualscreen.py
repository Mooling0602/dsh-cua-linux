"""Offline regressions for the virtual screen and the two-world routing."""
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch

from cua_linux.desktop import Desktop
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
        session.display, session.swaysock = 'wayland-1', '/tmp/sway.sock'
        session.bus_address = 'unix:path=/tmp/session'
        session.atspi_address = 'unix:path=/tmp/at-spi'
        env = session.env()
        self.assertEqual(env['GTK_A11Y'], 'atspi')
        self.assertEqual(env['AT_SPI_BUS_ADDRESS'], 'unix:path=/tmp/at-spi')
        self.assertEqual(env['DBUS_SESSION_BUS_ADDRESS'], 'unix:path=/tmp/session')


if __name__ == '__main__':
    unittest.main()
