# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
import json
import os
from pathlib import Path
import tempfile
import unittest
import uuid
from unittest.mock import patch
import network_workloads as workloads
import workload_artifacts
import simulator_config
from worker_control import Clock


class StartupTests(unittest.TestCase):
    def test_each_native_request_is_ready_before_next_and_gate_preserves_zero_progress(self):
        self.check_selected_start(False)

    def test_deadline_only_start_does_not_wait_for_unselected_workers(self):
        self.check_selected_start(True)

    def check_selected_start(self, deadline_only):
        with tempfile.TemporaryDirectory() as temporary:
            directory, run = Path(temporary), str(uuid.uuid4())
            config=simulator_config.defaults()
            if deadline_only:
                for app in config['applications']:app['enabled']=app['stream']=='deadline'
            count=7 if deadline_only else 19
            sources=2 if deadline_only else 8
            built = workload_artifacts.build(run, directory, 30, 1_000_000, 'HPC', playback_rate=10,config=config)
            launched, order, delays = [], [], []
            def submit(artifact, action):
                self.assertEqual(action, 'launch')
                annotations = artifact['model']['metadata']['annotations']
                role, branch, stream = (annotations['io.pullpiri.' + key] for key in ['role', 'branch', 'stream'])
                docs = list(workload_artifacts.yaml.safe_load_all(workload_artifacts.render(artifact, action)))
                if branch == 'original':
                    self.assertNotIn('qos_policy', artifact)
                    self.assertNotIn('Policy', [d['kind'] for d in docs])
                    self.assertNotIn('policy', artifact['package']['spec'])
                    self.assertNotIn('wanQoS', artifact['package']['spec']['models'][0])
                self.assertNotIn('qos', artifact['model']['spec'])
                pullpiri = workload_artifacts.pullpiri_model(branch, role)
                self.assertEqual([d['kind'] for d in docs], ['Scenario', 'Network', 'Package', 'Model'] if pullpiri else ['Scenario', 'Package', 'Model'])
                if branch == 'qos' and role == 'send':
                    self.assertNotIn('PENDING_WAN_IP', artifact['model']['spec']['containers'][0]['args'])
                self.assertNotIn('policy', artifact['package']['spec'])
                self.assertNotIn('qos_policy', artifact)
                self.assertTrue((directory / (run + '.start-gate')).exists())
                launched.append(artifact);order.append(('submit', len(launched)))
                value = {'run_id': run, 'ready': True, 'connected': role == 'send',
                    'startup_blocked': True, 'received_bytes': 0, 'sent_bytes': 0, 'elapsed_seconds': 0, 'error': None}
                path = directory / ('wireless.json' if role == 'simulate' else f'{branch}-{stream}' + ('-source' if role == 'send' else '') + '.json')
                if role == 'simulate':
                    value['configured_mbps'] = 100
                if workload_artifacts.external(role):
                    path = directory / workload_artifacts.EXTERNAL_ROLES[role][2]
                path.write_text(json.dumps(value))
                if role == 'send':
                    receiver = directory / f'{branch}-{stream}.json'
                    data = json.loads(receiver.read_text());data['connected'] = True
                    receiver.write_text(json.dumps(data))
            def owned(_):
                return [{'Labels': {'io.pullpiri.annotations.model': a['model']['metadata']['name']}, 'State': 'running'} for a in launched]
            def status(_):
                return {'pods': [{}] * len(launched), 'runtimePodCount': sum(workload_artifacts.direct(a) for a in launched), 'tcpSourceCount': sources}
            def ready(data):
                order.append(('ready', data['step']))
            def before():
                self.assertEqual(len(launched), count)
                self.assertTrue((directory / (run + '.start-gate')).exists())
                order.append(('activate', count))
            with patch.object(workloads, 'owned', side_effect=owned), patch.object(workloads, 'status', side_effect=status), \
                 patch.object(workloads.workload_artifacts, 'submit', side_effect=submit), \
                 patch.object(workloads.workload_artifacts, 'submit_yaml'), \
                 patch.object(workloads.time, 'sleep', side_effect=lambda amount: delays.append(amount)), \
                 patch.object(workloads, 'wan_ip', return_value='10.200.0.9'), \
                 patch.object(workloads.simulator_events, 'emit'), patch.dict(os.environ, {'PULLPIRI_WORKLOAD_NODE': 'HPC'}):
                result = workloads.start(run, directory, 30, 1_000_000, playback_rate=10, before_release=before, on_ready=ready,config=config)
            self.assertEqual(order[:-1], [(kind, index) for index in range(1, count+1) for kind in ['submit', 'ready']])
            self.assertEqual(delays, [1] * (count-1))
            self.assertFalse((directory / (run + '.start-gate')).exists())
            self.assertEqual(len(result['pre_release_counters']), count-3)
            self.assertEqual([step['role'] for step in result['steps']], ['simulate', 'vehicle-receive', 'vehicle-publish'] + ['receive'] * sources + ['send'] * sources)

    def test_failed_readiness_cleans_only_owned_run_and_does_not_release(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory, run = Path(temporary), str(uuid.uuid4())
            with patch.object(workloads, 'owned', return_value=[]), patch.object(workloads.workload_artifacts, 'submit'), \
                 patch.object(workloads.workload_artifacts, 'submit_yaml'), \
                 patch.object(workloads, 'wait_worker_ready', side_effect=RuntimeError('explicit ready failure')), \
                 patch.object(workloads, 'stop') as stop, patch.object(workloads.simulator_events, 'emit'), \
                 patch.dict(os.environ, {'PULLPIRI_WORKLOAD_NODE': 'HPC'}):
                with self.assertRaisesRegex(RuntimeError, 'explicit ready failure'):
                    workloads.start(run, directory, 30, 1_000_000, playback_rate=10)
                stop.assert_called_once_with(run)

    def test_startup_gate_and_pause_have_separate_clock_and_ack_semantics(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary);gate = directory / 'gate';gate.touch()
            with patch('worker_control.time.monotonic', side_effect=[0, 10, 11, 15, 16]):
                clock = Clock(directory / 'pause', 'worker', gate)
                self.assertTrue(clock.update());self.assertEqual(clock.elapsed, 0);self.assertFalse(clock.ack.exists())
                gate.unlink();self.assertFalse(clock.update());self.assertEqual(clock.elapsed, 1)
                (directory / 'pause').touch();self.assertTrue(clock.update());self.assertTrue(clock.ack.exists())
                (directory / 'pause').unlink();self.assertFalse(clock.update());self.assertEqual(clock.elapsed, 2)


if __name__ == '__main__':
    unittest.main()
