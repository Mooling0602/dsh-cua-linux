"""Unit tests for the virtual input channel; no compositor needed."""
import importlib
import os
import struct
import unittest
from unittest import mock

import input_wlr


class KeymapTest(unittest.TestCase):
    def test_letters_are_not_sequential(self):
        # evdev leaves gaps between L and Z; a synthetic table would type the
        # wrong letters instead of failing loudly.
        self.assertEqual(input_wlr.key_for('a'), (30, False))
        self.assertEqual(input_wlr.key_for('l'), (38, False))
        self.assertEqual(input_wlr.key_for('z'), (44, False))
        self.assertEqual(input_wlr.key_for('m'), (50, False))

    def test_shifted_characters(self):
        self.assertEqual(input_wlr.key_for('A'), (30, True))
        self.assertEqual(input_wlr.key_for('!'), (2, True))
        self.assertEqual(input_wlr.key_for('1'), (2, False))
        self.assertEqual(input_wlr.key_for(':'), (39, True))

    def test_named_keys(self):
        self.assertEqual(input_wlr.key_for('Enter'), (28, False))
        self.assertEqual(input_wlr.key_for('Tab'), (15, False))
        self.assertEqual(input_wlr.key_for('F5'), (63, False))
        self.assertEqual(input_wlr.key_for('F12'), (88, False))
        self.assertEqual(input_wlr.key_for('ArrowLeft'), (105, False))

    def test_rejects_unknown_keys(self):
        for name in ('', '€', 'NotAKey'):
            with self.assertRaises(input_wlr.InputError):
                input_wlr.key_for(name)

    def test_type_text_rejects_non_ascii_before_sending(self):
        channel = input_wlr.VirtualInput.__new__(input_wlr.VirtualInput)
        with self.assertRaises(input_wlr.InputError):
            channel.type_text('你好')


class LayoutTest(unittest.TestCase):
    def channel(self, outputs):
        channel = input_wlr.VirtualInput.__new__(input_wlr.VirtualInput)
        channel._outputs = outputs
        return channel

    def test_single_output(self):
        channel = self.channel([dict(size=(1280, 720), position=(0, 0))])
        self.assertEqual(channel.layout(), (0, 0, 1280, 720))

    def test_two_outputs_use_the_bounding_box(self):
        channel = self.channel([dict(size=(1280, 720), position=(0, 0)),
                                dict(size=(1080, 1920), position=(1280, 0))])
        self.assertEqual(channel.layout(), (0, 0, 2360, 1920))

    def test_falls_back_to_mode_and_scale(self):
        channel = self.channel([dict(mode=(2560, 1440), scale=2)])
        self.assertEqual(channel.layout(), (0, 0, 1280, 720))

    def test_missing_geometry_is_an_error(self):
        with self.assertRaises(input_wlr.InputError):
            self.channel([]).layout()


class UinputTest(unittest.TestCase):
    def channel(self):
        import input_uinput
        channel = input_uinput.UinputPointer.__new__(input_uinput.UinputPointer)
        written = []
        channel.fd = 1
        return channel, written

    def test_fraction_clamps_and_scales(self):
        import input_uinput
        channel, written = self.channel()
        import os
        real = os.write
        os.write = lambda fd, data: written.append(data)
        try:
            channel.move_fraction(0.5, 1.7)
            channel.move_fraction(-2, 0)
        finally:
            os.write = real
        self.assertEqual(len(written), 6)  # X, Y and a frame per move
        x = struct.unpack('llHHi', written[0])
        y = struct.unpack('llHHi', written[1])
        self.assertEqual(x[2:], (input_uinput.EV_ABS, input_uinput.ABS_X, 32768))
        self.assertEqual(y[2:], (input_uinput.EV_ABS, input_uinput.ABS_Y, input_uinput.ABS_MAX))
        low_x = struct.unpack('llHHi', written[3])
        self.assertEqual(low_x[4], 0)

    def test_available_reports_a_bool(self):
        import input_uinput
        self.assertIsInstance(input_uinput.available(), bool)


class GateTest(unittest.TestCase):
    def test_available_needs_a_wayland_session(self):
        with mock.patch.dict(os.environ, {}, clear=True):
            self.assertFalse(input_wlr.available())
        with mock.patch.dict(os.environ, {'WAYLAND_DISPLAY': 'wayland-0', 'XDG_RUNTIME_DIR': '/run/user/1'}):
            self.assertTrue(input_wlr.available())

    def test_bindings_are_imported_lazily(self):
        module = importlib.reload(input_wlr)
        self.assertTrue(hasattr(module, 'VirtualInput'))


if __name__ == '__main__':
    unittest.main()
