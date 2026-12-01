# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0

"""Test termination ownership, pause acknowledgements, and mutation guards.

Uses mocked native/Podman observation. Assertions, unexpected direct mutation,
or acknowledgement handling errors are reported as unittest failures.
"""
import json
import unittest
import tempfile
from pathlib import Path
from unittest.mock import patch
import network_workloads as workloads


class StopTests(unittest.TestCase):
    def test_pause_resume_require_all_seventeen_worker_acknowledgements(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            marker = directory / 'test.pause'
            workers = [Path(str(marker) + f'.{branch}-{stream}-{role}.ack')
                       for branch in ['original', 'managed'] for stream in ['ad', 'realtime', 'ivi', 'deadline'] for role in ['send', 'receive']]
            workers += [Path(str(marker) + f'.{n}.ack') for n in ['wireless-simulator', 'vehicle-receiver', 'vehicle-publisher']]
            self.assertEqual(len(workers), 19)

            def acknowledge(_):
                for worker in workers:
                    if marker.exists():
                        worker.touch()
                    else:
                        worker.unlink(missing_ok=True)

            with patch.object(workloads, 'owned', return_value=[{'Id': 'one'}]), patch.object(workloads.time, 'sleep', side_effect=acknowledge):
                workloads.pause_run('test', directory, True)
                self.assertTrue(marker.exists())
                self.assertTrue(all(worker.exists() for worker in workers))
                workloads.pause_run('test', directory, False)
                self.assertFalse(marker.exists())
                self.assertFalse(any(worker.exists() for worker in workers))

    def test_pause_timeout_rolls_back_marker(self):
        with tempfile.TemporaryDirectory() as directory:
            with patch.object(workloads, 'owned', return_value=[{'Id': 'one'}]), patch.object(workloads.time, 'monotonic', side_effect=[0, 6]):
                with self.assertRaisesRegex(RuntimeError, 'acknowledge'):
                    workloads.pause_inner('test', Path(directory), True)
            self.assertFalse((Path(directory) / 'test.pause').exists())

    def test_stop_submits_terminate_and_waits_for_actual_removal(self):
        with tempfile.TemporaryDirectory() as directory:
            manifest = Path(directory) / 'test.artifacts.json'
            manifest.write_text(json.dumps([{'name': 'one'}, {'name': 'two'}]))
            with patch.dict(workloads.os.environ, {'PULLPIRI_RECEIVER_DIR': directory}), patch.object(workloads, 'owned', side_effect=[[{'Id': 'one'}], []]), patch.object(workloads.time, 'sleep'), patch.object(workloads.workload_artifacts, 'submit') as submit:
                workloads.stop('test')
                self.assertEqual(submit.call_count, 2)
                self.assertTrue(all(call.args[1] == 'terminate' for call in submit.call_args_list))
            self.assertFalse(manifest.exists())

    def test_missing_manifest_never_falls_back_to_podman_removal(self):
        with tempfile.TemporaryDirectory() as directory:
            with patch.dict(workloads.os.environ, {'PULLPIRI_RECEIVER_DIR': directory}), patch.object(workloads, 'owned', return_value=[{'Id': 'one'}]):
                with self.assertRaisesRegex(RuntimeError, 'refusing direct removal'):
                    workloads.stop('test')

    def test_mutating_podman_commands_are_rejected(self):
        for args in [('pod', 'create'), ('run',), ('rm',), ('kill',)]:
            with self.assertRaisesRegex(RuntimeError, 'read-only'):
                workloads.command(*args)


if __name__ == '__main__':
    unittest.main()