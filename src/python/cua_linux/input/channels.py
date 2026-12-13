"""Input channels: compositor-independent uinput and the virtual screen seat."""

import os
import time

from ..errors import Refusal
from . import uinput, wlr


class InputChannel:
    """uinput first: it is compositor-independent. wlr protocols are the fallback."""

    def __init__(self):
        self.kind = None
        self.layout_reader = None
        self.pointer = None
        self.keyboard = None
        try:
            self.layout_reader = wlr.VirtualInput()
        except (wlr.InputError, ImportError, OSError):
            self.layout_reader = None
        if uinput.available():
            self.pointer = uinput.UinputPointer()
            self.keyboard = uinput.UinputKeyboard()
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
            self.device = wlr.VirtualInput()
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
