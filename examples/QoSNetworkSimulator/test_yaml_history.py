# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
import concurrent.futures
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import yaml_history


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