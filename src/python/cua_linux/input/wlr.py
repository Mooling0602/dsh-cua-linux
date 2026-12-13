"""Wayland virtual pointer/keyboard. Runtime-detected, never assumed present.

The protocols are wlroots-family standards (sway, hyprland, river, wayfire,
Umbriel). Nothing here is compositor-specific code: the channel is reported
unavailable when the globals are absent, and the caller must not fall back to
another injection path silently.
"""
import mmap
import os
import select
import subprocess
import tempfile
import time

BUTTONS = {'left': 0x110, 'right': 0x111, 'middle': 0x112}
EVDEV_KEY = {'enter': 28, 'return': 28, 'escape': 1, 'esc': 1, 'tab': 15, 'backspace': 14, 'space': 57, 'delete': 111,
             'insert': 110, 'home': 102, 'end': 107, 'pageup': 104, 'pagedown': 109,
             'arrowup': 103, 'arrowdown': 108, 'arrowleft': 105, 'arrowright': 106,
             'up': 103, 'down': 108, 'left': 105, 'right': 106, 'capslock': 58,
             **{f'f{i}': 58 + i for i in range(1, 11)}, 'f11': 87, 'f12': 88}
MODIFIERS = {'shift': 42, 'control': 29, 'ctrl': 29, 'alt': 56, 'meta': 125, 'super': 125}
# US layout. Shifted characters carry True.
CHARS = {'a': (30, False), 'b': (48, False), 'c': (46, False), 'd': (32, False), 'e': (18, False), 'f': (33, False), 'g': (34, False), 'h': (35, False), 'i': (23, False), 'j': (36, False), 'k': (37, False), 'l': (38, False), 'm': (50, False), 'n': (49, False), 'o': (24, False), 'p': (25, False), 'q': (16, False), 'r': (19, False), 's': (31, False), 't': (20, False), 'u': (22, False), 'v': (47, False), 'w': (17, False), 'x': (45, False), 'y': (21, False), 'z': (44, False),
         **{c: (2 + i, False) for i, c in enumerate('1234567890')},
         ' ': (57, False), '\n': (28, False), '\t': (15, False), '-': (12, False), '=': (13, False),
         '[': (26, False), ']': (27, False), ';': (39, False), "'": (40, False), '`': (41, False),
         '\\': (43, False), ',': (51, False), '.': (52, False), '/': (53, False),
         '!': (2, True), '@': (3, True), '#': (4, True), '$': (5, True), '%': (6, True),
         '^': (7, True), '&': (8, True), '*': (9, True), '(': (10, True), ')': (11, True),
         '_': (12, True), '+': (13, True), '{': (26, True), '}': (27, True), ':': (39, True),
         '"': (40, True), '~': (41, True), '|': (43, True), '<': (51, True), '>': (52, True),
         '?': (53, True)}
SHIFT, CONTROL, ALT = 42, 29, 56


class InputError(Exception):
    def __init__(self, code, message):
        self.code = code
        super().__init__(message)


def _xkb_cli():
    path = os.environ.get('PATH', '') + ':/run/current-system/sw/bin'
    return next((p for d in path.split(':') if os.access(p := f'{d}/xkbcli', os.X_OK)), None)


def keymap_text():
    root = os.environ.get('XKB_CONFIG_ROOT')
    cli = _xkb_cli()
    if not cli or not root:
        raise InputError('UNSUPPORTED_OPERATION', 'Keyboard input needs libxkbcommon tools and layouts')
    try:
        result = subprocess.run([cli, 'compile-keymap', '--layout', 'us'], check=True, timeout=5,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                env=dict(os.environ, XKB_CONFIG_ROOT=root))
        return result.stdout
    except (OSError, subprocess.SubprocessError) as error:
        raise InputError('INPUT_FAILED', 'Cannot compile a keymap') from error


# Printable ASCII has a keysym name; letters and digits name themselves.
KEYSYM_NAMES = {
    ' ': 'space', '!': 'exclam', '"': 'quotedbl', '#': 'numbersign', '$': 'dollar',
    '%': 'percent', '&': 'ampersand', "'": 'apostrophe', '(': 'parenleft', ')': 'parenright',
    '*': 'asterisk', '+': 'plus', ',': 'comma', '-': 'minus', '.': 'period', '/': 'slash',
    ':': 'colon', ';': 'semicolon', '<': 'less', '=': 'equal', '>': 'greater', '?': 'question',
    '@': 'at', '[': 'bracketleft', '\\': 'backslash', ']': 'bracketright', '^': 'asciicircum',
    '_': 'underscore', '`': 'grave', '{': 'braceleft', '|': 'bar', '}': 'braceright',
    '~': 'asciitilde', '\n': 'Return', '\r': 'Return', '\t': 'Tab',
}
# X11 modifier masks for the US keymap; values are shared across layouts.
MOD_MASKS = {'shift': 1, 'control': 4, 'ctrl': 4, 'alt': 8, 'meta': 64, 'super': 64}


def keysym_name(char):
    """XKB keysym name for one character, including non-Latin text."""
    if char in KEYSYM_NAMES:
        return KEYSYM_NAMES[char]
    code = ord(char)
    if 0x20 <= code <= 0x7e:
        return char
    if 0xa0 <= code <= 0x10ffff:
        # Unicode keysyms are 0x01000000 + codepoint and are named UXXXX.
        return f'U{code:04x}'
    raise InputError('INVALID_ARGUMENT', f'Unsupported text character: U+{code:04X}')


def text_keymap(text):
    """A one-key-per-character keymap, so any Unicode text can be typed."""
    names = [keysym_name(char) for char in text]
    lines = ['xkb_keymap {', 'xkb_keycodes "(unnamed)" {', 'minimum = 8;',
             f'maximum = {len(names) + 8};']
    lines.extend(f'<K{index}> = {index + 8};' for index in range(len(names)))
    lines.extend(['};', 'xkb_types "(unnamed)" {};', 'xkb_compatibility "(unnamed)" {};',
                  'xkb_symbols "(unnamed)" {'])
    lines.extend(f'key <K{index}> {{[{name}]}};' for index, name in enumerate(names))
    lines.extend(['};', '};'])
    return ('\n'.join(lines) + '\n').encode() + b'\0'


def modifier_mask(modifiers, shift=False):
    mask = 1 if shift else 0
    for name in modifiers:
        if isinstance(name, str):
            mask |= MOD_MASKS.get(name.lower(), 0)
    return mask


def available():
    """Cheap check; the authoritative check is binding during connect()."""
    return bool(os.environ.get('WAYLAND_DISPLAY') and os.environ.get('XDG_RUNTIME_DIR'))


def key_for(name):
    """Resolve a printable character or a named key to (evdev code, needs shift)."""
    if not isinstance(name, str) or not name:
        raise InputError('INVALID_ARGUMENT', 'A key name is required')
    if len(name) == 1 and name in CHARS:
        return CHARS[name]
    if len(name) == 1 and name.lower() in CHARS:
        code, shift = CHARS[name.lower()]
        return code, not shift
    named = EVDEV_KEY.get(name.lower())
    if named is None:
        raise InputError('INVALID_ARGUMENT', f'Unsupported key name: {name}')
    return named, False


class VirtualInput:
    """One Wayland connection per helper process; devices are created lazily."""

    def __init__(self):
        try:
            from pywayland.client import Display
            from ..protocols import wlr_virtual_pointer_unstable_v1 as pointer_protocol
            from ..protocols import virtual_keyboard_unstable_v1 as keyboard_protocol
        except ImportError as error:
            raise InputError('UNSUPPORTED_OPERATION', 'Wayland input bindings are not installed') from error
        self._pointer_protocol = pointer_protocol
        self._keyboard_protocol = keyboard_protocol
        self.display = Display()
        self.display.connect()
        self.globals = {}
        self._outputs = []
        registry = self.display.get_registry()
        registry.dispatcher['global'] = self._global
        registry.dispatcher['global_remove'] = lambda name: self.globals.pop(name, None)
        self.display.roundtrip()
        self.registry = registry
        self._bind_outputs()
        self.pointer = None
        self.keyboard = None
        self.seat = None
        self._map = None

    def _global(self, registry, name, interface, version):
        self.globals[interface] = (name, version)

    def _bind_outputs(self):
        """Track logical output geometry so absolute motion uses layout units."""
        from pywayland.protocol.wayland import WlOutput
        names = [name for interface, (name, _) in self.globals.items() if interface == 'wl_output']
        if not names:
            return
        manager = None
        if 'zxdg_output_manager_v1' in self.globals:
            from ..protocols import xdg_output_unstable_v1 as xdg
            name, version = self.globals['zxdg_output_manager_v1']
            manager = self.registry.bind(name, xdg.ZxdgOutputManagerV1, min(version, 3))
        for name in names:
            state = {}
            self._outputs.append(state)
            output = self.registry.bind(name, WlOutput, min(self.globals['wl_output'][1], 4))
            output.dispatcher['geometry'] = lambda o, x, y, pw, ph, sub, make, model, t, s=state: \
                s.update(geometry=(x, y))
            output.dispatcher['mode'] = lambda o, flags, w, h, refresh, s=state: s.update(mode=(w, h))
            output.dispatcher['scale'] = lambda o, factor, s=state: s.update(scale=factor)
            output.dispatcher['name'] = lambda o, value, s=state: s.update(name=value)
            if manager is not None:
                view = manager.get_xdg_output(output)
                view.dispatcher['logical_position'] = lambda v, x, y, s=state: s.update(position=(x, y))
                view.dispatcher['logical_size'] = lambda v, w, h, s=state: s.update(size=(w, h))
        self.display.roundtrip()

    def layout(self):
        """Bounding box of all outputs in logical layout units."""
        boxes = []
        for entry in self._outputs:
            size = entry.get('size')
            if size is None and entry.get('mode'):
                scale = entry.get('scale', 1) or 1
                size = (int(entry['mode'][0] / scale + 0.5), int(entry['mode'][1] / scale + 0.5))
            if size:
                x, y = entry.get('position', (0, 0))
                boxes.append((x, y, size[0], size[1]))
        if not boxes:
            raise InputError('UNSUPPORTED_OPERATION', 'Cannot read the output layout')
        left = min(b[0] for b in boxes)
        top = min(b[1] for b in boxes)
        right = max(b[0] + b[2] for b in boxes)
        bottom = max(b[1] + b[3] for b in boxes)
        return left, top, right - left, bottom - top

    def hold_seat(self):
        """Create both devices so the seat advertises keyboard and pointer.

        Wayland clients that ask for a missing capability abort the connection
        (Chromium does), so a private screen needs a holder that lives as long
        as the session, independent of whether the Agent may send input.
        """
        self._pointer_proxy()
        self._keyboard_proxy()
        self.display.roundtrip()

    def _require(self, interface):
        if interface not in self.globals:
            raise InputError('UNSUPPORTED_OPERATION',
                             f'Compositor does not offer {interface}')
        return self.globals[interface]

    def _seat_proxy(self):
        if self.seat is None:
            name, version = self._require('wl_seat')
            from pywayland.protocol.wayland import WlSeat
            self.seat = self.registry.bind(name, WlSeat, min(version, 9))
        return self.seat

    def _pointer_proxy(self):
        if self.pointer is None:
            name, version = self._require('zwlr_virtual_pointer_manager_v1')
            manager = self.registry.bind(name, self._pointer_protocol.ZwlrVirtualPointerManagerV1, min(version, 2))
            self.pointer = manager.create_virtual_pointer(self._seat_proxy())
            self.display.roundtrip()
        return self.pointer

    def _keyboard_proxy(self):
        if self.keyboard is None:
            name, version = self._require('zwp_virtual_keyboard_manager_v1')
            manager = self.registry.bind(name, self._keyboard_protocol.ZwpVirtualKeyboardManagerV1, min(version, 1))
            keyboard = manager.create_virtual_keyboard(self._seat_proxy())
            self._set_keymap(keyboard, keymap_text())
            # Give the compositor a moment to apply the keymap; keys sent in
            # the same batch as the first keymap are dropped by some servers.
            time.sleep(0.15)
            self.keyboard = keyboard
        return self.keyboard

    def _set_keymap(self, keyboard, data):
        # XKB_V1 is NUL-terminated; the size must include that byte.
        data = data.rstrip(b'\0') + b'\0'
        # The protocol transfers a file descriptor, not a buffer.
        fd = os.memfd_create('dsh-cua-keymap', 0)
        try:
            os.write(fd, data)
            os.lseek(fd, 0, os.SEEK_SET)
            keyboard.keymap(1, fd, len(data))
            self.display.roundtrip()
        finally:
            os.close(fd)
        time.sleep(0.05)

    def _time(self):
        return int(time.monotonic() * 1000) & 0xffffffff

    def move(self, x, y, width, height):
        pointer = self._pointer_proxy()
        pointer.motion_absolute(self._time(), int(x), int(y), int(width), int(height))
        pointer.frame()
        self.display.flush()

    def move_fraction(self, fx, fy):
        left, top, width, height = self.layout()
        self.move(fx * width, fy * height, width, height)

    def move_relative(self, dx, dy):
        pointer = self._pointer_proxy()
        pointer.motion(self._time(), int(dx), int(dy))
        pointer.frame()
        self.display.flush()

    def click(self, x, y, width, height, button='left'):
        pointer = self._pointer_proxy()
        code = BUTTONS.get(button)
        if code is None:
            raise InputError('INVALID_ARGUMENT', 'Unknown mouse button')
        self.move(x, y, width, height)
        self.button(button, True)
        time.sleep(0.02)
        self.button(button, False)

    def button(self, button, pressed):
        pointer = self._pointer_proxy()
        code = BUTTONS.get(button)
        if code is None:
            raise InputError('INVALID_ARGUMENT', 'Unknown mouse button')
        pointer.button(self._time(), code, 1 if pressed else 0)
        pointer.frame()
        self.display.flush()

    def key(self, evdev, pressed, shift=False):
        keyboard = self._keyboard_proxy()
        # The protocol carries evdev-style codes (xkb keycode - 8).
        if shift:
            keyboard.modifiers(1, 0, 0, 0)
        keyboard.key(self._time(), evdev, 1 if pressed else 0)
        if shift:
            keyboard.modifiers(0, 0, 0, 0)
        self.display.flush()

    def type_text(self, text):
        if not text:
            return
        names = [keysym_name(char) for char in text]
        keyboard = self._keyboard_proxy()
        # One keycode per character: no shift state and no IME are involved, so
        # the same path types Latin, CJK and emoji alike.
        self._set_keymap(keyboard, text_keymap(text))
        try:
            for index in range(len(names)):
                keyboard.key(self._time(), index, 1)
                self.display.flush()
                time.sleep(0.01)
                keyboard.key(self._time(), index, 0)
                self.display.flush()
                time.sleep(0.01)
        finally:
            # Named keys and modifier presses need the full layout back.
            self._set_keymap(keyboard, keymap_text())

    def press(self, name, modifiers=()):
        key, shift = key_for(name)
        keyboard = self._keyboard_proxy()
        mask = modifier_mask(modifiers, shift)
        if mask:
            keyboard.modifiers(mask, 0, 0, 0)
        keyboard.key(self._time(), key, 1)
        keyboard.key(self._time(), key, 0)
        if mask:
            keyboard.modifiers(0, 0, 0, 0)
        self.display.flush()

    def key_event(self, name, pressed, modifiers=()):
        """Press or release one key without the matching opposite event."""
        key, shift = key_for(name)
        keyboard = self._keyboard_proxy()
        mask = modifier_mask(modifiers, shift)
        if pressed and mask:
            keyboard.modifiers(mask, 0, 0, 0)
        keyboard.key(self._time(), key, 1 if pressed else 0)
        if not pressed and mask:
            keyboard.modifiers(0, 0, 0, 0)
        self.display.flush()

    def close(self):
        for device in (self.pointer, self.keyboard):
            try:
                device.destroy() if device is not None else None
            except Exception:
                pass
        try:
            self.display.disconnect()
        except Exception:
            pass
        self.pointer = self.keyboard = None
