# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""External manager renders generic native artifacts; product QoS does not."""
import copy
import json
import os
import re
import unicodedata
from pathlib import Path
import socket
import time
import urllib.request
import urllib.parse
import urllib.error
import yaml
import qos_policy
import demo_events
import demo_config
import yaml_history
import external_simulator


# External Pods created by the Web, not Pullpiri Models: role -> (network namespace, ack worker id, counter file).
EXTERNAL_ROLES = {
    'simulate': ('ppq-wireless', 'wireless-simulator', 'wireless.json'),
    # Vehicle DDS uses a dedicated path, separate from the wireless/QoS lab network.
    'vehicle-receive': ('ppq-vehicle-rx', 'vehicle-receiver', 'vehicle-receiver.json'),
    'vehicle-publish': ('ppq-vehicle-tx', 'vehicle-publisher', 'vehicle-publisher.json'),
}
VEHICLE_DOMAIN_ID = 100


def external(role):
    return role in EXTERNAL_ROLES


def application_identifier(name, stream):
    """Safe resource identifier; retain stream to avoid normalized-name collisions."""
    normalized = unicodedata.normalize('NFKD', name).encode('ascii', 'ignore').decode().lower()
    slug = re.sub(r'[^a-z0-9]+', '-', normalized).strip('-')[:24].rstrip('-')
    return f'{slug}-{stream}' if slug else stream


def build(run, directory, seconds, total, node, capacity=100, playback_rate=1, config=None):
    if not node.strip():
        raise ValueError('PULLPIRI_WORKLOAD_NODE must name a registered node')
    if type(total) is not int or not 1_000_000 <= total <= 1_000_000_000_000 or total % 1_000_000:
        raise ValueError('Actual MAP size must be 1..1000000 integer decimal MB')
    if playback_rate not in [1, 5, 10] or (config is None and seconds != 300 // playback_rate) or not 1<=seconds<=630 or not 1 <= capacity <= 100:
        raise ValueError('Invalid real playback duration or wireless capacity')
    templates = qos_policy.load()
    wireless = qos_policy.wireless()
    settings = demo_config.validate(config) if config is not None else demo_config.defaults()
    applications = {a['stream']:a for a in demo_config.selected(settings)}
    base = Path(__file__).resolve().parent
    roles = [(branch, stream, role) for role in ['receive', 'send'] for branch in ['original', 'managed'] for stream in applications]
    # The receiver starts before the publisher so the publisher is ready only after DDS matching.
    roles = [('wireless', 'radio', 'simulate'), ('vehicle', 'dds', 'vehicle-receive'),
             ('vehicle', 'dds', 'vehicle-publish'), *roles]
    artifacts = []
    for branch, stream, role in roles:
        identifier = stream if external(role) else application_identifier(applications[stream]['name'], stream)
        name = f'ppq-{run[:8]}-{branch}-{identifier}-{role}'
        scenario, package, model = [copy.deepcopy(t) for t in templates]
        for artifact in [scenario, package, model]:
            artifact['metadata']['name'] = name
        scenario['spec']['target'] = name
        package['spec']['models'][0].update({'name': name, 'node': node})
        if branch == 'managed' and role == 'receive':
            level = applications[stream]['qosLevel']
            port = demo_config.PORTS[stream]
            model['spec']['qos'] = {'level':level,'destinationPort':port}
            # 배분 판단은 제품이 맡고 Source 상한과 다운로드 목표는 승인할 Model에 선언한다.
            model['spec']['qos']['targetBandwidthMbps'] = applications[stream]['requiredMbps']
            if applications[stream]['downloadMB'] > 0:
                model['spec']['qos']['downloadTargetBytes'] = applications[stream]['downloadMB'] * 1_000_000
            if 'minBandwidthMbps' in applications[stream]:
                model['spec']['qos']['minBandwidthMbps'] = applications[stream]['minBandwidthMbps']
            # 공급 상한은 최소 예약이 아니므로 명시된 minBandwidthMbps만 예약으로 전달한다.
        namespace = EXTERNAL_ROLES[role][0] if external(role) else 'ppq-' + branch + ('-source' if role == 'send' else '')
        model['metadata']['annotations'].update({
            'io.pullpiri.annotations.package-name': name,
            'io.pullpiri.network-lab': 'true', 'io.pullpiri.run': run,
            'io.pullpiri.branch': branch, 'io.pullpiri.stream': stream,
            'io.pullpiri.role': role, 'io.pullpiri.network-namespace': namespace})
        if not external(role):
            model['metadata']['annotations']['io.pullpiri.application-name'] = applications[stream]['name']
        script = base / ('wireless_network_simulator.py' if role == 'simulate' else 'tcp_stream.py')
        worker = model['spec']['containers'][0]
        worker['command'] = ['/usr/bin/python3', '/app/' + script.name]
        worker['image'] = os.environ.get('PULLPIRI_WORKER_IMAGE', 'localhost/pullpiri-qos-worker:v1')
        worker['volumeMounts'] = [{'name': 'telemetry', 'mountPath': '/telemetry'}]
        model['spec']['volumes'] = [{'name': 'telemetry', 'hostPath': {'path': str(directory)}}]
        common = ['--run-id', run, '--seconds', str(seconds + 30),
                  '--start-gate', '/telemetry/' + run + '.start-gate',
                  '--pause-file', '/telemetry/' + run + '.pause']
        if role == 'simulate':
            model['metadata']['annotations']['io.pullpiri.external-simulator'] = 'true'
            model['metadata']['labels']['component'] = 'WirelessNetworkSimulator'
            worker['securityContext']['capabilities']['add'] = ['NET_ADMIN']
            worker['args'] = [*common, '--capacity', str(capacity), '--playback-rate', str(playback_rate),
                '--config', '/telemetry/' + run + '.wireless-config.json', '--counter-file', '/telemetry/wireless.json']
        elif role in ['vehicle-receive', 'vehicle-publish']:
            # Web CONFIG speed/border distance drive the virtual vehicle; DDS carries speed and real ETA.
            model['metadata']['annotations']['io.pullpiri.external-simulator'] = 'true'
            model['metadata']['labels']['component'] = 'VehicleDdsSimulator'
            worker['image'] = os.environ.get('PULLPIRI_VEHICLE_IMAGE', 'localhost/pullpiri-qos-vehicle-dds:v1')
            counter = '/telemetry/' + EXTERNAL_ROLES[role][2]
            pause = '/telemetry/' + run + '.pause'
            if role == 'vehicle-receive':
                worker['command'] = ['/app/qos-vehicle-bridge']
                # Terminated with the run; must outlive any pause, so no drive-time limit.
                worker['args'] = ['--run-id', run, '--domain-id', str(VEHICLE_DOMAIN_ID), '--seconds', '86400',
                    '--pause-file', pause, '--counter-file', counter]
            else:
                worker['command'] = ['/app/dds-vehicle-sim']
                worker['args'] = ['--run-id', run, '--domain-id', str(VEHICLE_DOMAIN_ID),
                    '--min-speed-kmh', str(settings['speedMinKmh']), '--max-speed-kmh', str(settings['speedMaxKmh']),
                    '--speed-step-kmh', str(settings['speedStepKmh']), '--border-km', str(settings['borderKm']),
                    '--playback-rate', str(playback_rate), '--seconds', str(seconds + 30),
                    '--start-gate', '/telemetry/' + run + '.start-gate', '--pause-file', pause, '--counter-file', counter]
        else:
            # Service traffic remains active throughout the drive, not a MAP goal.
            target = applications[stream]['downloadMB'] * 1000000
            number = 1 if branch == 'original' else 2
            worker['args'] = [role, *common, '--host', f'10.253.{number}.2',
                '--port', str(demo_config.PORTS[stream]), '--worker-id', f'{branch}-{stream}-{role}',
                '--total-bytes', str(target), '--congestion-control', wireless['congestion_control'],
                '--counter-file', f'/telemetry/{branch}-{stream}' + ('-source' if role == 'send' else '') + '.json']
            # Offered source load matches each application's RX requirement.
            if role == 'send':
                worker['args'] += ['--demand-mbps', str(applications[stream]['requiredMbps'])]
            if role == 'receive':
                model['metadata']['annotations']['io.pullpiri.receive-required-mbps'] = str(applications[stream]['requiredMbps'])
        artifacts.append({'scenario': scenario, 'package': package, 'model': model})
    return artifacts


def render(artifact, action):
    scenario = copy.deepcopy(artifact['scenario'])
    scenario['spec']['action'] = action
    documents = [scenario, artifact['package'], artifact['model']]
    return yaml.safe_dump_all(documents, sort_keys=False)


def submit(artifact, action):
    if external(artifact['model']['metadata']['annotations']['io.pullpiri.role']):
        return external_simulator.submit(artifact, action)
    annotations = artifact['model']['metadata']['annotations']
    data = {'action': action, 'run_id': annotations['io.pullpiri.run'],
        'role': annotations['io.pullpiri.role'], 'branch': annotations['io.pullpiri.branch'],
        'stream': annotations['io.pullpiri.stream'], 'target_node': artifact['package']['spec']['models'][0]['node'],
        'resource_kind': 'Pod' if annotations.get('io.pullpiri.runtime-pod') == 'true' else 'Model'}
    return demo_events.call('DemoControl', 'ArtifactAPI', 'ArtifactPost', data,
        lambda: submit_inner(artifact, action), lambda _: {'http_status': 200, 'accepted': True, 'ready': False})


def submit_inner(artifact, action):
    submit_yaml(render(artifact, action))


def wait_api(timeout=90):
    """Do not create any workers until the product REST listener is available."""
    settings = Path('/etc/pullpiri/settings.yaml')
    host = yaml.safe_load(settings.read_text())['host']['ip'] if settings.exists() else '127.0.0.1'
    if host == '0.0.0.0': host = '127.0.0.1'
    uri = urllib.parse.urlparse(os.environ.get('PULLPIRI_ARTIFACT_ENDPOINT', f'http://{host}:47099/api/artifact'))
    if uri.scheme != 'http' or uri.hostname not in ('127.0.0.1', 'localhost', '::1', host) or uri.path != '/api/artifact':
        raise ValueError('Artifact API must be local to this deployment')
    end=time.monotonic()+timeout
    while True:
        try:
            with socket.create_connection((uri.hostname, uri.port or 80),timeout=2): return
        except OSError:
            if time.monotonic()>=end: raise RuntimeError('Artifact API listener did not become ready')
            time.sleep(.5)


def submit_yaml(text):
    settings = Path('/etc/pullpiri/settings.yaml')
    host = yaml.safe_load(settings.read_text())['host']['ip'] if settings.exists() else '127.0.0.1'
    if host == '0.0.0.0':
        host = '127.0.0.1'
    endpoint = os.environ.get('PULLPIRI_ARTIFACT_ENDPOINT', f'http://{host}:47099/api/artifact')
    uri = urllib.parse.urlparse(endpoint)
    if uri.scheme != 'http' or uri.hostname not in ('127.0.0.1', 'localhost', '::1', host) or uri.path != '/api/artifact':
        raise ValueError('Artifact API must be local to this deployment')
    request = urllib.request.Request(endpoint, data=text.encode(),
        headers={'Content-Type': 'text/plain'}, method='POST')
    receipt = yaml_history.record(text)
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            if response.status != 200 or json.loads(response.read()) != 'Ok':
                raise RuntimeError('Native artifact request was not accepted')
        yaml_history.finish(receipt)
    except urllib.error.HTTPError as error:
        # Pullpiri currently maps artifact validation errors to HTTP 405 as well.
        # Preserve the actual server error rather than suggesting a routing error.
        raw = error.read(8192).decode('utf-8', errors='replace')
        try:
            detail = json.loads(raw)
        except ValueError:
            detail = raw
        message = f'Artifact API HTTP {error.code}: {detail or error.reason}'
        yaml_history.finish(receipt, message)
        raise RuntimeError(message) from error
    except Exception as error:
        yaml_history.finish(receipt, str(error))
        raise
