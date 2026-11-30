# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
import json
import unittest
from unittest.mock import patch
import demo_events as events


class EventTests(unittest.TestCase):
    def test_actual_nested_entry_return_correlations_and_parent_are_distinct(self):
        captured = []
        with patch('builtins.print', side_effect=lambda line, **_: captured.append(json.loads(line[len('PULLPIRI_DEMO_EVENT '):]))):
            events.command('start', {}, lambda: events.call('DemoControl', 'RuntimeWorkers', 'WorkerReady',
                {'role': 'receive'}, lambda: {'status': 'running'}, lambda _: {'ready': True}),
                parent='web-fixture-op-1')
        self.assertEqual(len(captured), 4)
        self.assertEqual(len({e['correlation_id'] for e in captured}), 1)
        self.assertNotEqual(captured[0]['correlation_id'], 'web-fixture-op-1')
        self.assertTrue(all(e['parent_correlation_id'] == 'web-fixture-op-1' for e in captured))
        self.assertEqual(captured[2]['from'], 'RuntimeWorkers')
        self.assertEqual(captured[2]['to'], 'DemoControl')
        self.assertGreaterEqual(captured[2]['duration_ms'], 0)
        self.assertEqual(len({e['event_id'] for e in captured}), 4)

    def test_error_contents_are_redacted_and_invalid_parent_is_rejected(self):
        captured = []
        with patch('builtins.print', side_effect=lambda line, **_: captured.append(line)):
            with self.assertRaisesRegex(RuntimeError, 'private input'):
                events.call('DemoControl', 'NetworkClient', 'QosCommand', {}, lambda: (_ for _ in ()).throw(RuntimeError('private input')))
        self.assertNotIn('private input', ''.join(captured))
        with self.assertRaises(ValueError):
            events.command('start', {}, lambda: {}, parent='not a correlation')


if __name__ == '__main__':
    unittest.main()
