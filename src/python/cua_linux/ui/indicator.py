"""Screen indicator: a cobalt frame around the window being operated plus a
virtual pointer at the action point.

Runs as a separate process against the user's compositor, talks to the helper
over a Unix socket, and paints on layer-shell surfaces that ignore input.
"""
from __future__ import annotations

import json
import os
import select
import signal
import socket
import subprocess
import sys
import time

from PIL import Image, ImageDraw, ImageFilter

from .overlay import LayerClient

COBALT = (37, 99, 235)
BORDER_IDLE = 60.0
POINTER_IDLE = 30.0
POINTER_SIZE = 96
POINTER_CENTER = POINTER_SIZE // 2
RIPPLE_DURATION = 0.55
POLL_INTERVAL = 0.2


def border_image(size):
    width, height = size
    glow = Image.new('RGBA', size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(glow)
    draw.rounded_rectangle([0, 0, width - 1, height - 1], radius=14,
                           outline=(*COBALT, 120), width=10)
    glow = glow.filter(ImageFilter.GaussianBlur(6))
    line = Image.new('RGBA', size, (0, 0, 0, 0))
    ImageDraw.Draw(line).rounded_rectangle([0, 0, width - 1, height - 1], radius=14,
                                           outline=(*COBALT, 255), width=3)
    return Image.alpha_composite(glow, line)


def pointer_image(radius=None, alpha=255):
    """Cursor dot, optionally ringed by a fading click ripple."""
    image = Image.new('RGBA', (POINTER_SIZE, POINTER_SIZE), (0, 0, 0, 0))
    draw = ImageDraw.Draw(image)
    if radius:
        fade = max(0, int(alpha * max(0.0, 1 - radius / (POINTER_SIZE / 2 - 4))))
        if fade > 0:
            draw.ellipse([POINTER_CENTER - radius, POINTER_CENTER - radius,
                          POINTER_CENTER + radius, POINTER_CENTER + radius],
                         outline=(*COBALT, fade), width=3)
    draw.ellipse([POINTER_CENTER - 9, POINTER_CENTER - 9,
                  POINTER_CENTER + 9, POINTER_CENTER + 9], fill=(*COBALT, 235))
    draw.ellipse([POINTER_CENTER - 9, POINTER_CENTER - 9,
                  POINTER_CENTER + 9, POINTER_CENTER + 9], outline=(255, 255, 255, 245), width=2)
    return image


def windows():
    command = os.environ.get('DSH_CUA_UMBRIEL') or 'umbriel'
    try:
        result = subprocess.run([command, 'windows', '--json'], check=True, timeout=2,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL)
        return json.loads(result.stdout)
    except (OSError, ValueError, subprocess.SubprocessError):
        return []


class Indicator:
    def __init__(self, socket_path):
        self.client = LayerClient('dsh-cua-indicator')
        self.frame = self.client.surface(1, 1)
        self.pointer = self.client.surface(POINTER_SIZE, POINTER_SIZE)
        self.border_image = None
        self.pointer_frames = {}
        self.target = None
        self.target_since = 0.0
        self.pointer_at = None
        self.pointer_since = 0.0
        self.ripple_started = None
        self.border_shown = False
        self.pointer_shown = False
        self.last_poll = 0.0
        self.server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            os.unlink(socket_path)
        except FileNotFoundError:
            pass
        self.server.bind(socket_path)
        os.chmod(socket_path, 0o600)
        self.server.listen(1)
        self.server.setblocking(False)
        self.connection = None
        self.buffer = b''

    def accept(self):
        try:
            self.connection, _ = self.server.accept()
        except (BlockingIOError, InterruptedError):
            return
        self.connection.setblocking(False)

    def read_events(self):
        if self.connection is None:
            return False
        try:
            chunk = self.connection.recv(65536)
        except (BlockingIOError, InterruptedError):
            return True
        except OSError:
            chunk = b''
        if not chunk:
            return False
        self.buffer += chunk
        while b'\n' in self.buffer:
            line, self.buffer = self.buffer.split(b'\n', 1)
            try:
                event = json.loads(line)
            except ValueError:
                continue
            self.handle(event)
        return True

    def handle(self, event):
        kind = event.get('kind')
        now = time.monotonic()
        if kind == 'window':
            self.target = {key: event.get(key) for key in ('pid', 'title', 'width', 'height')}
            self.target_since = now
            if not self.border_shown:
                hint = event.get('hint')
                if hint:
                    self.show_border(hint[0], hint[1], hint[2], hint[3])
        elif kind == 'pointer':
            self.pointer_at = (event['x'], event['y'])
            self.pointer_since = now
            if event.get('action') in ('click', 'down'):
                self.ripple_started = now
            else:
                self.ripple_started = None
            self.show_pointer()
        elif kind == 'clear':
            self.hide_border()
            self.hide_pointer()

    def show_border(self, x, y, width, height):
        width, height = max(8, int(width)), max(8, int(height))
        self.frame.geometry(int(x), int(y), width, height)
        self.border_image = border_image((width, height))
        self.frame.paint(self.border_image)
        self.border_shown = True

    def hide_border(self):
        if self.border_shown:
            self.frame.clear()
            self.border_shown = False
        self.target = None

    def show_pointer(self):
        x, y = self.pointer_at
        self.pointer.move(int(x) - POINTER_CENTER, int(y) - POINTER_CENTER)
        self.pointer.paint(self.pointer_frame())
        self.pointer_shown = True

    def pointer_frame(self):
        if self.ripple_started is None:
            return pointer_image()
        elapsed = time.monotonic() - self.ripple_started
        if elapsed > RIPPLE_DURATION:
            self.ripple_started = None
            return pointer_image()
        radius = int(10 + (POINTER_SIZE / 2 - 16) * (elapsed / RIPPLE_DURATION))
        if radius not in self.pointer_frames:
            self.pointer_frames[radius] = pointer_image(radius)
        return self.pointer_frames[radius]

    def hide_pointer(self):
        if self.pointer_shown:
            self.pointer.clear()
            self.pointer_shown = False
        self.pointer_at = None
        self.ripple_started = None

    def follow(self, now):
        if self.target is None:
            return
        if now - self.last_poll < POLL_INTERVAL:
            return
        self.last_poll = now
        rows = windows()
        candidates = [row for row in rows if row.get('pid') == self.target['pid']
                      and row.get('title') == self.target['title']
                      and row.get('visible') is True and row.get('minimized') is not True]
        if not candidates:
            return
        exact = [row for row in candidates
                 if (row.get('w'), row.get('h')) == (self.target['width'], self.target['height'])]
        row = (exact or candidates)[0]
        rect = (row.get('x'), row.get('y'), row.get('w'), row.get('h'))
        if None in rect:
            return
        if not self.border_shown or rect[0:2] != (self.frame.x, self.frame.y):
            self.show_border(*rect)
        elif rect[2:] != (self.frame.width, self.frame.height):
            self.show_border(*rect)

    def tick(self, now):
        if self.border_shown and now - self.target_since > BORDER_IDLE:
            self.hide_border()
        if self.pointer_shown and now - self.pointer_since > POINTER_IDLE:
            self.hide_pointer()
        elif self.ripple_started is not None:
            self.pointer.paint(self.pointer_frame())
        self.follow(now)

    def run(self):
        stop = False
        while not stop:
            if self.connection is None:
                self.accept()
            else:
                if not self.read_events():
                    stop = True
            self.client.pump(0.04)
            now = time.monotonic()
            self.tick(now)

    def close(self):
        for surface in (self.pointer, self.frame):
            try:
                surface.destroy()
            except (OSError, RuntimeError):
                pass
        self.client.close()


def main():
    path = sys.argv[1]
    indicator = Indicator(path)

    def terminate(*_):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, terminate)
    try:
        indicator.run()
    except (KeyboardInterrupt, SystemExit):
        pass
    finally:
        indicator.close()
        try:
            os.unlink(path)
        except OSError:
            pass


if __name__ == '__main__':
    main()
