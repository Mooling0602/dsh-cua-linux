"""Offline regressions for the AT-SPI transport and Action interface."""
import unittest
from unittest.mock import Mock, patch

import dbus

from cua_linux.constants import DBUS, REGISTRY, SPI
from cua_linux.desktop import Desktop
from cua_linux.errors import Refusal
from cua_linux.util import action_names


def error(name):
    return dbus.DBusException(name=DBUS + '.Error.' + name)


class TransportTests(unittest.TestCase):
    def setUp(self):
        self.desktop = Desktop(1, visual=False)
        self.old = self.desktop.bus = Mock()
        self.old.call_blocking.side_effect = error('Disconnected')
        self.desktop.apps['old'] = (REGISTRY, 'id', 'app', self.desktop.worlds['real'])
        self.desktop.snapshots['old'] = ('snapshot', None, {})
        self.enterContext(patch('cua_linux.desktop.check_cancelled'))
        self.session = self.enterContext(patch('dbus.SessionBus')).return_value
        self.new = self.enterContext(patch('dbus.bus.BusConnection')).return_value

    def test_discovery_retries_from_root_and_drops_grants(self):
        self.new.call_blocking.side_effect = ['new-id', []]
        self.assertEqual(self.desktop.request('listApps', {}), [])
        self.old.close.assert_called_once()
        self.session.close.assert_called_once()
        self.assertEqual(self.desktop.bus_id, 'new-id')
        self.assertFalse(self.desktop.snapshots)
        with self.assertRaises(Refusal) as caught:
            self.desktop.request('listWindows', {'appHandle': 'old'})
        self.assertEqual(caught.exception.code, 'APP_ACCESS_REQUIRED')

    def test_no_reply_on_closed_connection_is_not_a_peer_timeout(self):
        self.old.call_blocking.side_effect = error('NoReply')
        self.old.get_is_connected.return_value = False
        self.new.call_blocking.side_effect = ['new-id', []]
        self.assertTrue(self.desktop.request('getCapabilities', {})['permissions']['accessibility'])

    def test_live_bus_peer_failure_keeps_grants(self):
        self.old.call_blocking.side_effect = error('NoReply')
        self.old.get_is_connected.return_value = True
        self.assertFalse(self.desktop.request('permissionStatus', {})['accessibility'])
        self.old.close.assert_not_called()
        self.assertIn('old', self.desktop.apps)

    def test_retry_is_bounded(self):
        self.new.call_blocking.side_effect = ['new-id', error('Disconnected')]
        self.assertFalse(self.desktop.request('permissionStatus', {})['accessibility'])
        self.assertIsNone(self.desktop.bus)
        self.new.close.assert_called_once()

    def test_failed_handshake_is_not_cached(self):
        self.desktop.bus = None
        self.new.call_blocking.side_effect = error('Disconnected')
        self.assertFalse(self.desktop.request('permissionStatus', {})['accessibility'])
        self.assertIsNone(self.desktop.bus)
        self.new.close.assert_called_once()

    def test_input_is_not_replayed(self):
        self.desktop.identity = Mock(return_value=(1, '/test', 'id'))
        self.desktop.snapshots['old'][2]['e1'] = ([REGISTRY], 'button', 'test')
        self.old.call_blocking.side_effect = ['button', 'test', [SPI + 'Action'],
                                              [('press', '', '')], error('Disconnected')]
        with self.assertRaises(Refusal) as caught:
            self.desktop.request('invoke', dict(appHandle='old', snapshotId='snapshot', elementId='e1'))
        self.assertEqual(caught.exception.code, 'APP_ACCESS_REVOKED')
        self.assertEqual(self.old.call_blocking.call_args.args[3], 'DoAction')
        self.assertFalse(self.desktop.apps)
        self.new.call_blocking.assert_not_called()


class ActionTests(unittest.TestCase):
    def setUp(self):
        self.desktop = Desktop(1, visual=False)
        self.desktop.name = Mock(return_value='test')
        self.desktop.call = Mock(side_effect=self.call)
        self.bulk = ['', '']
        self.names = ['press', 'showContextMenu']
        self.dispatched = []
        self.role = 'button'

    def call(self, ref, interface, method, *args):
        if method == 'GetRoleName':
            return self.role
        if method == 'GetInterfaces':
            return [SPI + 'Action']
        if method == 'GetActions':
            return [(name, '', '') for name in self.bulk]
        if method == 'GetName':
            if self.names is None:
                raise error('UnknownMethod')
            return self.names[args[1]]
        if method == 'DoAction':
            self.dispatched.append(args[1])
            return True
        self.fail(method)

    def act(self, method, **params):
        self.desktop.snapshots['app'] = ('s', None, {'e1': ([REGISTRY], self.role, 'test')})
        return self.desktop.act(method, dict(appHandle='app', snapshotId='s', elementId='e1', **params), REGISTRY)

    def test_chrome_bulk_names_are_empty(self):
        self.assertEqual(self.act('listActions'), self.names)
        self.act('invoke')
        self.act('performAction', action='showContextMenu')
        self.names.reverse()
        self.act('click')
        self.assertEqual(self.dispatched, [0, 1, 1])

    def test_anonymous_and_duplicate_indices(self):
        self.assertEqual(action_names(['', 'action0', 'press', 'press']), ['_action0', 'action0', 'press', 'action3'])
        self.names = None
        self.assertEqual(self.act('listActions'), ['action0', 'action1'])
        self.assertFalse(self.act('invoke')['dispatched'])
        self.act('performAction', action='action1')
        with self.assertRaises(Refusal):
            self.act('performAction', action='action2')
        self.assertEqual(self.dispatched, [1])

    def test_only_a_single_anonymous_button_can_default(self):
        self.bulk = self.names = [' ']
        self.act('invoke')
        self.role = 'frame'
        self.assertFalse(self.act('invoke')['dispatched'])
        self.bulk = ['window.close']
        self.assertFalse(self.act('invoke')['dispatched'])
        self.assertEqual(self.dispatched, [0])
