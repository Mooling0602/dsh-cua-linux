"""One computer-use world and its accessibility bus."""

import dbus

from . import naming
from .constants import DBUS, DBUS_PATH


class World:
    """One computer-use world: its own accessibility bus, screen and seat.

    The real world is the user's desktop, which the agent shares and can only
    drive through consented applications. The virtual world is a headless
    screen the agent owns outright; it runs the user's own files, and only the
    screen, the input seat and the session buses are separate.
    """

    def __init__(self, label, factory=None):
        self.label = label
        self.factory = factory
        self.bus = None
        self.bus_id = None
        self.session = None

    @property
    def virtual(self):
        return self.factory is not None

    @property
    def display_name(self):
        return naming.world_label(self.virtual)

    def start(self):
        """Start the virtual screen on first use, not at helper startup."""
        if self.factory is not None and self.session is None:
            self.session = self.factory()
        return self.session

    def connect(self, timeout):
        if self.bus is not None:
            return self.bus
        address = None
        if self.virtual:
            # The virtual screen hands out its accessibility bus directly; the
            # org.a11y.Bus lookup only exists on a shared desktop bus.
            address = self.start().atspi_address
        if not address:
            session = dbus.SessionBus(private=True)
            try:
                address = session.call_blocking(
                    'org.a11y.Bus', '/org/a11y/bus', 'org.a11y.Bus', 'GetAddress', '', [], timeout=timeout)
            finally:
                session.close()
        bus = dbus.bus.BusConnection(address)
        bus.set_exit_on_disconnect(False)
        try:
            self.bus_id = bus.call_blocking(DBUS, DBUS_PATH, DBUS, 'GetId', '', [], timeout=timeout)
        except (dbus.DBusException, OSError):
            bus.close()
            raise
        self.bus = bus
        return bus

    def close(self):
        if self.bus is not None:
            try:
                self.bus.close()
            except Exception:
                pass
            self.bus = None
        if self.session is not None:
            self.session.close()
            self.session = None
