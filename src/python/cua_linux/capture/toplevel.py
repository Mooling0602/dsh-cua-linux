"""Resolve a trusted PID to an ext-foreign-toplevel identifier, not a screen region."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time

from ..errors import Refusal
from . import portal


def backend(session=None):
    # A virtual screen is its own trust domain: the compositor there only ever
    # carries windows the agent started, so its geometry is authoritative.
    if session is not None:
        return 'virtual'
    # Never drop from a failed verified lookup into an unrelated picker.
    mode = os.environ.get('DSH_CUA_CAPTURE', 'verified')
    if mode == 'portal':
        return 'portal' if portal.available() else None
    if mode == 'verified' and shutil.which('grim') and umbriel_command():
        return 'verified'
    return None


def umbriel_command():
    # Optional adapter. ext-foreign-toplevel-list alone does not publish PIDs.
    display = os.environ.get('WAYLAND_DISPLAY', '')
    runtime = os.environ.get('XDG_RUNTIME_DIR', '')
    socket = os.environ.get('UMBRIEL_SOCKET', '')
    if not runtime or not re.fullmatch(r'wayland-[0-9]+', display):
        return None
    if socket != f'{runtime}/umbriel-{display}.sock' or not Path(socket).is_socket():
        return None
    return shutil.which('umbriel', path='/run/current-system/sw/bin:/usr/bin:/usr/local/bin')


def resolve(pid, title, size, session=None):
    return placement(pid, title, size, session)[0]


def windows(session=None):
    """Compositor windows with a trusted PID, for apps without AT-SPI.

    The virtual screen already lists its own windows; the shared desktop needs
    the optional adapter because ext-foreign-toplevel-list publishes no PID.
    """
    if session is not None:
        return session.windows()
    command = umbriel_command()
    if not command:
        raise Refusal('UNSUPPORTED_OPERATION', 'No trusted window list provider')
    try:
        result = subprocess.run([command, 'windows', '--json'], check=True, timeout=2,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        rows = json.loads(result.stdout)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise Refusal('SCREENSHOT_FAILED', 'Cannot read the window list') from error
    return [dict(id=row.get('id'), pid=row.get('pid'), app=row.get('app_id') or row.get('app'),
                 title=row.get('title') or '', x=row.get('x', 0), y=row.get('y', 0),
                 width=row.get('w', 0), height=row.get('h', 0),
                 visible=row.get('visible', True), minimized=row.get('minimized', False),
                 xwayland=row.get('xwayland', False))
            for row in rows if row.get('pid')]


def placement(pid, title, size, session=None):
    """Trusted identifier and compositor placement of one unique window."""
    if session is not None:
        return session.placement(pid, title, size)
    command = umbriel_command()
    if not command:
        raise Refusal('UNSUPPORTED_OPERATION', 'No trusted window identifier provider')
    try:
        result = subprocess.run([command, 'windows', '--json'], check=True, timeout=2,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        rows = json.loads(result.stdout)
        candidates = [row for row in rows if row['pid'] == pid and row['title'] == title
                      and (row['w'], row['h']) == size]
        if len(candidates) == 1:
            row = candidates[0]
            if (row['visible'] is True and row['xwayland'] is False and not row['minimized']
                    and re.fullmatch(r'[0-9a-f]{32}', row['id'])):
                return row['id'], row['x'], row['y']
    except (OSError, KeyError, ValueError, TypeError, subprocess.SubprocessError) as error:
        raise Refusal('SCREENSHOT_FAILED', 'Cannot verify window ownership') from error
    raise Refusal('WINDOW_CHANGED', 'No unique visible native window matches the approved process')


def capture(identifier, size, timeout, limit, check, session=None):
    if session is not None:
        return portal.validate_image(session.capture(identifier, timeout), size)
    try:
        png = portal.read_frame(['grim', '-T', identifier, '-'], (), time.monotonic() + timeout, limit, check)
    except (OSError, subprocess.SubprocessError) as error:
        raise Refusal('SCREENSHOT_FAILED', 'Single-window capture unavailable') from error
    return portal.validate_image(png, size)
