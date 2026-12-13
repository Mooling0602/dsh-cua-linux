"""JSONL entry point used by the Desktop Host's NativeClient."""

import json
import os
import select
import signal
import subprocess
import sys

import dbus

from .desktop import Desktop
from .errors import Refusal
from .input import wlr as input_wlr


def requests(desktop):
    # The Host sends one request at a time. Notice an externally closed
    # compositor even while the Agent is idle and stdin stays open.
    while True:
        session = desktop.worlds['virtual'].session
        if session is not None:
            ready = select.select([sys.stdin], [], [], 0.5)[0]
            if session.finished():
                desktop.close_virtual()
            if not ready:
                continue
        line = sys.stdin.readline()
        if not line:
            return
        yield line


def terminate(*_):
    # NativeClient disposes its per-Agent child with SIGTERM, not just EOF.
    raise SystemExit(0)


def main():
    limit = int(sys.argv[2])
    deadline = int(sys.argv[3]) / 1000 if len(sys.argv) > 3 else 30
    desktop = Desktop(int(sys.argv[1]) / 1000, max(0.1, deadline - 1), limit)
    # Both worlds are always offered: the real desktop for taking over running
    # applications, and a virtual screen for work the user's screen need not
    # show. The virtual screen starts on first use, not at startup.
    desktop.enable_virtual(os.environ.get('DSH_CUA_VIRTUAL_SCREEN_SIZE', '1280x720'))
    signal.signal(signal.SIGTERM, terminate)
    try:
        for line in requests(desktop):
            if not line.strip():
                continue
            frame = json.loads(line)
            if frame.get('type') == 'cancel':
                continue
            reply = {'id': frame['id']}
            try:
                reply['result'] = desktop.request(frame['method'], frame['params'])
            except Refusal as error:
                reply['error'] = dict(code=error.code, message=str(error))
            except input_wlr.InputError as error:
                reply['error'] = dict(code=error.code, message=str(error))
            except subprocess.SubprocessError:
                reply['error'] = dict(code='SCREENSHOT_FAILED', message='The display provider did not respond')
            except (dbus.DBusException, OSError, ValueError, TypeError, OverflowError):
                reply['error'] = dict(code='ACCESSIBILITY_ERROR', message='Check AT-SPI availability and refresh the application')
            data = json.dumps(reply, ensure_ascii=False).encode()
            if len(data) + 1 > limit:
                data = json.dumps(dict(id=frame['id'], error=dict(code='NATIVE_RESPONSE_LIMIT', message='Reduce tree limits'))).encode()
            sys.stdout.buffer.write(data + b'\n')
            sys.stdout.buffer.flush()
    finally:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        desktop.close()


if __name__ == '__main__':
    main()
