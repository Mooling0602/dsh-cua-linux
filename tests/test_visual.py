"""Offline: never request a real portal or touch a desktop session."""
import base64
from io import BytesIO
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, patch

from PIL import Image

from cua_linux.apps import application_name
from cua_linux.capture import portal, toplevel
from cua_linux.constants import SPI
from cua_linux.desktop import Desktop
from cua_linux.errors import Refusal
from cua_linux.icons import generic_icon, icon_for


class IconTests(TestCase):
    def test_executable_artwork_and_fallback(self):
        with TemporaryDirectory() as root, patch.dict(os.environ, XDG_DATA_DIRS=''):
            os.environ['XDG_DATA_DIRS'] = root
            exe = Path(root) / '.example-wrapped'
            self.assertIsNone(icon_for(str(exe)))
            exe.touch(mode=0o755)
            icon = Path(root) / 'icons/hicolor/128x128/apps/example.png'
            icon.parent.mkdir(parents=True)
            icon.write_bytes(b'broken')
            self.assertEqual(icon_for(str(exe)), generic_icon())
            Image.new('RGB', (128, 128), 'blue').save(icon)
            icons = Desktop(1).request('applicationIcons', {'paths': [str(exe), 'relative', str(icon)]})
            self.assertEqual(list(icons), [str(exe)])
            data = icons[str(exe)]
            self.assertNotEqual(data, generic_icon())
            self.assertLessEqual(len(data), 65536)
            self.assertEqual(Image.open(BytesIO(base64.b64decode(data.split(',')[1]))).size, (64, 64))

    def test_desktop_entry_supplies_application_name_and_icon(self):
        with TemporaryDirectory() as root:
            share = Path(root)
            (share / 'applications').mkdir(parents=True)
            (share / 'bin').mkdir()
            exe = share / 'bin' / 'chrome'
            exe.touch(mode=0o755)
            (share / 'applications' / 'google-chrome.desktop').write_text(
                '[Desktop Entry]\nName=Google Chrome\nIcon=google-chrome\n'
                f'Exec={exe}\n', encoding='utf-8')
            icon = share / 'icons/hicolor/64x64/apps/google-chrome.png'
            icon.parent.mkdir(parents=True)
            Image.new('RGB', (64, 64), 'blue').save(icon)
            with patch.dict(os.environ, {'XDG_DATA_DIRS': str(share)}):
                self.assertEqual(
                    application_name('google-chrome', 'GitHub - Chrome', str(exe)),
                    'Google Chrome')
                self.assertNotEqual(icon_for(str(exe)), generic_icon())

    def test_without_desktop_entry_keeps_window_title(self):
        with patch.dict(os.environ, {'XDG_DATA_DIRS': '/nonexistent'}):
            self.assertEqual(application_name('wechat', '微信', None), '微信')

    def test_bare_exec_matches_running_build_not_path_copy(self):
        # The Desktop Host starts an app from its own package while PATH names
        # another build of the same program; the entry must still be found.
        with TemporaryDirectory() as root, TemporaryDirectory() as other:
            share = Path(root)
            (share / 'applications').mkdir(parents=True)
            exe = share / 'prog'
            exe.touch(mode=0o755)
            (share / 'applications' / 'prog.desktop').write_text(
                '[Desktop Entry]\nName=Prog Name\nIcon=prog\nExec=prog %u\n', encoding='utf-8')
            decoy = Path(other) / 'prog'
            decoy.touch(mode=0o755)
            with patch.dict(os.environ, {'XDG_DATA_DIRS': str(share), 'PATH': other}):
                self.assertEqual(application_name(executable=str(exe)), 'Prog Name')

    def test_wrapped_atspi_app_with_bare_exec_and_scalable_icon(self):
        with TemporaryDirectory() as root, patch.dict(os.environ, PATH=root, XDG_DATA_DIRS=root,
                                                       DSH_CUA_RSVG_CONVERT='/test/rsvg-convert'):
            share = Path(root)
            exe = share / '.dolphin-wrapped'
            exe.touch(mode=0o755)
            (share / 'dolphin').touch(mode=0o755)
            (share / 'applications').mkdir()
            (share / 'applications/org.kde.dolphin.desktop').write_text(
                '[Desktop Entry]\nName=Dolphin\nExec=dolphin %U\nIcon=org.kde.dolphin\n')
            icon = share / 'icons/hicolor/scalable/apps/org.kde.dolphin.svg'
            icon.parent.mkdir(parents=True)
            icon.write_bytes(b'<svg/>')
            raster = BytesIO()
            Image.new('RGB', (64, 64), 'blue').save(raster, format='PNG')
            d = Desktop(1, visual=False)
            d.enable_virtual()
            row = dict(id='verified', pid=42, name='dolphin')
            d.discover = Mock(return_value=[(row, 'peer', str(exe), d.worlds['virtual'])])
            d.frames_only = Mock(return_value=False)
            with patch('cua_linux.apps._store_root', return_value=share), \
                    patch('cua_linux.icons.subprocess.run') as render:
                render.return_value.stdout = raster.getvalue()
                result = d.request('getApp', {'selector': 'verified'})
                self.assertEqual(result['authorization']['name'], 'Dolphin')
                self.assertEqual(result['authorization']['id'], 'verified')
                self.assertNotEqual(result['applicationIcon'], generic_icon())
                self.assertEqual(render.call_args.kwargs['input'], icon.read_bytes())
                render.side_effect = OSError()
                self.assertEqual(icon_for(str(exe)), generic_icon())


class SelectionTests(TestCase):
    def test_requires_unique_matching_native_pid_and_window(self):
        row = dict(pid=10, title='Test', visible=True, w=300, h=260, minimized=False, x=40, y=25,
                   xwayland=False, id='a' * 32)
        with patch('cua_linux.capture.toplevel.umbriel_command', return_value='fixture'), \
                patch('subprocess.run') as run:
            for rows in [[], [row, dict(row, id='b' * 32)], [dict(row, pid=11)], [dict(row, visible=False)],
                         [dict(row, xwayland=True)], [dict(row, id='-o')], [dict(row, w=301)]]:
                run.return_value.stdout = json.dumps(rows)
                with self.assertRaises(Refusal):
                    toplevel.resolve(10, 'Test', (300, 260))
            run.return_value.stdout = json.dumps([row, dict(row, pid=55)])
            self.assertEqual(toplevel.resolve(10, 'Test', (300, 260)), row['id'])
            # The same verified match also anchors absolute pointer input.
            self.assertEqual(toplevel.placement(10, 'Test', (300, 260)), (row['id'], 40, 25))

    def test_never_falls_back_to_picker(self):
        with patch.dict(os.environ, {}, clear=True), \
                patch('cua_linux.capture.portal.available', return_value=True) as picker:
            self.assertIsNone(toplevel.backend())
            picker.assert_not_called()
            os.environ['DSH_CUA_CAPTURE'] = 'portal'
            self.assertEqual(toplevel.backend(), 'portal')

    def test_rejects_ambiguous_or_nonwindow_stream(self):
        window = (3, {'source_type': 2, 'size': (300, 260)})
        for streams in [[], [window, window], [(3, {})], [(3, {'source_type': 1})],
                        [(0, {'source_type': 2})], [(1, {'source_type': 2, 'size': (10, 10)})]]:
            with self.assertRaises(Refusal):
                portal.stream_node(streams, (300, 260))
        self.assertEqual(portal.stream_node([window], (300, 260)), 3)

    def test_fractional_scale_and_invalid_images(self):
        png = BytesIO()
        Image.new('RGB', (450, 390)).save(png, format='PNG')
        self.assertEqual(portal.validate_image(png.getvalue(), (300, 260))[1:], (450, 390))
        for data in (b'', png.getvalue()):
            with self.assertRaises(Refusal):
                portal.validate_image(data, (260, 300))


class WindowTests(TestCase):
    def setUp(self):
        self.d = Desktop(1)
        self.enterContext(patch.object(Desktop, 'annotate', return_value=None))
        self.root, self.win, self.hit = ((':1.3', '/' + name) for name in ('app', 'win', 'hit'))
        self.d.apps['a'] = self.root, 'key', 'test', self.d.worlds['real']
        self.d.identity = Mock(return_value=(42, '/test', 'key'))
        self.row = dict(title='test', isOnScreen=True, bounds=dict(x=0, y=0, width=300, height=260))
        self.d.windows = Mock(return_value={'w': (self.win, self.row)})
        self.params = dict(appHandle='a', windowId='w')
        self.mode = self.enterContext(patch('cua_linux.capture.toplevel.backend', return_value='verified'))
        self.resolve = self.enterContext(patch('cua_linux.capture.toplevel.resolve', return_value='id'))
        self.capture = self.enterContext(
            patch('cua_linux.capture.toplevel.capture', return_value=(b'png', 450, 390)))
        self.picker = self.enterContext(
            patch('cua_linux.capture.portal.capture', return_value=(b'png', 450, 390)))

    def click(self):
        return self.d.request('click', dict(self.params, x=192.1, y=202.5))

    def test_changed_id_discards_frame(self):
        self.resolve.side_effect = ['id', 'new']
        with self.assertRaises(Refusal):
            self.d.request('screenshot', self.params)
        self.assertFalse(self.d.frames)
        self.picker.assert_not_called()

    def test_duplicate_accessibility_windows(self):
        self.d.windows.return_value['other'] = ((':1.3', '/other'), self.row)
        with self.assertRaises(Refusal):
            self.d.request('screenshot', self.params)
        self.capture.assert_not_called()

    def test_duplicate_appears_during_capture(self):
        before = self.d.windows.return_value
        self.d.windows.side_effect = [before, dict(before, other=((':1.3', '/other'), self.row))]
        with self.assertRaises(Refusal):
            self.d.request('screenshot', self.params)
        self.assertFalse(self.d.frames)

    def test_picker_image_cannot_authorize_point_input(self):
        self.d.request('screenshot', self.params)
        self.mode.return_value = 'portal'
        self.d.request('screenshot', self.params)
        with self.assertRaises(Refusal) as caught:
            self.click()
        self.assertEqual(caught.exception.code, 'SCREENSHOT_REQUIRED')

    def test_hit_must_belong_to_this_peer_and_window(self):
        self.d.call = Mock(return_value=(':2.1', '/hit'))
        self.d.rpc = Mock(return_value=self.root)
        self.d.request('screenshot', self.params)
        self.assertFalse(self.click()['dispatched'])
        self.d.rpc.assert_not_called()
        self.d.call.side_effect = [self.hit, 'button']
        self.d.request('screenshot', self.params)
        self.assertFalse(self.click()['dispatched'])

    def test_one_frame_one_attempt_and_no_guessing_setfocus(self):
        self.d.rpc = Mock(return_value=self.win)
        for name in ['SetFocus', 'press']:
            self.d.call = Mock(side_effect=[self.hit, 'push button', (125, 180, 100, 50), self.hit,
                                            [SPI + 'Action'], [(name, '', '')], True])
            self.d.request('screenshot', self.params)
            self.assertEqual(self.click()['dispatched'], name == 'press')
            self.assertEqual(self.d.call.call_args_list[0].args[-3:], (192, 202, 1))
            with self.assertRaises(Refusal):
                self.click()
