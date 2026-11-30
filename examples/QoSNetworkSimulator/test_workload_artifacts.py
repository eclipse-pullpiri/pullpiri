# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch
import yaml
import io
import urllib.error
import tempfile
import os
import json
import workload_artifacts as artifacts

class ArtifactTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        environment = patch.dict(os.environ, {'PULLPIRI_RECEIVER_DIR': directory.name})
        environment.start()
        self.addCleanup(environment.stop)

    def test_policy_is_bundled_with_native_launch_not_posted_alone(self):
        run = str(uuid.uuid4())
        artifact = artifacts.build(run, Path('/tmp'), 30, 1_000_000, 'HPC', playback_rate=10)[1]
        artifact['qos_policy'] = artifacts.qos_policy_artifact(run, 'HPC')
        docs = list(yaml.safe_load_all(artifacts.render(artifact, 'launch')))
        self.assertEqual([d['kind'] for d in docs], ['Policy', 'Scenario', 'Package', 'Model'])
        self.assertEqual(docs[0]['metadata']['name'], f'qos-{run}')
        self.assertEqual(docs[0]['spec']['procedure']['strategy'], '')
        self.assertEqual([d['kind'] for d in yaml.safe_load_all(artifacts.render(artifact, 'terminate'))],
                         ['Scenario', 'Package', 'Model'])

    def test_http_error_preserves_artifact_validation_detail(self):
        error = urllib.error.HTTPError('http://localhost:47099/api/artifact', 405,
            'Method Not Allowed', {}, io.BytesIO(b'"There is not any scenario in yaml string"'))
        with patch.object(artifacts.urllib.request, 'urlopen', side_effect=error):
            with self.assertRaisesRegex(RuntimeError, 'HTTP 405: There is not any scenario'):
                artifacts.submit_yaml('kind: Policy')
        entry = json.loads((self.directory / 'yaml-submissions.json').read_text())[0]
        self.assertEqual(entry['yaml'], 'kind: Policy')
        self.assertEqual(entry['status'], 'failed')
        self.assertIn('HTTP 405', entry['error'])

    def test_saturated_sources_and_receiver_requirements_with_receive_only_qos(self):
        run = str(uuid.uuid4())
        built = artifacts.build(run, Path('/run/pullpiri/network'), 30, 7_000_000, 'HPC', playback_rate=10)
        self.assertEqual(len(built), 17)
        senders = [a['model'] for a in built if a['model']['metadata']['annotations']['io.pullpiri.role'] == 'send']
        self.assertEqual(len(senders), 8)
        self.assertEqual({(s['metadata']['annotations']['io.pullpiri.branch'], s['metadata']['annotations']['io.pullpiri.stream']) for s in senders},
                         {(b,s) for b in ['original','managed'] for s in ['ad','realtime','ivi','deadline']})
        simulator = built[0]['model']
        self.assertEqual(simulator['metadata']['annotations']['io.pullpiri.external-simulator'], 'true')
        self.assertEqual(simulator['spec']['containers'][0]['command'][-1], '/app/wireless_network_simulator.py')
        for a in built:
            model = a['model']
            annotations=model['metadata']['annotations']
            self.assertEqual(model['spec']['volumes'], [{'name':'telemetry','hostPath':{'path':'/run/pullpiri/network'}}])
            self.assertNotIn('readOnlyRootFilesystem', model['spec']['containers'][0]['securityContext'])
            self.assertNotIn('--receive-policy', model['spec']['containers'][0]['args'])
            self.assertNotIn('io.pullpiri.runtime-pod', annotations)
            needs_qos=annotations['io.pullpiri.branch']=='managed' and annotations['io.pullpiri.role']=='receive'
            self.assertEqual('qos' in model['spec'], needs_qos)
            if needs_qos:
                self.assertIn(model['spec']['qos']['level'], ['Emergency','Realtime','Deadline','BestEffort'])
                self.assertNotIn('minBandwidthMbps',model['spec']['qos'])
                # 승인된 Model에 원본 요구사항을 보존하여 데모가 할당 목표를 계산하지 않게 한다.
                stream=annotations['io.pullpiri.stream']
                self.assertEqual(model['spec']['qos']['targetBandwidthMbps'],{'ad':7,'realtime':15,'ivi':30,'deadline':80}[stream])
                if stream=='deadline':self.assertEqual(model['spec']['qos']['downloadTargetBytes'],500000000)
                self.assertEqual(a['package']['spec']['policy'],f'qos-{run}')
            self.assertNotIn('io.pullpiri.qos', model['metadata']['annotations'])
            role = model['metadata']['annotations']['io.pullpiri.role']
            args = model['spec']['containers'][0]['args']
            if role == 'send':
                self.assertEqual(args[args.index('--demand-mbps')+1], str({'ad':7,'realtime':15,'ivi':30,'deadline':80}[annotations['io.pullpiri.stream']]))
                self.assertNotIn('--demand-after-seconds', args)
                self.assertNotIn('--next-demand-mbps', args)
                self.assertNotIn('io.pullpiri.receive-required-mbps', annotations)
                self.assertNotIn('policy', a['package']['spec'])
            if role == 'receive':
                self.assertEqual(annotations['io.pullpiri.receive-required-mbps'],
                    str({'ad':7,'realtime':15,'ivi':30,'deadline':80}[annotations['io.pullpiri.stream']]))
            if role in ['send', 'receive']:
                self.assertEqual(args[args.index('--total-bytes') + 1], '500000000' if annotations['io.pullpiri.stream']=='deadline' else '0')
            docs = list(yaml.safe_load_all(artifacts.render(a, 'terminate')))
            self.assertEqual([d['kind'] for d in docs], ['Scenario', 'Package', 'Model'])
            self.assertEqual(docs[0]['spec']['action'], 'terminate')
            self.assertEqual(a['scenario']['spec']['action'], 'launch')

    def test_registered_node_and_duration_are_required(self):
        network = artifacts.qos_policy_artifact('test', 'HPC')['spec']['networkQos']
        self.assertEqual(network['budgetMbps'], 100)
        self.assertEqual(network['maxMinimumMbps'], 100)
        with self.assertRaisesRegex(ValueError, 'registered'):
            artifacts.build(str(uuid.uuid4()), Path('/tmp'), 30, 1_000_000, '', playback_rate=10)
        with self.assertRaisesRegex(ValueError, 'duration'):
            artifacts.build(str(uuid.uuid4()), Path('/tmp'), 30, 1_000_000, 'HPC', playback_rate=1)

    def test_submit_checks_native_api_response(self):
        artifact = artifacts.build(str(uuid.uuid4()), Path('/tmp'), 30, 1_000_000, 'HPC', playback_rate=10)[1]
        with patch.object(artifacts.urllib.request, 'urlopen') as request:
            response = request.return_value.__enter__.return_value
            response.status = 200
            response.read.return_value = b'"Ok"'
            artifacts.submit(artifact, 'launch')
            self.assertIn(b'kind: Scenario', request.call_args.args[0].data)
            entry = json.loads((self.directory / 'yaml-submissions.json').read_text())[0]
            self.assertEqual(entry['yaml'].encode(), request.call_args.args[0].data)
            self.assertEqual(entry['name'], artifact['scenario']['metadata']['name'] + '.yaml')
            self.assertEqual(entry['status'], 'accepted')
            response.read.return_value = b'"Failed"'
            with self.assertRaisesRegex(RuntimeError, 'not accepted'):
                artifacts.submit(artifact, 'launch')

if __name__ == '__main__':
    unittest.main()
