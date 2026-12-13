"""Optional presentation artwork, never an application identity or a command."""
import base64
from io import BytesIO
from pathlib import Path
import os
import re

from PIL import Image, ImageDraw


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


def candidates(executable):
    # Never use the self-reported AT-SPI name, a command line or an arbitrary
    # Icon= path. Prefer artwork from the executable's own immutable package.
    name = executable.name.removeprefix('.').removesuffix('-wrapped')
    if not re.fullmatch(r'[A-Za-z0-9_+][A-Za-z0-9._+\-]{0,126}', name):
        return
    shares = []
    if executable.parts[:3] == ('/', 'nix', 'store') and len(executable.parts) >= 5:
        shares.append(Path(*executable.parts[:4]) / 'share')
    shares.extend(Path(d) for d in os.environ.get('XDG_DATA_DIRS', '/usr/local/share:/usr/share').split(':')
                  if d.startswith('/'))
    for share in dict.fromkeys(shares):
        for size in (64, 48, 96, 128, 32, 256, 512, 24, 16):
            yield share / 'icons' / 'hicolor' / f'{size}x{size}' / 'apps' / f'{name}.png'
        yield share / 'pixmaps' / f'{name}.png'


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
            with Image.open(candidate, formats=['PNG']) as image:
                if max(image.size) <= 1024:
                    return encode(image.convert('RGBA'))
        except (OSError, ValueError, SyntaxError, Image.DecompressionBombError):
            continue
    return generic_icon()
