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
import simulator_events
import simulator_config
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
# Each QoS Model references its own `networkType: wan` Network that carries its wanQoS; Networks with the same
# `wanIf` describe one WAN link, which the QoS Manager attaches the Models to. Subnet and gateway are not declared.
WAN_LINK = {'wanIf': 'ppq-wan-net'}
# Interface a Model gets when the QoS Manager connects it to the WAN network (after the default network's eth0).
WAN_MODEL_INTERFACE = 'eth1'


def wan_network(name, wan_qos):
    # No declared budget: the QoS Manager uses the observed link capacity of each direction.
    return {'apiVersion': 'v1', 'kind': 'Network', 'metadata': {'name': name},
            'spec': {'networkType': 'wan', **WAN_LINK, 'wanQoS': wan_qos}}


# Upload server address (QoS source namespace) and Original addresses: receiver side per direction.
HOSTS = {('original', 'download'): '10.253.1.2', ('original', 'upload'): '10.253.1.1', ('qos', 'upload'): '10.253.2.1'}


def pullpiri_model(branch, role, direction='download'):
    # Only the in-vehicle QoS endpoint is a Pullpiri Model: the receiver for download, the sender for upload.
    return branch == 'qos' and role == ('send' if direction == 'upload' else 'receive')


def vehicle_side(role, direction):
    # Download: the vehicle receives; upload: the vehicle sends.
    return role == ('send' if direction == 'upload' else 'receive')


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
    settings = simulator_config.validate(config) if config is not None else simulator_config.defaults()
    applications = {a['stream']:a for a in simulator_config.selected(settings)}
    direction = simulator_config.direction(settings)
    base = Path(__file__).resolve().parent
    # Download: the QoS receiver Model starts first so the sender can target its WAN IP.
    roles = [(branch, stream, role) for role in ['receive', 'send'] for branch in ['original', 'qos'] for stream in applications]
    # The receiver starts before the publisher so the publisher is ready only after DDS matching.
    roles = [('wireless', 'radio', 'simulate'), ('vehicle', 'dds', 'vehicle-receive'),
             ('vehicle', 'dds', 'vehicle-publish'), *roles]
    artifacts = []
    for branch, stream, role in roles:
        identifier = stream if external(role) else application_identifier(applications[stream]['name'], stream)
        name = f'ppq-{run[:8]}-{branch}-{identifier}-{role}'
        # The Network resource a QoS Model references is named after its application, apart from the Model.
        network_name = f'my-network-{identifier}-{role}'
        scenario, package, model = [copy.deepcopy(t) for t in templates]
        for artifact in [scenario, package, model]:
            artifact['metadata']['name'] = name
        scenario['spec']['target'] = name
        package['spec']['models'][0].update({'name': name, 'node': node})
        if pullpiri_model(branch, role, direction):
            level = applications[stream]['qosLevel']
            # WAN QoS: traffic is classified by the Model WAN IP, so no port is declared.
            package['spec']['models'][0]['resources'] = {'volume': None, 'network': network_name}
            # The product decides allocation; the Model declares its source limit and transfer goal.
            flow = {'targetBandwidthMbps': applications[stream]['requiredMbps']}
            if applications[stream]['downloadMB'] > 0:
                flow['uploadTargetBytes' if direction == 'upload' else 'downloadTargetBytes'] = applications[stream]['downloadMB'] * 1_000_000
            # Only an explicit minBandwidthMbps is a reservation.
            if 'minBandwidthMbps' in applications[stream]:
                flow['minBandwidthMbps'] = applications[stream]['minBandwidthMbps']
            wan_qos = {'level': level, 'uplink': flow} if direction == 'upload' else {'level': level, **flow}
        namespace = EXTERNAL_ROLES[role][0] if external(role) else 'ppq-' + branch + ('' if vehicle_side(role, direction) else '-source')
        model['metadata']['annotations'].update({
            'io.pullpiri.annotations.package-name': name,
            'io.pullpiri.network-lab': 'true', 'io.pullpiri.run': run,
            'io.pullpiri.branch': branch, 'io.pullpiri.stream': stream, 'io.pullpiri.role': role,
            'io.pullpiri.direction': direction})
        if not pullpiri_model(branch, role, direction):
            model['metadata']['annotations']['io.pullpiri.network-namespace'] = namespace
        if not external(role):
            model['metadata']['annotations']['io.pullpiri.application-name'] = applications[stream]['name']
        script = base / ('wireless_network_simulator.py' if role == 'simulate' else 'traffic_gen.py')
        worker = model['spec']['containers'][0]
        worker['command'] = ['/usr/bin/python3', '/app/' + script.name]
        worker['image'] = os.environ.get('PULLPIRI_WORKER_IMAGE', 'localhost/pullpiri-qos-worker:v1')
        worker['volumeMounts'] = [{'name': 'telemetry', 'mountPath': '/telemetry'}]
        model['spec']['volumes'] = [{'name': 'telemetry', 'hostPath': {'path': str(directory)}}]
        # Run ends on vehicle arrival; keep workers alive for the slowest possible drive.
        limit = max(seconds, simulator_config.max_duration(settings, playback_rate)) if config is not None else seconds
        common = ['--run-id', run, '--seconds', str(limit + 30),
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
                    '--playback-rate', str(playback_rate), '--seconds', str(limit + 30),
                    '--start-gate', '/telemetry/' + run + '.start-gate', '--pause-file', pause, '--counter-file', counter]
        else:
            # Service traffic remains active throughout the drive, not a MAP goal.
            target = applications[stream]['downloadMB'] * 1000000
            # QoS receivers listen on every address (WAN IP assigned at attach); QoS senders get it at launch.
            host = HOSTS.get((branch, direction)) or ('0.0.0.0' if role == 'receive' else 'PENDING_WAN_IP')
            if role == 'receive' and (branch, direction) == ('qos', 'upload'):
                host = '0.0.0.0'
            worker['args'] = [role, *common, '--host', host,
                '--port', str(simulator_config.PORTS[stream]), '--worker-id', f'{branch}-{stream}-{role}',
                '--total-bytes', str(target), '--protocol', applications[stream].get('protocol', 'TCP').lower(),
                '--udp-adapt', 'on' if applications[stream].get('udpAdapt', True) else 'off',
                '--congestion-control', applications[stream].get('congestionControl', wireless['congestion_control']),
                '--counter-file', f'/telemetry/{branch}-{stream}' + ('-source' if role == 'send' else '') + '.json']
            # Offered source load matches each application's RX requirement.
            if role == 'send':
                worker['args'] += ['--demand-mbps', str(applications[stream]['requiredMbps'])]
            if pullpiri_model(branch, role, direction) and role == 'send':
                # Connect only after the QoS Manager attached the WAN interface and moved the default route to it.
                worker['args'] += ['--wait-route-dev', WAN_MODEL_INTERFACE]
            if role == 'receive':
                model['metadata']['annotations']['io.pullpiri.receive-required-mbps'] = str(applications[stream]['requiredMbps'])
        artifact = {'scenario': scenario, 'package': package, 'model': model}
        if pullpiri_model(branch, role, direction):
            artifact['network'] = wan_network(network_name, wan_qos)
        artifacts.append(artifact)
    return artifacts


def render(artifact, action):
    scenario = copy.deepcopy(artifact['scenario'])
    scenario['spec']['action'] = action
    documents = [scenario, *([artifact['network']] if 'network' in artifact else []), artifact['package'], artifact['model']]
    return yaml.safe_dump_all(documents, sort_keys=False)


def direct(artifact):
    annotations = artifact['model']['metadata']['annotations']
    return not pullpiri_model(annotations['io.pullpiri.branch'], annotations['io.pullpiri.role'],
        annotations.get('io.pullpiri.direction', 'download'))


def submit(artifact, action):
    if direct(artifact):
        return external_simulator.submit(artifact, action)
    annotations = artifact['model']['metadata']['annotations']
    data = {'action': action, 'run_id': annotations['io.pullpiri.run'],
        'role': annotations['io.pullpiri.role'], 'branch': annotations['io.pullpiri.branch'],
        'stream': annotations['io.pullpiri.stream'], 'target_node': artifact['package']['spec']['models'][0]['node'],
        'resource_kind': 'Pod' if annotations.get('io.pullpiri.runtime-pod') == 'true' else 'Model'}
    return simulator_events.call('SimulatorControl', 'ArtifactAPI', 'ArtifactPost', data,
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
