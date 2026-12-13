"""Offline: window-backed applications that expose no AT-SPI tree."""
from io import BytesIO
from unittest import TestCase
from unittest.mock import Mock, patch

from PIL import Image

from helper import Desktop, Refusal


def png(width=4, height=3):
    stream = BytesIO()
    Image.new('RGB', (width, height), 'red').save(stream, 'PNG')
    return stream.getvalue()


ROWS = [dict(id='window-1', pid=42, app='wechat', title='微信', x=10, y=20,
             width=800, height=600, visible=True, minimized=False, xwayland=False)]


class VisualApplicationTests(TestCase):
    def setUp(self):
        self.desktop = Desktop(1)
        self.enterContext(patch('helper.check_cancelled'))
        self.enterContext(patch.object(Desktop, 'discover', return_value=[]))
        self.windows = self.enterContext(patch('helper.toplevel.windows', return_value=ROWS))

    def app(self):
        rows = self.desktop.request('listApps', {})
        self.assertEqual(len(rows), 1)
        self.assertIn('视觉', rows[0]['name'])
        self.assertTrue(rows[0]['isRunning'])
        handle = self.desktop.request('getApp', {'selector': rows[0]['name']})['appHandle']
        return handle, rows[0]

    def test_discovery_groups_windows_by_process(self):
        handle, row = self.app()
        self.assertEqual(row['pid'], 42)
        self.assertEqual(self.desktop.apps[handle]['kind'], 'visual')
        self.assertEqual(self.desktop.apps[handle]['pid'], 42)

    def test_atspi_processes_are_not_duplicated(self):
        self.enterContext(patch.object(Desktop, 'discover', return_value=[
            (dict(id='atspi', identity='atspi', name='微信', isRunning=True, pid=42),
             ('peer', '/root'), '/usr/bin/wechat', self.desktop.worlds['real'])]))
        rows = self.desktop.request('listApps', {})
        self.assertEqual([row['name'] for row in rows], ['微信（真机）'])

    def test_windows_are_window_contract_rows(self):
        handle, _ = self.app()
        rows = self.desktop.request('listWindows', {'appHandle': handle})
        self.assertEqual(rows[0]['title'], '微信')
        self.assertEqual(rows[0]['bounds'], dict(x=10, y=20, width=800, height=600))
        self.assertTrue(rows[0]['isOnScreen'])

    def test_state_exposes_no_fake_elements(self):
        handle, _ = self.app()
        windows = self.desktop.request('listWindows', {'appHandle': handle})
        state = self.desktop.request('getState', {'appHandle': handle, 'windowId': windows[0]['windowId']})
        self.assertIn('no accessibility tree', state['tree'])
        self.assertNotIn('[e1]', state['tree'])
        self.assertEqual(state['windows'], windows)

    def test_element_actions_are_refused_without_a_tree(self):
        handle, _ = self.app()
        with self.assertRaises(Refusal) as caught:
            self.desktop.request('listActions', {'appHandle': handle, 'snapshotId': 'x', 'elementId': 'e1'})
        self.assertEqual(caught.exception.code, 'UNSUPPORTED_OPERATION')

    def test_point_input_needs_a_fresh_frame(self):
        handle, _ = self.app()
        windows = self.desktop.request('listWindows', {'appHandle': handle})
        wid = windows[0]['windowId']
        with patch.dict('os.environ', {'DSH_CUA_INPUT': 'wayland'}):
            with self.assertRaises(Refusal) as caught:
                self.desktop.request('click', {'appHandle': handle, 'windowId': wid, 'x': 100, 'y': 50})
        self.assertEqual(caught.exception.code, 'SCREENSHOT_REQUIRED')

    def test_screenshot_then_click_maps_to_screen_and_requires_system_input(self):
        handle, _ = self.app()
        windows = self.desktop.request('listWindows', {'appHandle': handle})
        wid = windows[0]['windowId']
        with patch.object(self.desktop, 'visual_capture', return_value=(png(), 4, 3)):
            image = self.desktop.request('screenshot', {'appHandle': handle, 'windowId': wid})
            self.assertEqual(image['coordinateSpace'], 'window-points')
            with patch.dict('os.environ', {'DSH_CUA_INPUT': ''}):
                with self.assertRaises(Refusal) as caught:
                    self.desktop.request('click', {'appHandle': handle, 'windowId': wid, 'x': 100, 'y': 50})
                self.assertEqual(caught.exception.code, 'UNSUPPORTED_OPERATION')
            seat = Mock(layout=Mock(return_value=(0, 0, 1280, 720)))
            with patch.object(self.desktop, 'visual_seat', return_value=seat), \
                    patch.dict('os.environ', {'DSH_CUA_INPUT': 'wayland'}):
                reply = self.desktop.request('click', {'appHandle': handle, 'windowId': wid, 'x': 100, 'y': 50})
                self.assertTrue(reply['dispatched'])
                seat.move_fraction.assert_called_once_with((10 + 100) / 1280, (20 + 50) / 720)
                seat.button.assert_any_call('left', True)
                seat.button.assert_any_call('left', False)
