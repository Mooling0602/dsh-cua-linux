"""D-Bus names and request groups shared by the helper."""

SPI = 'org.a11y.atspi.'
REGISTRY = (SPI + 'Registry', '/org/a11y/atspi/accessible/root')
DBUS = 'org.freedesktop.DBus'
DBUS_PATH = '/org/freedesktop/DBus'
ACTIONS = {'listActions', 'performAction', 'invoke', 'click', 'setValue'}
DISCOVERY = {'listApps', 'findApps', 'getApp'}
STATUS = {'getCapabilities', 'permissionStatus'}
INPUT = {'typeText', 'pressKey', 'sendKeyEvent', 'mouseMove', 'toggleMouse', 'paste'}
