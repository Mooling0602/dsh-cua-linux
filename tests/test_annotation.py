"""Offline regressions for the click-through overlay and its clients."""
import json
import os
import socket
from pathlib import Path
from unittest.mock import Mock, patch
import unittest

from PIL import Image

from cua_linux import naming
from cua_linux.ui import annotate, indicator, overlay, preview


class PixelTests(unittest.TestCase):
    def test_premultiplied_bgra_is_little_endian_argb(self):
        image = Image.new('RGBA', (2, 1))
        image.putpixel((0, 0), (255, 0, 0, 128))
        image.putpixel((1, 0), (0, 0, 255, 255))
        data = overlay.premultiplied_bgra(image)
        # Red at half alpha premultiplies to 128 and lands in the B,G,R,A order.
        self.assertEqual(tuple(data[:4]), (0, 0, 128, 128))
        self.assertEqual(tuple(data[4:]), (255, 0, 0, 255))

    def test_transparent_pixels_do_not_leak_colour(self):
        image = Image.new('RGBA', (1, 1), (255, 255, 255, 0))
        self.assertEqual(tuple(overlay.premultiplied_bgra(image)), (0, 0, 0, 0))


class FrameTests(unittest.TestCase):
    def test_border_keeps_the_window_size(self):
        frame = indicator.border_image((300, 200))
        self.assertEqual(frame.size, (300, 200))
        self.assertEqual(frame.getpixel((150, 100))[3], 0)  # the middle stays untouched
        self.assertGreater(frame.getpixel((150, 1))[3], 0)  # the top edge is painted

    def test_pointer_ripple_uses_the_same_canvas(self):
        dot, ripple = indicator.pointer_image(), indicator.pointer_image(30)
        self.assertEqual(dot.size, (indicator.POINTER_SIZE, indicator.POINTER_SIZE))
        self.assertEqual(ripple.size, dot.size)
        self.assertNotEqual(dot.tobytes(), ripple.tobytes())

    def test_preview_panel_keeps_the_private_screen_aspect(self):
        width, height = preview.panel_size(420, 720 / 1280)
        self.assertEqual(width, 420)
        self.assertEqual(height - preview.STRIP, 236)  # 420 * 9/16

    def test_preview_width_is_clamped(self):
        self.assertEqual(preview.clamp_width(100), preview.MIN_WIDTH)
        self.assertEqual(preview.clamp_width(5000), preview.MAX_WIDTH)
        self.assertEqual(preview.clamp_width(500), 500)

    def test_preview_content_never_upscales_past_one_to_one(self):
        self.assertEqual(preview.content_for(1000, 700, 2), (500, 350))
        self.assertEqual(preview.content_for(1280, 720, 2), (640, 360))

    def test_preview_content_is_capped_by_height(self):
        width, height = preview.content_for(800, 1600, 2)
        self.assertEqual(height, preview.MAX_CONTENT_H)
        self.assertEqual(width, preview.MIN_WIDTH)

    def test_world_names_respect_the_script(self):
        self.assertEqual(naming.world_name('KWrite', '虚拟屏'), 'KWrite (虚拟屏)')
        self.assertEqual(naming.world_name('微信', '虚拟屏'), '微信（虚拟屏）')

    def test_native_labels_follow_message_locale(self):
        with patch.dict(os.environ, {'LANG': 'zh_CN.UTF-8'}, clear=True):
            self.assertEqual(preview.screen_title(1280, 720), '虚拟屏 1280×720')
            self.assertEqual(naming.world_label(True, visual=True), '虚拟屏·视觉')
            os.environ['LC_MESSAGES'] = 'en_GB.UTF-8'
            self.assertEqual(preview.screen_title(1280, 720), 'Virtual Screen 1280×720')
            self.assertEqual(naming.world_label(True, visual=True), 'Virtual Screen · Visual')
            os.environ['LC_ALL'] = 'zh-Hans'
            self.assertEqual(naming.world_label(False), '当前桌面')
            os.environ['LC_ALL'] = 'fr_FR.UTF-8'
            self.assertEqual(naming.world_label(False), 'Current Desktop')


class IndicatorTests(unittest.TestCase):
    def test_window_events_track_pid_title_and_size(self):
        state = object.__new__(indicator.Indicator)
        state.target = None
        state.border_shown = False
        state.target_since = 0.0
        state.show_border = Mock()
        indicator.Indicator.handle(state, dict(kind='window', pid=7, title='微信', width=800, height=600))
        self.assertEqual(state.target, dict(pid=7, title='微信', width=800, height=600))
        state.show_border.assert_not_called()  # no hint yet, the poller places it

    def test_clear_hides_both_layers(self):
        state = object.__new__(indicator.Indicator)
        state.hide_border = Mock()
        state.hide_pointer = Mock()
        indicator.Indicator.handle(state, dict(kind='clear'))
        state.hide_border.assert_called_once()
        state.hide_pointer.assert_called_once()

    def test_window_listing_survives_a_broken_compositor(self):
        with patch('cua_linux.ui.indicator.subprocess.run', side_effect=OSError):
            self.assertEqual(indicator.windows(), [])
        done = Mock(returncode=0, stdout=json.dumps([dict(pid=1, title='t')]).encode())
        with patch('cua_linux.ui.indicator.subprocess.run', return_value=done):
            self.assertEqual(indicator.windows()[0]['pid'], 1)


class SpawnTests(unittest.TestCase):
    def test_daemons_run_from_the_package_root(self):
        self.assertEqual(annotate.HERE, Path(annotate.__file__).parent)
        self.assertEqual(annotate.ROOT, annotate.HERE.parents[1])

    def test_spawn_bootstraps_the_module_path(self):
        with patch('cua_linux.ui.annotate.subprocess.Popen') as popen:
            annotate.spawn('cua_linux.ui.preview', 'wayland-1', '/tmp/runtime', '1280', '720')
        argv = popen.call_args.args[0]
        self.assertEqual(argv[0], annotate.sys.executable)
        self.assertEqual(argv[1], '-c')
        self.assertIn(repr(str(annotate.ROOT)), argv[2])
        self.assertIn('cua_linux.ui.preview', argv[2])


class AnnotationClientTests(unittest.TestCase):
    def test_disabled_client_never_starts_a_daemon(self):
        os.environ['DSH_CUA_INDICATOR'] = '0'
        self.addCleanup(os.environ.pop, 'DSH_CUA_INDICATOR', None)
        client = annotate.Annotations()
        with patch('cua_linux.ui.annotate.subprocess.Popen') as popen:
            client.window(1, 'app', (100, 100))
        self.assertFalse(client.available)
        popen.assert_not_called()

    def test_events_are_json_lines(self):
        os.environ.pop('DSH_CUA_INDICATOR', None)
        client = annotate.Annotations()
        connection = Mock()
        client.connection = connection
        client.pointer(12.4, 30.6, 'click')
        payload = json.loads(connection.sendall.call_args.args[0].split(b'\n')[0])
        self.assertEqual(payload, dict(kind='pointer', x=12, y=31, action='click'))

    def test_repeated_failures_stop_further_attempts(self):
        os.environ.pop('DSH_CUA_INDICATOR', None)
        client = annotate.Annotations()
        with patch.object(client, '_spawn', side_effect=OSError('no display')):
            for _ in range(3):
                client.window(1, 'app', (10, 10))
        self.assertFalse(client.available)

    def test_preview_focus_message_carries_the_window_rectangle(self):
        panel = annotate.Preview()
        left, right = socket.socketpair()
        self.addCleanup(left.close)
        self.addCleanup(right.close)
        panel.connection = left
        panel.focus('KWrite', dict(x=10, y=20, width=300, height=200))
        self.assertEqual(json.loads(right.recv(4096)),
                         dict(kind='focus', name='KWrite', x=10, y=20, width=300, height=200))

    def test_preview_is_off_without_a_real_session_or_on_request(self):
        os.environ.pop('DSH_CUA_PREVIEW', None)
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop('WAYLAND_DISPLAY', None)
            panel = annotate.Preview()
            panel.start('wayland-1', '/tmp', 1280, 720)
        self.assertIsNone(panel.process)
        os.environ['DSH_CUA_PREVIEW'] = '0'
        self.addCleanup(os.environ.pop, 'DSH_CUA_PREVIEW', None)
        os.environ['WAYLAND_DISPLAY'] = 'wayland-0'
        with patch('cua_linux.ui.annotate.subprocess.Popen') as popen:
            annotate.Preview().start('wayland-1', '/tmp', 1280, 720)
        popen.assert_not_called()


if __name__ == '__main__':
    unittest.main()
