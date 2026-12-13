"""Display names that carry the world an application belongs to."""

import json
import os
from pathlib import Path


_LABELS = json.loads(Path(__file__).with_name('labels.json').read_text(encoding='utf-8'))


def message_locale():
    """Use the same message locale for desktop entries and native labels."""
    locale = os.getenv('LC_ALL') or os.getenv('LC_MESSAGES') or os.getenv('LANG') or 'en'
    return locale.split('.')[0].split('@')[0].replace('-', '_')


def world_label(virtual, *, visual=False):
    """Localize the native helper's UI without changing application identity."""
    language = message_locale().split('_')[0].lower()
    labels = _LABELS.get(language, _LABELS['en'])
    key = 'virtual' if virtual else 'real'
    return labels[key + 'Visual' if visual else key]


def world_name(name, world):
    """Name the world after an application name.

    Full-width brackets carry their own side bearing, so a Chinese name needs
    no extra space. An ASCII name takes a space and the narrower ASCII
    brackets, or the two would touch.
    """
    name = (name or '').strip()
    if name.isascii():
        return f'{name} ({world})'
    return f'{name}（{world}）'
