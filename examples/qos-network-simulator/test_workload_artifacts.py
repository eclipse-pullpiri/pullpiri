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
import workload_artifacts
import workload_artifacts as artifacts
import simulator_config

class ArtifactTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        environment = patch.dict(os.environ, {'PULLPIRI_RECEIVER_DIR': directory.name})
        environment.start()
        self.addCleanup(environment.stop)

    def test_qos_launch_has_no_policy_document_or_reference(self):
        run = str(uuid.uuid4())
        artifact = artifacts.build(run, Path('/tmp'), 30, 1_000_000, 'HPC', playback_rate=10)[3]
        docs = list(yaml.safe_load_all(artifacts.render(artifact, 'launch')))
        self.assertEqual([d['kind'] for d in docs], ['Scenario', 'Package', 'Model'])
        self.assertNotIn('policy', docs[1]['spec'])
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
        self.assertEqual(len(built), 19)
        senders = [a['model'] for a in built if a['model']['metadata']['annotations']['io.pullpiri.role'] == 'send']
        self.assertEqual(len(senders), 8)
        self.assertEqual({(s['metadata']['annotations']['io.pullpiri.branch'], s['metadata']['annotations']['io.pullpiri.stream']) for s in senders},
                         {(b,s) for b in ['original','qos'] for s in ['ad','realtime','ivi','deadline']})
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
            needs_qos=annotations['io.pullpiri.branch']=='qos' and annotations['io.pullpiri.role']=='receive'
            entry=a['package']['spec']['models'][0]
            self.assertNotIn('qos', model['spec'])
            self.assertNotIn('wanQoS', entry, 'wanQoS is declared on the Network document')
            self.assertEqual('network' in a, needs_qos)
            if needs_qos:
                qos=a['network']['spec']['wanQoS']
                self.assertIn(qos['level'], ['Emergency','Realtime','Deadline','BestEffort'])
                self.assertNotIn('minBandwidthMbps',qos)
                # 승인된 Model에 원본 요구사항을 보존하여 Simulator가 할당 목표를 계산하지 않게 한다.
                stream=annotations['io.pullpiri.stream']
                self.assertEqual(qos['targetBandwidthMbps'],{'ad':7,'realtime':15,'ivi':30,'deadline':80}[stream])
                if stream=='deadline':self.assertEqual(qos['downloadTargetBytes'],500000000)
                self.assertNotIn('policy', a['package']['spec'])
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
            self.assertEqual([d['kind'] for d in docs], ['Scenario', 'Network', 'Package', 'Model'] if needs_qos else ['Scenario', 'Package', 'Model'])
            if needs_qos:
                self.assertEqual(docs[1]['spec']['networkType'], 'wan')
                self.assertEqual(entry['resources']['network'], docs[1]['metadata']['name'])
                self.assertRegex(entry['resources']['network'], r'^my-network-.+-receive$')
                self.assertNotEqual(entry['resources']['network'], entry['name'], 'the Network is not named after the Model')
                self.assertEqual(docs[1]['spec']['wanIf'], 'ppq-wan-net')
                self.assertNotIn('subnet', docs[1]['spec'])
                self.assertNotIn('gateway', docs[1]['spec'])
                self.assertNotIn('destinationPort', docs[1]['spec']['wanQoS'])
                self.assertNotIn('io.pullpiri.network-namespace', annotations)
            else:
                self.assertTrue(artifacts.direct(a))
            self.assertEqual(docs[0]['spec']['action'], 'terminate')
            self.assertEqual(a['scenario']['spec']['action'], 'launch')

    def test_vehicle_dds_pods_use_dedicated_path_and_web_config(self):
        config = artifacts.simulator_config.defaults(); config.update(speedMinKmh=80, speedMaxKmh=100, speedStepKmh=2, borderKm=5)
        built = artifacts.build(str(uuid.uuid4()), Path('/tmp'), 200, 1_000_000, 'HPC', config=config)
        roles = [a['model']['metadata']['annotations']['io.pullpiri.role'] for a in built[:3]]
        self.assertEqual(roles, ['simulate', 'vehicle-receive', 'vehicle-publish'])
        receiver, publisher = (built[i]['model'] for i in (1, 2))
        self.assertEqual(receiver['metadata']['annotations']['io.pullpiri.network-namespace'], 'ppq-vehicle-rx')
        self.assertEqual(publisher['metadata']['annotations']['io.pullpiri.network-namespace'], 'ppq-vehicle-tx')
        self.assertNotIn('qos', publisher['spec']); self.assertNotIn('qos', receiver['spec'])
        args = publisher['spec']['containers'][0]['args']
        self.assertEqual([args[args.index(k)+1] for k in ('--min-speed-kmh','--max-speed-kmh','--speed-step-kmh','--border-km')], ['80', '100', '2', '5'])
        self.assertNotIn('NET_ADMIN', publisher['spec']['containers'][0]['securityContext']['capabilities'].get('add', []))

    def test_registered_node_and_duration_are_required(self):
        with self.assertRaisesRegex(ValueError, 'registered'):
            artifacts.build(str(uuid.uuid4()), Path('/tmp'), 30, 1_000_000, '', playback_rate=10)
        with self.assertRaisesRegex(ValueError, 'duration'):
            artifacts.build(str(uuid.uuid4()), Path('/tmp'), 30, 1_000_000, 'HPC', playback_rate=1)

    def test_submit_checks_native_api_response(self):
        artifact = next(a for a in artifacts.build(str(uuid.uuid4()), Path('/tmp'), 30, 1_000_000, 'HPC', playback_rate=10) if not artifacts.direct(a))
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


class UploadDirectionTest(unittest.TestCase):
    def build(self, direction):
        config = simulator_config.defaults()
        config['direction'] = direction
        if direction == 'upload':
            for app in config['applications']:
                app['name'] = simulator_config.NAMES['upload'][app['stream']]
        return workload_artifacts.build('12345678-1234-1234-1234-123456789abc', Path('/tmp'), 300, 1_000_000, 'HPC', config=config)

    def test_default_direction_and_validation(self):
        self.assertEqual(simulator_config.defaults()['direction'], 'download')
        legacy = simulator_config.defaults(); legacy.pop('direction')
        self.assertEqual(simulator_config.validate(legacy)['direction'], 'download')
        bad = simulator_config.defaults(); bad['direction'] = 'both'
        with self.assertRaises(ValueError):
            simulator_config.validate(bad)

    def test_upload_makes_vehicle_sender_the_pullpiri_model(self):
        models = [a for a in self.build('upload') if 'network' in a]
        self.assertEqual(len(models), 4)
        for artifact in models:
            annotations = artifact['model']['metadata']['annotations']
            self.assertEqual((annotations['io.pullpiri.branch'], annotations['io.pullpiri.role']), ('qos', 'send'))
            qos = artifact['network']['spec']['wanQoS']
            self.assertIn('uplink', qos)
            args = artifact['model']['spec']['containers'][0]['args']
            self.assertEqual(args[args.index('--host') + 1], '10.253.2.1')
            self.assertIn('--wait-route-dev', args)
            self.assertEqual(args[args.index('--wait-route-dev') + 1], 'eth1')
        deadline = next(a for a in models if a['model']['metadata']['annotations']['io.pullpiri.stream'] == 'deadline')
        self.assertEqual(deadline['network']['spec']['wanQoS']['uplink']['uploadTargetBytes'], 500_000_000)
        # The WAN Network declares no budget; capacity is observed.
        self.assertNotIn('uplinkMbps', models[0]['network']['spec'])
        self.assertIn('ADDataUpload', [a['model']['metadata']['annotations']['io.pullpiri.application-name'] for a in models])

    def test_download_keeps_receiver_models(self):
        models = [a for a in self.build('download') if 'network' in a]
        self.assertEqual({a['model']['metadata']['annotations']['io.pullpiri.role'] for a in models}, {'receive'})
        self.assertNotIn('uplink', models[0]['network']['spec']['wanQoS'])
        self.assertNotIn('budgetMbps', models[0]['network']['spec'])


if __name__ == '__main__':
    unittest.main()
