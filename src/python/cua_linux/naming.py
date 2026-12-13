"""Display names that carry the world an application belongs to."""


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
