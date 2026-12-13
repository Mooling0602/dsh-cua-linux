"""Click-through layer-shell surfaces for on-screen annotations.

The overlay is compositor-level paint, not a window: every surface is put on the
overlay layer with an empty input region, so it never steals focus, never
receives pointer events, and disappears with its client.
"""
from __future__ import annotations

import mmap
import os
import select

from PIL import Image, ImageChops
from pywayland.client import Display
from pywayland.protocol.wayland import WlCompositor, WlSeat, WlShm

from ..protocols import wlr_layer_shell_unstable_v1 as layer_shell

ARGB8888 = 0
BYTES_PER_PIXEL = 4


def premultiplied_bgra(image):
    """Wayland wl_shm buffers are premultiplied ARGB8888, little-endian on disk.

    Wayland expects premultiplied alpha and stores it as bytes B, G, R, A.
    The channel work is done with Pillow so an interactive window redraws at
    frame rate instead of walking every pixel in Python.
    """
    red, green, blue, alpha = image.convert('RGBA').split()
    premultiplied = Image.merge('RGBA', (ImageChops.multiply(blue, alpha),
                                        ImageChops.multiply(green, alpha),
                                        ImageChops.multiply(red, alpha), alpha))
    return premultiplied.tobytes()


class LayerClient:
    """One Wayland connection shared by every surface of a single annotation."""

    def __init__(self, namespace='dsh-cua-indicator'):
        self.namespace = namespace
        self.display = Display()
        self.display.connect()
        self.registry = self.display.get_registry()
        self.compositor = None
        self.shm = None
        self.shell = None
        self.seat = None
        self.pointer = None
        self.focus = None
        self.surfaces = {}
        self.registry.dispatcher['global'] = self._global
        self.registry.dispatcher['global_remove'] = lambda registry, name: None
        self.display.roundtrip()
        if self.seat is not None:
            self._listen(self.seat.get_pointer())
        if self.compositor is None or self.shm is None or self.shell is None:
            missing = [name for name, value in (('wl_compositor', self.compositor), ('wl_shm', self.shm),
                                                ('zwlr_layer_shell_v1', self.shell)) if value is None]
            raise RuntimeError(f'Layer overlay unsupported: missing {", ".join(missing)}')

    def _global(self, registry, name, interface, version):
        if interface == 'wl_compositor':
            self.compositor = registry.bind(name, WlCompositor, min(version, 4))
        elif interface == 'wl_shm':
            self.shm = registry.bind(name, WlShm, 1)
        elif interface == 'zwlr_layer_shell_v1':
            self.shell = registry.bind(name, layer_shell.ZwlrLayerShellV1, min(version, 4))
        elif interface == 'wl_seat':
            self.seat = registry.bind(name, WlSeat, min(version, 7))

    def _listen(self, pointer):
        """Deliver pointer input to whichever of our surfaces has focus."""
        self.pointer = pointer
        pointer.dispatcher['enter'] = self._enter
        pointer.dispatcher['leave'] = self._leave
        pointer.dispatcher['motion'] = self._motion
        pointer.dispatcher['button'] = self._button

    def _enter(self, pointer, serial, surface, x, y):
        target = self.surfaces.get(surface)
        self.focus = target
        if target is not None:
            target.entered(x, y)

    def _leave(self, pointer, serial, surface):
        if self.focus is not None:
            self.focus.left()
        self.focus = None

    def _motion(self, pointer, time, x, y):
        if self.focus is not None:
            self.focus.moved(x, y)

    def _button(self, pointer, serial, time, button, state):
        if self.focus is not None:
            self.focus.pressed(button, state)

    def surface(self, width, height, x=0, y=0, layer='overlay', anchor=('top', 'left'),
                margin=None, click_through=True, scale=1):
        return LayerSurface(self, width, height, x, y, layer, anchor, margin, click_through, scale)

    def pump(self, timeout=0.05):
        """Dispatch what arrived, waiting at most `timeout` for the first event."""
        self.display.flush()
        try:
            readable = select.select([self.display.get_fd()], [], [], timeout)[0]
        except (OSError, ValueError):
            return False
        if readable:
            self.display.dispatch(block=True)
        return bool(readable)

    def close(self):
        try:
            self.display.disconnect()
        except (OSError, RuntimeError):
            pass


class LayerSurface:
    """A transparent rectangle of pixels anchored to the top-left corner."""

    def __init__(self, client, width, height, x=0, y=0, layer='overlay',
                 anchor=('top', 'left'), margin=None, click_through=True, scale=1):
        self.client = client
        self.width = 0
        self.height = 0
        self.x = x
        self.y = y
        self._anchor = tuple(anchor)
        self._margin = tuple(margin) if margin is not None else (y, 0, 0, x)
        self.click_through = click_through
        self._region = None
        self.closed = False
        self.configured = None
        self._configured = False
        self._buffer_size = 0
        self._index = 0
        self._visible = False
        self.surface = client.compositor.create_surface()
        self.scale = max(1, int(scale))
        self.surface.set_buffer_scale(self.scale)
        layer_value = getattr(layer_shell.ZwlrLayerShellV1.layer, layer)
        self.layer = client.shell.get_layer_surface(self.surface, None, layer_value, client.namespace)
        self.layer.dispatcher['configure'] = self._configure
        self.layer.dispatcher['closed'] = self._closed
        mask = 0
        for edge in self._anchor:
            mask |= getattr(layer_shell.ZwlrLayerSurfaceV1.anchor, edge).value
        self.layer.set_anchor(mask)
        self.layer.set_exclusive_zone(-1)
        self.layer.set_keyboard_interactivity(layer_shell.ZwlrLayerSurfaceV1.keyboard_interactivity.none)
        client.surfaces[self.surface] = self
        self._resize(width, height)
        self.input_rect(0, 0, width, height)
        self._commit()
        self._wait_configure()

    def _configure(self, layer, serial, width, height):
        self.layer.ack_configure(serial)
        self.configured = (width, height)
        self._configured = True

    def _closed(self, layer):
        self.closed = True

    def input_rect(self, x, y, width, height):
        """Restrict pointer input to one rectangle, or to nothing at all."""
        region = self.client.compositor.create_region()
        if not self.click_through and width > 0 and height > 0:
            region.add(int(x), int(y), int(width), int(height))
        self.surface.set_input_region(region)
        previous, self._region = self._region, region
        if previous is not None:
            previous.destroy()
        self._commit()

    def entered(self, x, y):
        """Pointer focus arrived."""

    def left(self):
        """Pointer focus left."""

    def moved(self, x, y):
        """Pointer moved in surface coordinates."""

    def pressed(self, button, state):
        """A pointer button changed state (1 for pressed)."""

    def _wait_configure(self, timeout=1.0):
        deadline = timeout
        while not self._configured and not self.closed and deadline > 0:
            self.client.pump(0.05)
            deadline -= 0.05

    def _commit(self):
        self.surface.commit()
        self.client.display.flush()

    def _resize(self, width, height):
        width = max(1, int(width))
        height = max(1, int(height))
        if (width, height) == (self.width, self.height) and self._buffer_size:
            return
        self._release()
        self.width = width
        self.height = height
        stride = width * BYTES_PER_PIXEL
        size = stride * height
        self._buffer_size = size
        self._fd = os.memfd_create('dsh-cua-overlay', 0)
        os.ftruncate(self._fd, size * 2)
        self._map = mmap.mmap(self._fd, size * 2, mmap.MAP_SHARED, mmap.PROT_READ | mmap.PROT_WRITE)
        self._pool = self.client.shm.create_pool(self._fd, size * 2)
        self._buffers = [self._pool.create_buffer(index * size, width, height, stride, ARGB8888)
                         for index in range(2)]
        self._index = 0
        self.layer.set_size(width, height)
        self._moved()

    def _moved(self):
        self.layer.set_margin(*self._margin)

    def margins(self, top, right, bottom, left):
        self._margin = (top, right, bottom, left)
        self._moved()
        self._commit()

    def _release(self):
        if not self._buffer_size:
            return
        for buffer in self._buffers:
            buffer.destroy()
        self._pool.destroy()
        self._map.close()
        os.close(self._fd)
        self._buffer_size = 0

    def move(self, x, y):
        if (x, y) == (self.x, self.y):
            return
        self.x, self.y = x, y
        if 'top' in self._anchor and 'left' in self._anchor:
            self._margin = (y, 0, 0, x)
        self._moved()
        self._commit()

    def geometry(self, x, y, width, height):
        self._resize(width, height)
        self.x, self.y = x, y
        if 'top' in self._anchor and 'left' in self._anchor:
            self._margin = (y, 0, 0, x)
        self._moved()
        self._commit()

    def paint(self, image):
        if self.closed:
            return
        if image.size != (self.width, self.height):
            self._resize(*image.size)
            self._commit()
        data = premultiplied_bgra(image)
        size = self._buffer_size
        self._map.seek(self._index * size)
        self._map.write(data)
        self.surface.attach(self._buffers[self._index], 0, 0)
        self.surface.damage(0, 0, self.width, self.height)
        self._commit()
        self._index ^= 1
        self._visible = True

    def clear(self):
        if not self._visible:
            return
        self.surface.attach(None, 0, 0)
        self._commit()
        self._visible = False

    def destroy(self):
        self.clear()
        self._release()
        self.client.surfaces.pop(self.surface, None)
        if self.client.focus is self:
            self.client.focus = None
        if self._region is not None:
            self._region.destroy()
            self._region = None
        self.layer.destroy()
        self.surface.destroy()
