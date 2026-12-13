"""Application identity from freedesktop desktop entries.

Only the entry's display name and a safe icon *name* are used. An Icon= value
is never treated as a path, so a desktop entry cannot make this module read an
arbitrary file.
"""

from __future__ import annotations

import os
import re
import shlex
import shutil
from pathlib import Path

from .naming import message_locale

ICON_NAME = re.compile(r"[A-Za-z0-9_+][A-Za-z0-9._+\-]{0,126}")
MAX_DESKTOP_BYTES = 256 * 1024


def _unique(paths):
    seen = set()
    result = []
    for path in paths:
        path = Path(path)
        if path not in seen:
            seen.add(path)
            result.append(path)
    return result


def _store_root(path):
    parts = Path(path).parts
    if parts[:3] == ('/', 'nix', 'store') and len(parts) >= 5:
        return Path(*parts[:4])
    return None


def share_dirs(executable=None):
    """Share directories that may contain applications and icon themes."""
    result = []
    if executable:
        root = _store_root(executable)
        if root is not None:
            result.append(root / 'share')
    for value in os.environ.get('XDG_DATA_DIRS', '/usr/local/share:/usr/share').split(':'):
        if value.startswith('/'):
            result.append(Path(value))
    home = Path.home()
    result.extend([
        home / '.local/share',
        home / '.local/share/flatpak/exports/share',
        Path('/var/lib/flatpak/exports/share'),
    ])
    return _unique(result)


def _read_desktop(path):
    try:
        if not path.is_file() or path.stat().st_size > MAX_DESKTOP_BYTES:
            return None
        text = path.read_text(encoding='utf-8', errors='replace')
    except OSError:
        return None
    section = None
    values = {}
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith('#'):
            continue
        if line.startswith('[') and line.endswith(']'):
            section = line[1:-1]
            continue
        if section != 'Desktop Entry' or '=' not in line:
            continue
        key, value = line.split('=', 1)
        key = key.strip()
        if key and key not in values:
            values[key] = value.strip()
    return values or None


def _localized(values, key):
    locale = message_locale()
    suffixes = [locale, locale.split('_')[0]] if locale else []
    for suffix in dict.fromkeys(suffixes):
        value = values.get(f'{key}[{suffix}]')
        if value:
            return value
    return (values.get(key) or '').strip() or None


def _exec_tokens(values, target):
    for key in ('TryExec', 'Exec'):
        value = values.get(key, '')
        if not value:
            continue
        try:
            tokens = shlex.split(value)
        except ValueError:
            tokens = value.split()
        # A bare Exec=dolphin resolves via PATH. Do not mistake arguments
        # for executable names, or match based on a basename alone.
        if tokens and tokens[0] == target.name.removeprefix('.').removesuffix('-wrapped'):
            # PATH may hold a different build of the same program (an app
            # started from its own package while the profile names another),
            # so also try the running executable's own directory and its bin/.
            for directory in (None, target.parent, target.parent / 'bin'):
                resolved = shutil.which(tokens[0]) if directory is None else str(directory / tokens[0])
                if resolved and os.path.exists(resolved):
                    yield resolved
        for token in tokens:
            if token.startswith('/'):
                yield token


def _same_executable(values, executable):
    if not executable:
        return False
    target = Path(executable)
    try:
        target_real = target.resolve()
    except OSError:
        target_real = target
    root = _store_root(target)
    for token in _exec_tokens(values, target):
        candidate = Path(token)
        try:
            candidate_real = candidate.resolve()
        except OSError:
            candidate_real = candidate
        if candidate_real == target_real or candidate == target:
            return True
        if (root is not None and candidate_real.parent == target_real.parent
                and target_real.name == f'.{candidate_real.name}-wrapped'):
            return True
        if root is not None and _store_root(candidate) == root:
            target_name = target.name.casefold()
            candidate_name = candidate.name.casefold()
            if target_name in candidate_name or candidate_name in target_name:
                return True
    return False


def desktop_entry(app_id=None, executable=None):
    """First matching desktop entry, preferring an exact application id."""
    app_id = (app_id or '').strip()
    wanted = app_id.casefold()
    for share in share_dirs(executable) if wanted else ():
        directory = share / 'applications'
        try:
            entries = sorted(directory.glob('*.desktop')) if directory.is_dir() else []
        except OSError:
            entries = []
        for path in entries:
            values = _read_desktop(path)
            if values is None:
                continue
            if wanted and (path.stem.casefold() == wanted
                           or (values.get('StartupWMClass') or '').casefold() == wanted):
                return values
    if executable:
        for share in share_dirs(executable):
            directory = share / 'applications'
            try:
                entries = sorted(directory.glob('*.desktop')) if directory.is_dir() else []
            except OSError:
                entries = []
            for path in entries:
                values = _read_desktop(path)
                if values is not None and _same_executable(values, executable):
                    return values
    return None


def application_name(app_id=None, title=None, executable=None):
    """Desktop application name, falling back to the window title."""
    values = desktop_entry(app_id, executable)
    name = _localized(values, 'Name') if values is not None else None
    return name or (title or '').strip()


def application_icon(app_id=None, executable=None):
    """Safe icon name from a desktop entry, or None."""
    values = desktop_entry(app_id, executable)
    icon = (values.get('Icon') or '').strip() if values is not None else ''
    if icon.endswith(('.png', '.svg', '.xpm')):
        icon = icon.rsplit('.', 1)[0]
    return icon if ICON_NAME.fullmatch(icon) else None
