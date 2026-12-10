# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
import json
import unittest
from unittest.mock import patch
import simulator_events as events
import concurrent.futures
import os
from pathlib import Path
import tempfile
import yaml_history


class EventTests(unittest.TestCase):
    def test_actual_nested_entry_return_correlations_and_parent_are_distinct(self):
        captured = []
        with patch('builtins.print', side_effect=lambda line, **_: captured.append(json.loads(line[len('PULLPIRI_QOS_SIM_EVENT '):]))):
            events.command('start', {}, lambda: events.call('SimulatorControl', 'RuntimeWorkers', 'WorkerReady',
                {'role': 'receive'}, lambda: {'status': 'running'}, lambda _: {'ready': True}),
                parent='web-fixture-op-1')
        self.assertEqual(len(captured), 4)
        self.assertEqual(len({e['correlation_id'] for e in captured}), 1)
        self.assertNotEqual(captured[0]['correlation_id'], 'web-fixture-op-1')
        self.assertTrue(all(e['parent_correlation_id'] == 'web-fixture-op-1' for e in captured))
        self.assertEqual(captured[2]['from'], 'RuntimeWorkers')
        self.assertEqual(captured[2]['to'], 'SimulatorControl')
        self.assertGreaterEqual(captured[2]['duration_ms'], 0)
        self.assertEqual(len({e['event_id'] for e in captured}), 4)

    def test_error_contents_are_redacted_and_invalid_parent_is_rejected(self):
        captured = []
        with patch('builtins.print', side_effect=lambda line, **_: captured.append(line)):
            with self.assertRaisesRegex(RuntimeError, 'private input'):
                events.call('SimulatorControl', 'NetworkClient', 'QosCommand', {}, lambda: (_ for _ in ()).throw(RuntimeError('private input')))
        self.assertNotIn('private input', ''.join(captured))
        with self.assertRaises(ValueError):
            events.command('start', {}, lambda: {}, parent='not a correlation')


class YamlHistoryTests(unittest.TestCase):
    def test_concurrent_receipts_retention_and_restart_read(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {'PULLPIRI_RECEIVER_DIR': directory}):
            text = '# original formatting\nkind: Scenario\nmetadata: {name: example}\nspec: {action: launch}\n'
            def submit(index):
                receipt = yaml_history.record(text)
                yaml_history.finish(receipt, 'connection failed' if index % 2 else None)
            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
                list(pool.map(submit, range(110)))
            entries = json.loads((Path(directory) / 'yaml-submissions.json').read_text())
            self.assertEqual(len(entries), 100)
            self.assertEqual(len({entry['id'] for entry in entries}), 100)
            self.assertTrue(all(entry['yaml'] == text for entry in entries))
            self.assertEqual({entry['status'] for entry in entries}, {'accepted', 'failed'})
            self.assertTrue(all(entry['name'] == 'example.yaml' for entry in entries))
            yaml_history.clear(directory)
            self.assertEqual(json.loads((Path(directory) / 'yaml-submissions.json').read_text()), [])


if __name__ == '__main__':
    unittest.main()
