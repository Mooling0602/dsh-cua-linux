"""Kernel-level virtual devices through /dev/uinput.

The compositor sees a real input device, so this works on Wayland, X11 and
any compositor, regardless of which wayland-protocols it advertises. The
trade-off is a kernel device node that must be writable by the session user
(group `uinput`, or an equivalent udev rule).
"""
import fcntl
import os
import struct
import time

from input_wlr import CHARS, EVDEV_KEY, MODIFIERS, InputError, key_for

EV_SYN, EV_KEY, EV_ABS = 0, 1, 3
SYN_REPORT = 0
ABS_X, ABS_Y = 0, 1
BTN = {'left': 0x110, 'right': 0x111, 'middle': 0x112}
BUS_VIRTUAL = 0x06
ABS_MAX = 65535

UI_SET_EVBIT = 0x40045564
UI_SET_KEYBIT = 0x40045565
UI_SET_ABSBIT = 0x40045567
UI_SET_PROPBIT = 0x4004556e
UI_DEV_CREATE = 0x5501
UI_DEV_DESTROY = 0x5502
UI_ABS_SETUP = 0x401c5504
UI_DEV_SETUP = 0x405c5503


def available():
    try:
        fd = os.open('/dev/uinput', os.O_WRONLY | os.O_NONBLOCK)
    except OSError:
        return False
    os.close(fd)
    return True


def _bit(fd, request, value):
    # uinput's handlers read the bit number through get_user(); an int
    # argument is passed by value here, a packed buffer is not.
    fcntl.ioctl(fd, request, int(value))


def _event(fd, kind, code, value):
    os.write(fd, struct.pack('llHHi', 0, 0, kind, code, value))


def _sync(fd):
    _event(fd, EV_SYN, SYN_REPORT, 0)


def _create(name):
    fd = os.open('/dev/uinput', os.O_WRONLY | os.O_NONBLOCK)
    setup = (struct.pack('HHHH', BUS_VIRTUAL, 1, 1, 1) + name.encode()[:79].ljust(80, b'\0')
             + struct.pack('I', 0))
    fcntl.ioctl(fd, UI_DEV_SETUP, setup)
    return fd


def _finish(fd):
    fcntl.ioctl(fd, UI_DEV_CREATE)


class UinputPointer:
    """Absolute pointer; positions are fractions of the compositor layout."""

    def __init__(self, name='dsh-cua-absolute-pointer'):
        fd = _create(name)
        try:
            _bit(fd, UI_SET_EVBIT, EV_ABS)
            _bit(fd, UI_SET_EVBIT, EV_KEY)
            for code in BTN.values():
                _bit(fd, UI_SET_KEYBIT, code)
            for axis in (ABS_X, ABS_Y):
                fcntl.ioctl(fd, UI_ABS_SETUP, struct.pack('H2x6i', axis, 0, 0, ABS_MAX, 0, 0, 0))
                _bit(fd, UI_SET_ABSBIT, axis)
            _finish(fd)
        except OSError as error:
            os.close(fd)
            raise InputError('UNSUPPORTED_OPERATION', 'Cannot create a virtual pointer') from error
        self.fd = fd

    def move_fraction(self, fx, fy):
        _event(self.fd, EV_ABS, ABS_X, max(0, min(ABS_MAX, int(round(fx * ABS_MAX)))))
        _event(self.fd, EV_ABS, ABS_Y, max(0, min(ABS_MAX, int(round(fy * ABS_MAX)))))
        _sync(self.fd)

    def button(self, name, pressed):
        code = BTN.get(name)
        if code is None:
            raise InputError('INVALID_ARGUMENT', 'Unknown mouse button')
        _event(self.fd, EV_KEY, code, 1 if pressed else 0)
        _sync(self.fd)

    def close(self):
        try:
            fcntl.ioctl(self.fd, UI_DEV_DESTROY)
        except OSError:
            pass
        finally:
            os.close(self.fd)
            self.fd = -1


class UinputKeyboard:
    def __init__(self, name='dsh-cua-keyboard'):
        fd = _create(name)
        try:
            _bit(fd, UI_SET_EVBIT, EV_KEY)
            for code in set(EVDEV_KEY.values()) | set(MODIFIERS.values()) | {1, 14, 15, 28, 57}:
                _bit(fd, UI_SET_KEYBIT, code)
            for code in range(2, 12):
                _bit(fd, UI_SET_KEYBIT, code)
            for code in CHARS.values():
                _bit(fd, UI_SET_KEYBIT, code[0])
            _finish(fd)
        except OSError as error:
            os.close(fd)
            raise InputError('UNSUPPORTED_OPERATION', 'Cannot create a virtual keyboard') from error
        self.fd = fd

    def key(self, code, pressed):
        _event(self.fd, EV_KEY, code, 1 if pressed else 0)
        _sync(self.fd)

    def type_text(self, text):
        if any(char not in CHARS for char in text):
            raise InputError('INVALID_ARGUMENT', 'Only printable US-layout ASCII can be typed')
        for char in text:
            code, shift = CHARS[char]
            if shift:
                self.key(MODIFIERS['shift'], 1)
            self.key(code, 1)
            time.sleep(0.012)
            self.key(code, 0)
            if shift:
                self.key(MODIFIERS['shift'], 0)
            time.sleep(0.02)

    def key_event(self, name, pressed, modifiers=()):
        code, shift = key_for(name)
        held = [MODIFIERS[m.lower()] for m in modifiers if isinstance(m, str) and m.lower() in MODIFIERS]
        if shift:
            held.append(MODIFIERS['shift'])
        for held_code in held:
            self.key(held_code, pressed)
        self.key(code, pressed)

    def press(self, name, modifiers=()):
        code, shift = key_for(name)
        held = [MODIFIERS[m.lower()] for m in modifiers if isinstance(m, str) and m.lower() in MODIFIERS]
        if shift:
            held.append(MODIFIERS['shift'])
        for held_code in held:
            self.key(held_code, 1)
        self.key(code, 1)
        self.key(code, 0)
        for held_code in reversed(held):
            self.key(held_code, 0)

    def close(self):
        try:
            fcntl.ioctl(self.fd, UI_DEV_DESTROY)
        except OSError:
            pass
        finally:
            os.close(self.fd)
            self.fd = -1
