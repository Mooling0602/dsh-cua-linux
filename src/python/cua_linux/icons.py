"""Optional presentation artwork, never an application identity or a command."""
import base64
from io import BytesIO
from pathlib import Path
import os
import re
import subprocess

from PIL import Image, ImageDraw

from .apps import application_icon, share_dirs


def encode(image):
    output = BytesIO()
    image.thumbnail((64, 64), Image.Resampling.LANCZOS)
    image.save(output, format='PNG')
    return 'data:image/png;base64,' + base64.b64encode(output.getvalue()).decode('ascii')


def generic_icon():
    image = Image.new('RGBA', (64, 64))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle((3, 7, 60, 56), 8, '#64748b')
    draw.rounded_rectangle((8, 20, 55, 51), 3, '#e2e8f0')
    for x in (10, 17, 24):
        draw.ellipse((x, 12, x + 3, 15), '#ffffff')
    return encode(image)


def _safe_name(name):
    return bool(name) and re.fullmatch(r'[A-Za-z0-9_+][A-Za-z0-9._+\-]{0,126}', name)


def _icon_names(executable):
    """Icon names to try, most specific first.

    Desktop entries name the artwork independently of the executable (Chrome's
    binary is ``chrome`` while its icon is ``google-chrome``). Fall back to
    package artwork whose name contains the binary name only when the entry
    itself did not name an icon.
    """
    raw = executable.name.removeprefix('.').removesuffix('-wrapped')
    base = raw.removesuffix('-stable').removesuffix('-bin')
    names = []

    def add(name):
        if _safe_name(name) and name not in names:
            names.append(name)

    add(application_icon(executable=str(executable)))
    add(base)
    add(raw)
    aliases = {
        'chrome': ('google-chrome', 'chromium', 'chromium-browser'),
        'chromium': ('chromium-browser', 'chromium'),
        'google-chrome': ('google-chrome',),
        'google-chrome-stable': ('google-chrome',),
    }
    for name in (raw.casefold(), base.casefold()):
        for alias in aliases.get(name, ()):
            add(alias)
    if base:
        for share in share_dirs(str(executable)):
            for size in (64, 48, 96, 128, 32, 256, 512, 24, 16):
                directory = share / 'icons' / 'hicolor' / f'{size}x{size}' / 'apps'
                try:
                    files = sorted(directory.glob('*.png')) if directory.is_dir() else []
                except OSError:
                    files = []
                for file in files:
                    stem = file.stem
                    low = stem.casefold()
                    if base.casefold() in low or low in base.casefold():
                        add(stem)
    return names


def candidates(executable):
    # Never use the self-reported AT-SPI name, a command line or an arbitrary
    # Icon= path. Prefer artwork from the executable's own immutable package.
    names = _icon_names(executable)
    shares = share_dirs(str(executable))
    for name in names:
        for share in shares:
            for size in (64, 48, 96, 128, 32, 256, 512, 24, 16):
                yield share / 'icons' / 'hicolor' / f'{size}x{size}' / 'apps' / f'{name}.png'
            yield share / 'icons' / 'hicolor' / 'scalable' / 'apps' / f'{name}.svg'
            yield share / 'pixmaps' / f'{name}.png'
    for share in shares:
        for size in (64, 48, 96, 128, 32, 256, 512, 24, 16):
            directory = share / 'icons' / 'hicolor' / f'{size}x{size}' / 'apps'
            if not directory.is_dir():
                continue
            for file in sorted(directory.glob('*.png')):
                if file.stem in names:
                    yield file


def icon_for(path):
    if not isinstance(path, str) or not path.startswith('/') or '\0' in path:
        return None
    executable = Path(path)
    if not executable.is_file() or not os.access(executable, os.X_OK):
        return None
    for candidate in candidates(executable):
        try:
            if not candidate.is_file() or candidate.stat().st_size > 2**20:
                continue
            source = candidate
            if candidate.suffix == '.svg':
                renderer = os.environ.get('DSH_CUA_RSVG_CONVERT')
                if not renderer:
                    continue
                # No base URI for external file references; never pass SVG to the UI.
                result = subprocess.run([renderer, '-a', '-w', '64', '-h', '64'],
                                        input=candidate.read_bytes(), stdout=subprocess.PIPE,
                                        stderr=subprocess.DEVNULL, check=True, timeout=2)
                source = BytesIO(result.stdout)
            with Image.open(source, formats=['PNG']) as image:
                if max(image.size) <= 1024:
                    return encode(image.convert('RGBA'))
        except (OSError, ValueError, SyntaxError, Image.DecompressionBombError, subprocess.SubprocessError):
            continue
    return generic_icon()
