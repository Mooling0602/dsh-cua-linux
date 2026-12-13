"""Small protocol helpers shared by the desktop provider."""

import hashlib
import json
import select
import sys

from .errors import Refusal


def system_input(params):
    return params.get('useSystemInput') is True


def digest(*parts):
    return hashlib.sha256(json.dumps(parts).encode()).hexdigest()


def action_names(names):
    # Preserve DoAction indices and reserve even names occurring later in the
    # list. A real action called 'action0' must not shadow an anonymous one.
    reserved = set(names)
    seen = set()
    result = []
    for index, name in enumerate(names):
        if not name.strip() or name in seen:
            name = f'action{index}'
            while name in reserved:
                name = '_' + name
            reserved.add(name)
        seen.add(name)
        result.append(name)
    return result


def check_cancelled():
    # NativeClient sends at most one operation at a time. The only other
    # frame while it is pending is cancellation. Never queue input behind it.
    if select.select([sys.stdin], [], [], 0)[0]:
        raise Refusal('NATIVE_CANCELLED', 'Request interrupted; inspect fresh state')
