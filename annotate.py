"""Best-effort visible indication of what the agent does on the user's screen.

The helper cannot paint from its own process without risking its request loop,
so a small daemon (indicator.py) owns the layer-shell surfaces and this object
only pushes events at it. Every failure is silent: indication is a courtesy,
never a reason an operation fails.
"""
from __future__ import annotations

import json
import os
import socket
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).parent


def spawn(name, *args):
    """Start one of our daemons from the installed module directory.

    The package installs these files as symlinks into the store, and Python
    resolves a symlinked script before choosing sys.path[0], so a plain
    `python3 indicator.py` would not find its sibling modules. Run it through
    runpy with the directory put on the path explicitly instead.
    """
    script = str(HERE / name)
    code = ('import runpy, sys; sys.path.insert(0, {directory!r}); '
            'sys.argv = [{script!r}] + {args!r}; '
            'runpy.run_path({script!r}, run_name="__main__")').format(
                directory=str(HERE), script=script, args=list(args))
    log = os.environ.get('DSH_CUA_DAEMON_LOG')
    return subprocess.Popen([sys.executable, '-c', code], cwd=str(HERE), env=dict(os.environ),
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                            stderr=open(log, 'ab') if log else subprocess.DEVNULL,
                            start_new_session=True)


class Annotations:
    def __init__(self):
        self.disabled = os.environ.get('DSH_CUA_INDICATOR', '1').casefold() in ('0', 'false', 'off')
        self.connection = None
        self.process = None
        self.path = None
        self.failures = 0

    @property
    def available(self):
        return not self.disabled and self.failures < 3

    def _spawn(self):
        runtime = os.environ.get('XDG_RUNTIME_DIR') or '/tmp'
        self.path = os.path.join(runtime, f'dsh-cua-indicator-{os.getpid()}.sock')
        try:
            os.unlink(self.path)
        except OSError:
            pass
        self.process = spawn('indicator.py', self.path)
        deadline = time.monotonic() + 2
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                raise OSError('indicator exited')
            try:
                connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                connection.connect(self.path)
                self.connection = connection
                return
            except OSError:
                connection.close()
                time.sleep(0.05)
        raise OSError('indicator did not start')

    def _send(self, payload):
        if not self.available:
            return
        for attempt in range(2):
            try:
                if self.connection is None:
                    self._spawn()
                self.connection.sendall(json.dumps(payload, ensure_ascii=False).encode() + b'\n')
                return
            except OSError:
                self.connection = None
                if self.process is not None:
                    try:
                        self.process.kill()
                    except OSError:
                        pass
                    self.process = None
                if attempt:
                    self.failures += 1

    def window(self, pid, title, size):
        self._send(dict(kind='window', pid=pid, title=title, width=size[0], height=size[1]))

    def pointer(self, x, y, action='move'):
        self._send(dict(kind='pointer', x=int(round(x)), y=int(round(y)), action=action))

    def clear(self):
        self._send(dict(kind='clear'))

    def close(self):
        if self.connection is not None:
            try:
                self.connection.sendall(b'{"kind":"clear"}\n')
            except OSError:
                pass
            self.connection.close()
            self.connection = None
        if self.process is not None:
            try:
                self.process.terminate()
                self.process.wait(timeout=1)
            except (OSError, subprocess.TimeoutExpired):
                try:
                    self.process.kill()
                except OSError:
                    pass
            self.process = None
        if self.path:
            try:
                os.unlink(self.path)
            except OSError:
                pass


class Preview:
    """A floating panel in the user's session: the virtual screen, or one window."""

    def __init__(self):
        self.disabled = os.environ.get('DSH_CUA_PREVIEW', '1').casefold() in ('0', 'false', 'off')
        self.process = None
        self.display = None
        self.path = None
        self.connection = None

    @property
    def running(self):
        return self.process is not None and self.process.poll() is None

    def start(self, display, runtime, width, height):
        if self.disabled or not os.environ.get('WAYLAND_DISPLAY'):
            return
        if self.running and display == self.display:
            return
        self.close()
        self.path = os.path.join(runtime or '/tmp', f'dsh-cua-preview-{os.getpid()}.sock')
        try:
            self.process = spawn('preview.py', display, runtime, str(width), str(height), self.path)
            self.display = display
        except OSError:
            self.process = None
            self.path = None

    def _connect(self):
        if self.connection is not None:
            return self.connection
        if not self.path:
            return None
        deadline = time.monotonic() + 1
        while time.monotonic() < deadline:
            connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            try:
                connection.connect(self.path)
            except OSError:
                connection.close()
                time.sleep(0.05)
                continue
            self.connection = connection
            return connection
        return None

    def _send(self, payload):
        if self.disabled:
            return
        for _ in range(2):
            connection = self._connect()
            if connection is None:
                return
            try:
                connection.sendall(json.dumps(payload).encode() + b'\n')
                return
            except OSError:
                self.connection = None

    def focus(self, name, bounds):
        """Show one application window at its own resolution and ratio."""
        self._send(dict(kind='focus', name=name, x=int(bounds['x']), y=int(bounds['y']),
                        width=int(bounds['width']), height=int(bounds['height'])))

    def screen(self):
        """Show the whole virtual screen again."""
        self._send(dict(kind='screen'))

    def close(self):
        if self.connection is not None:
            try:
                self.connection.close()
            except OSError:
                pass
            self.connection = None
        if self.process is not None:
            try:
                self.process.terminate()
                self.process.wait(timeout=1)
            except (OSError, subprocess.TimeoutExpired):
                try:
                    self.process.kill()
                except OSError:
                    pass
            self.process = None
        self.display = None
        if self.path:
            try:
                os.unlink(self.path)
            except OSError:
                pass
            self.path = None
