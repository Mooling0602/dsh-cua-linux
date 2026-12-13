"""Floating preview of the virtual screen on the user's own screen.

A real floating panel: drag the title bar to move it and drag the bottom-right
grip to resize it with the shown content's aspect ratio locked, so the image
never stretches. It shows either the whole virtual screen or the one window the
agent is working in, at that window's own resolution and ratio, so the panel is
as sharp as the source allows. Input is limited to the panel, so the
transparent margin around it stays click-through.
"""
from __future__ import annotations

import glob
import io
import json
import os
import select
import signal
import socket
import subprocess
import sys
import time

from PIL import Image, ImageDraw, ImageFont

from .. import naming
from .overlay import LayerClient

MAX_WIDTH = 760
MIN_WIDTH = 320
MAX_CONTENT_H = 640
STRIP = 26
GRIP = 26
MARGIN = 24
PANEL = (17, 24, 39, 235)
ACCENT = (37, 99, 235)
BUTTON_LEFT = 0x110

FONT_CACHE = {}


def clamp_width(width):
    return int(max(MIN_WIDTH, min(MAX_WIDTH, width)))


def panel_size(content_width, ratio, strip=STRIP):
    """Panel size for a content width, keeping the shown content's ratio."""
    return content_width, strip + max(1, int(round(content_width * ratio)))


def content_for(width, height, pixel_scale=1):
    """Logical content size for one captured rectangle.

    The panel never upscales past 1:1, so every captured pixel stays on at
    least one real screen pixel; the height cap keeps it inside its surface.
    """
    width = max(1, int(width))
    height = max(1, int(height))
    content_w = clamp_width(min(MAX_WIDTH, width / max(1, pixel_scale)))
    content_h = max(1, int(round(content_w * height / width)))
    if content_h > MAX_CONTENT_H:
        content_h = MAX_CONTENT_H
        content_w = clamp_width(int(round(content_h * width / height)))
        content_h = max(1, int(round(content_w * height / width)))
    return content_w, content_h


def screen_title(width, height):
    return f'{naming.world_label(virtual=True)} {width}×{height}'


def output_info():
    """Focused output's logical size and scale, if the compositor reports it."""
    command = os.environ.get('DSH_CUA_UMBRIEL') or 'umbriel'
    try:
        result = subprocess.run([command, 'outputs', '--json'], stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=2)
        rows = json.loads(result.stdout)
    except (OSError, ValueError, subprocess.SubprocessError):
        return None
    for row in rows:
        if row.get('focused') or row.get('enabled'):
            size = row.get('logical_size') or {}
            if size.get('width') and size.get('height'):
                return int(size['width']), int(size['height']), float(row.get('scale') or 1)
    return None


def font_file():
    """CJK-capable font, so the panel title is readable, not tofu."""
    chosen = os.environ.get('DSH_CUA_PREVIEW_FONT')
    if chosen and os.path.exists(chosen):
        return chosen
    try:
        result = subprocess.run(['fc-match', '-f', '%{file}', 'sans-serif:lang=zh-cn'],
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, timeout=2)
        path = result.stdout.decode(errors='replace').strip()
        if path and os.path.exists(path):
            return path
    except (OSError, subprocess.SubprocessError):
        pass
    # The helper's own PATH may only contain the binaries it ships, so fall
    # back to the font files a user profile or the system already provides.
    for pattern in ('/nix/store/*sarasa*/share/fonts/**/*.tt[cf]',
                    '/nix/store/*source-han*/share/fonts/**/*.tt[cf]',
                    '/nix/store/*noto-fonts-cjk*/share/fonts/**/*.tt[cf]',
                    '/etc/profiles/*/share/fonts/**/*.tt[cf]',
                    '/run/current-system/sw/share/fonts/**/*.tt[cf]',
                    '/usr/share/fonts/**/*.tt[cf]'):
        for candidate in sorted(glob.glob(pattern, recursive=True)):
            return candidate
    return None


def font(size):
    size = max(1, int(size))
    if size not in FONT_CACHE:
        path = font_file()
        loaded = None
        if path:
            try:
                loaded = ImageFont.truetype(path, size)
            except OSError:
                loaded = None
        if loaded is None:
            try:
                loaded = ImageFont.load_default(size=size)
            except TypeError:
                loaded = ImageFont.load_default()
        FONT_CACHE[size] = loaded
    return FONT_CACHE[size]


def rounded(size, radius, fill):
    image = Image.new('RGBA', size, (0, 0, 0, 0))
    ImageDraw.Draw(image).rounded_rectangle([0, 0, size[0] - 1, size[1] - 1],
                                            radius=radius, fill=fill)
    return image


class Preview:
    def __init__(self, display, runtime, width, height, control=None):
        self.width, self.height = width, height
        info = output_info()
        self.buffer_scale = max(1, int(round(info[2]))) if info else 1
        self.screen = (info[0], info[1]) if info else None
        self.ratio = height / width
        self.content = content_for(width, height, self.buffer_scale)
        self.panel = panel_size(self.content[0], self.ratio)
        self.title = screen_title(width, height)
        self.target = None
        self.position = self.initial_position()
        self.maximum = (MAX_WIDTH, STRIP + MAX_CONTENT_H)
        self.drag = None
        self.pointer = (0.0, 0.0)
        self.frame = None
        self.control = control
        self.server = self.listen(control)
        self.connection = None
        self.pending = b''
        self.client = LayerClient('dsh-cua-preview')
        self.surface = self.client.surface(
            *self.maximum, layer='top', anchor=('top', 'left'),
            margin=(self.position[1], 0, 0, self.position[0]), click_through=False,
            scale=self.buffer_scale)
        self.surface.entered = self.on_entered
        self.surface.moved = self.on_moved
        self.surface.pressed = self.on_pressed
        self.surface.input_rect(0, 0, self.panel[0], self.panel[1])
        self.env = dict(os.environ, WAYLAND_DISPLAY=display, XDG_RUNTIME_DIR=runtime)
        self.env.pop('SWAYSOCK', None)

    def listen(self, path):
        if not path:
            return None
        try:
            os.unlink(path)
        except OSError:
            pass
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            server.bind(path)
            server.listen(1)
            server.setblocking(False)
        except OSError:
            server.close()
            return None
        return server

    def initial_position(self):
        if self.screen:
            return (self.screen[0] - self.panel[0] - MARGIN,
                    self.screen[1] - self.panel[1] - MARGIN)
        return MARGIN, MARGIN

    def place(self, x, y):
        self.position = (x, y)
        self.surface.margins(y, 0, 0, x)

    def grab(self):
        if self.target is not None:
            region = (f"{self.target['x']},{self.target['y']} "
                      f"{self.target['width']}x{self.target['height']}")
        else:
            region = f'0,0 {self.width}x{self.height}'
        try:
            result = subprocess.run(
                ['grim', '-g', region, '-'], env=self.env, stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=2)
        except (OSError, subprocess.SubprocessError):
            return None
        if result.returncode != 0 or not result.stdout:
            return None
        try:
            return Image.open(io.BytesIO(result.stdout)).convert('RGBA')
        except (OSError, ValueError):
            return None

    def render(self, frame):
        scale = self.buffer_scale
        width, height = self.panel[0] * scale, self.panel[1] * scale
        panel = rounded((width, height), 10 * scale, PANEL)
        draw = ImageDraw.Draw(panel)
        centre = STRIP * scale // 2
        draw.ellipse([10 * scale, centre - 4 * scale, 18 * scale, centre + 4 * scale],
                     fill=ACCENT)
        draw.text((24 * scale, 4 * scale), self.title, font=font(13 * scale),
                  fill=(226, 232, 240, 235))
        content_width, content_height = self.content[0] * scale, self.content[1] * scale
        if frame is None:
            draw.rectangle([0, STRIP * scale, content_width, content_height + STRIP * scale],
                           fill=(31, 41, 55, 255))
            label = '等待画面'
            box = draw.textbbox((0, 0), label, font=font(13 * scale))
            draw.text(((content_width - box[2]) // 2, STRIP * scale + (content_height - box[3]) // 2),
                      label, fill=(148, 163, 184, 255), font=font(13 * scale))
        else:
            content = frame.resize((content_width, content_height), Image.LANCZOS)
            mask = Image.new('L', content.size, 0)
            ImageDraw.Draw(mask).rounded_rectangle(
                [0, 0, content.size[0] - 1, content.size[1] - 1], radius=8 * scale, fill=255)
            panel.paste(content, (0, STRIP * scale), mask)
        # A small grip marks where the window can be resized.
        right, bottom = width - 6 * scale, height - 6 * scale
        for step in range(3):
            offset = step * 5 * scale
            draw.line([right - offset, bottom, right, bottom - offset],
                      fill=(148, 163, 184, 200), width=max(1, scale))
        canvas = Image.new('RGBA', (self.maximum[0] * scale, self.maximum[1] * scale),
                           (0, 0, 0, 0))
        canvas.paste(panel, (0, 0))
        return canvas

    def paint(self):
        frame = self.grab()
        self.frame = frame
        self.surface.paint(self.render(frame))

    def settle(self):
        """Keep the panel on screen and make its input area match its size."""
        self.panel = panel_size(self.content[0], self.ratio)
        x, y = self.position
        if self.screen:
            x = max(0, min(x, self.screen[0] - self.panel[0] - MARGIN))
            y = max(0, min(y, self.screen[1] - self.panel[1] - MARGIN))
        self.place(int(x), int(y))
        self.surface.input_rect(0, 0, self.panel[0], self.panel[1])
        self.surface.paint(self.render(self.frame))

    def resize(self, width):
        width = clamp_width(width)
        height = max(1, int(round(width * self.ratio)))
        if height > MAX_CONTENT_H:
            height = MAX_CONTENT_H
            width = clamp_width(int(round(MAX_CONTENT_H / self.ratio)))
            height = max(1, int(round(width * self.ratio)))
        if (width, height) == tuple(self.content):
            return
        self.content = (width, height)
        self.settle()

    def show(self, name=None, bounds=None):
        """Show one application window, or the whole screen when bounds is None."""
        before = self.panel
        if bounds and bounds.get('width', 0) > 0 and bounds.get('height', 0) > 0:
            self.target = dict(name=name, x=int(bounds['x']), y=int(bounds['y']),
                               width=int(bounds['width']), height=int(bounds['height']))
            self.ratio = self.target['height'] / self.target['width']
            self.content = content_for(self.target['width'], self.target['height'], self.buffer_scale)
            self.title = naming.world_name(name, naming.world_label(virtual=True))
        else:
            self.target = None
            self.ratio = self.height / self.width
            self.content = content_for(self.width, self.height, self.buffer_scale)
            self.title = screen_title(self.width, self.height)
        # Switching between the screen and a window keeps the far corner put,
        # so the panel does not drift away when its content changes size.
        self.position = (self.position[0] + before[0] - self.panel[0],
                         self.position[1] + before[1] - self.panel[1])
        self.frame = self.grab()
        self.settle()

    def on_entered(self, x, y):
        self.pointer = (x, y)

    def on_moved(self, x, y):
        self.pointer = (x, y)
        if self.drag is None:
            return
        kind, start_x, start_y, origin = self.drag
        dx, dy = x - start_x, y - start_y
        if kind == 'move':
            x = max(0, origin[0] + dx)
            y = max(0, origin[1] + dy)
            if self.screen:
                x = min(x, self.screen[0] - self.panel[0] - MARGIN)
                y = min(y, self.screen[1] - self.panel[1] - MARGIN)
            self.place(int(x), int(y))
        else:
            self.resize(origin + dx)

    def on_pressed(self, button, state):
        if button != BUTTON_LEFT:
            return
        if not state:
            self.drag = None
            return
        x, y = self.pointer
        if x >= self.panel[0] - GRIP and y >= self.panel[1] - GRIP:
            self.drag = ('resize', x, y, self.content[0])
        elif y < STRIP:
            self.drag = ('move', x, y, (self.position[0], self.position[1], self.content[0]))

    def receive(self, message):
        if message.get('kind') == 'focus':
            self.show(message.get('name'), message)
        elif message.get('kind') == 'screen':
            self.show(None, None)

    def poll_control(self):
        if self.server is None:
            return
        if self.connection is None:
            try:
                self.connection, _ = self.server.accept()
                self.connection.setblocking(False)
            except (BlockingIOError, OSError):
                return
        try:
            chunk = self.connection.recv(4096)
        except (BlockingIOError, InterruptedError):
            return
        except OSError:
            chunk = b''
        if not chunk:
            self.connection.close()
            self.connection = None
            return
        self.pending += chunk
        while b'\n' in self.pending:
            line, self.pending = self.pending.split(b'\n', 1)
            if not line.strip():
                continue
            try:
                self.receive(json.loads(line))
            except (ValueError, KeyError, TypeError):
                continue

    def run(self):
        last = 0.0
        parent = os.getppid()
        while True:
            if os.getppid() != parent:
                return  # the helper that owns this panel is gone
            self.client.pump(0.01)
            self.poll_control()
            if self.surface.closed:
                return
            now = time.monotonic()
            if now - last >= 0.25:
                last = now
                self.paint()

    def close(self):
        try:
            self.surface.destroy()
        except (OSError, RuntimeError):
            pass
        self.client.close()
        if self.connection is not None:
            self.connection.close()
            self.connection = None
        if self.server is not None:
            self.server.close()
            self.server = None
        if self.control:
            try:
                os.unlink(self.control)
            except OSError:
                pass


def main():
    display, runtime, width, height = sys.argv[1:5]
    control = sys.argv[5] if len(sys.argv) > 5 else None
    preview = Preview(display, runtime, int(width), int(height), control)

    def terminate(*_):
        raise SystemExit(0)

    signal.signal(signal.SIGTERM, terminate)
    try:
        preview.run()
    except (KeyboardInterrupt, SystemExit):
        pass
    finally:
        preview.close()


if __name__ == '__main__':
    main()
