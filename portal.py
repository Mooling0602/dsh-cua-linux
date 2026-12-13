"""One user-selected window per frame. No desktop capture or remote input."""
from contextlib import closing, suppress
from io import BytesIO
import os
import secrets
import select
import shutil
import subprocess
import time

import dbus
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib
from PIL import Image

SERVICE = 'org.freedesktop.portal.Desktop'
DESKTOP = '/org/freedesktop/portal/desktop'
CAST = 'org.freedesktop.portal.ScreenCast'
WINDOW = 2


class Refusal(Exception):
    def __init__(self, code, message):
        self.code = code
        super().__init__(message)


def available():
    if not shutil.which('gst-launch-1.0'):
        return False
    try:
        with closing(dbus.SessionBus(private=True)) as bus:
            sources = bus.call_blocking(SERVICE, DESKTOP, 'org.freedesktop.DBus.Properties',
                                        'Get', 'ss', [CAST, 'AvailableSourceTypes'], timeout=1)
            return bool(sources & WINDOW)
    except (dbus.DBusException, OSError, TypeError):
        return False


def remaining(deadline):
    delay = deadline - time.monotonic()
    if delay <= 0:
        raise Refusal('SCREENSHOT_TIMEOUT', 'Window selection or capture timed out')
    return delay


def request(bus, method, signature, args, options, deadline, check):
    # Subscribe before making the call: the response may precede the reply.
    token = 'cua' + secrets.token_hex(16)
    sender = bus.get_unique_name()[1:].replace('.', '_')
    path = f'{DESKTOP}/request/{sender}/{token}'
    response = []
    match = bus.add_signal_receiver(lambda code, data: response.append((code, data)),
                                    'Response', 'org.freedesktop.portal.Request', SERVICE, path)
    try:
        check()
        actual = bus.call_blocking(SERVICE, DESKTOP, CAST, method, signature + 'a{sv}',
                                   [*args, dict(options, handle_token=token)], timeout=remaining(deadline))
        if actual != path:
            raise Refusal('SCREENSHOT_FAILED', 'Unexpected portal request handle')
        context = GLib.MainContext.default()
        while not response:
            check()
            if not context.iteration(False):
                time.sleep(min(0.02, remaining(deadline)))
            remaining(deadline)
        code, data = response[0]
        if code == 1:
            raise Refusal('SCREENSHOT_CANCELLED', 'Window sharing cancelled; do not retry without permission')
        if code:
            raise Refusal('SCREENSHOT_FAILED', 'Desktop portal refused window sharing')
        return data
    finally:
        match.remove()
        if not response:
            with suppress(dbus.DBusException):
                bus.call_blocking(SERVICE, path, 'org.freedesktop.portal.Request', 'Close', '', [], timeout=0.3)


def stream_node(streams, size):
    if len(streams) != 1:
        raise Refusal('SCREENSHOT_FAILED', 'Select exactly one window')
    node, properties = streams[0]
    if properties.get('source_type') != WINDOW or not 0 < node < 0xffffffff:
        raise Refusal('SCREENSHOT_FAILED', 'Portal did not confirm a window-only stream')
    # The portal's optional size is in compositor coordinates, not pixels.
    if 'size' in properties and tuple(properties['size']) != size:
        raise Refusal('WINDOW_CHANGED', 'Selected window size differs; verify the requested window')
    return int(node)


def read_frame(command, fds, deadline, limit, check):
    check()
    data = bytearray()
    with subprocess.Popen(command, pass_fds=fds, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as child:
        try:
            while True:
                check()
                if not select.select([child.stdout], [], [], min(0.05, remaining(deadline)))[0]:
                    continue
                part = os.read(child.stdout.fileno(), 65536)
                if not part:
                    break
                data.extend(part)
                if len(data) > limit:
                    raise Refusal('NATIVE_RESPONSE_LIMIT', 'Window image exceeds the configured response size')
            if child.wait(timeout=remaining(deadline)) or not data:
                raise Refusal('SCREENSHOT_FAILED', 'No frame returned for this window')
        finally:
            if child.poll() is None:
                child.kill()
    return data


def frame(fd, node, deadline, limit, check):
    # Use the portal's restricted remote, never the default PipeWire socket.
    command = ['gst-launch-1.0', '-q', 'pipewiresrc', f'fd={fd}', f'path={node}', 'num-buffers=1',
               '!', 'videoconvert', '!', 'video/x-raw,format=RGB', '!', 'pngenc', 'snapshot=true',
               '!', 'fdsink', 'fd=1', 'sync=false']
    return read_frame(command, (fd,), deadline, limit, check)


def validate_image(png, size):
    try:
        with Image.open(BytesIO(png), formats=['PNG']) as image:
            w, h = image.size
            image.verify()
    except (OSError, ValueError, SyntaxError, Image.DecompressionBombError) as error:
        raise Refusal('SCREENSHOT_FAILED', 'Invalid window image') from error
    width, height = size
    if abs(w * height - h * width) > max(width, height):
        raise Refusal('WINDOW_CHANGED', 'Image aspect ratio differs from the requested window')
    return png, w, h


def capture(size, timeout, limit, check):
    deadline = time.monotonic() + timeout
    try:
        # Closing this private connection also drops unfinished requests and
        # the session, including on helper termination or host cancellation.
        with closing(dbus.SessionBus(private=True, mainloop=DBusGMainLoop())) as bus:
            bus.set_exit_on_disconnect(False)
            result = request(bus, 'CreateSession', '', [], {'session_handle_token': 'cua' + secrets.token_hex(16)},
                             deadline, check)
            session = dbus.ObjectPath(result['session_handle'])
            try:
                request(bus, 'SelectSources', 'o', [session], {'types': dbus.UInt32(WINDOW), 'multiple': False},
                        deadline, check)
                result = request(bus, 'Start', 'os', [session, ''], {}, deadline, check)
                node = stream_node(result['streams'], size)
                check()
                fd = bus.call_blocking(SERVICE, DESKTOP, CAST, 'OpenPipeWireRemote', 'oa{sv}',
                                       [session, {}], timeout=remaining(deadline)).take()
                try:
                    png = frame(fd, node, deadline, limit, check)
                finally:
                    os.close(fd)
            finally:
                with suppress(dbus.DBusException):
                    bus.call_blocking(SERVICE, session, 'org.freedesktop.portal.Session', 'Close', '', [], timeout=0.3)
        return validate_image(png, size)
    except (dbus.DBusException, KeyError, TypeError, ValueError, OSError, subprocess.TimeoutExpired,
            SyntaxError, Image.DecompressionBombError) as error:
        raise Refusal('SCREENSHOT_FAILED', 'Check the single-window ScreenCast portal and PipeWire') from error
