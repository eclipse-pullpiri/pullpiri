# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0

"""External lifecycle of selected TCP Model pairs and one external radio Pod.

Waits for receiver readiness, observes owned Models/statistics, and coordinates
cooperative pause acknowledgements. Only the external Simulator is managed with Podman; Models use the artifact API.

Errors:
    Rejects unauthorized use, invalid run parameters, missing ownership manifests,
    native lifecycle failures, and readiness or pause acknowledgement timeouts.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
import workload_artifacts
import qos_policy
import demo_config
import demo_events
from worker_control import write_json

LABEL = 'io.pullpiri.network-lab=true'
BASE = Path(__file__).resolve().parent


def command(*args):
    if not (args and args[0] in ('ps', 'stats')):
        raise RuntimeError('Workload helper permits only read-only Podman observation')
    result = subprocess.run(['podman', *map(str, args)], capture_output=True, text=True, timeout=30)
    if result.returncode:
        raise RuntimeError(result.stderr.strip())
    return result.stdout


def owned(run):
    return json.loads(command('ps', '--all', '--filter', 'label=' + LABEL,
                              '--filter', 'label=io.pullpiri.run=' + run, '--pod', '--format', 'json') or '[]')


def stop(run):
    return demo_events.call('DemoControl', 'RuntimeWorkers', 'TerminateWorkers', {'run_id': run},
                           lambda: stop_inner(run), lambda _: {'removed': True})


def stop_inner(run):
    manifest = Path(os.environ.get('PULLPIRI_RECEIVER_DIR', '/run/pullpiri/network')) / (run + '.artifacts.json')
    if not manifest.exists():
        if owned(run):
            raise RuntimeError('Owned containers exist without an artifact manifest; refusing direct removal')
        return
    artifacts = json.loads(manifest.read_text())
    # Termination uses the same Scenario/Package/Model pipeline, never Podman rm.
    with ThreadPoolExecutor(max_workers=5) as pool:
        list(pool.map(lambda artifact: workload_artifacts.submit(artifact, 'terminate'), artifacts))
    deadline = time.monotonic() + 30
    while owned(run):
        if time.monotonic() >= deadline:
            raise RuntimeError('Pullpiri termination did not remove all owned containers')
        time.sleep(.2)
    manifest.unlink()
    marker = manifest.parent / (run + '.pause')
    marker.unlink(missing_ok=True)
    for path in acknowledgement_paths(marker):
        path.unlink(missing_ok=True)
    (manifest.parent / (run + '.wireless-config.json')).unlink(missing_ok=True)
    (manifest.parent / (run + '.start-gate')).unlink(missing_ok=True)
    (manifest.parent / (run + '.receive-policy.json')).unlink(missing_ok=True)
    for name in ['vehicle-receiver.json', 'vehicle-publisher.json']:
        path = manifest.parent / name
        if path.exists() and json.loads(path.read_text()).get('run_id') == run:
            path.unlink()


def status(run):
    groups = {}
    for container in owned(run):
        labels = container.get('Labels') or {}
        model = labels.get('io.pullpiri.annotations.model')
        if not model:
            raise RuntimeError('Container missing Pullpiri Model tracking annotation')
        group = groups.setdefault(model, {'id': model, 'name': model, 'status': 'Running',
            'branch': labels.get('io.pullpiri.branch'), 'stream': labels.get('io.pullpiri.stream'),
            'role': labels.get('io.pullpiri.role'),
            'resourceKind': 'Pod' if container.get('Pod') else 'Model',
            'runtimePodId': container.get('Pod'), 'containers': []})
        if str(container.get('State', '')).lower() != 'running':
            group['status'] = 'Stopped'
        group['containers'].append(container)
    pods = list(groups.values())
    stats, error = [], None
    # Explicit worker selection avoids infra-only or unrelated container statistics.
    workers = json.loads(command('ps', '--filter', 'label=' + LABEL,
                                 '--filter', 'label=io.pullpiri.run=' + run, '--format', 'json') or '[]')
    ids = [c.get('Id') or c.get('ID') for c in workers]
    if ids:
        try:
            stats = json.loads(command('stats', '--no-stream', '--format', 'json', *ids))
        except Exception as exc:
            error = str(exc)
    return {'enabled': True, 'source': 'pullpiri-artifact-nodeagent', 'resourceKind': 'Mixed',
            'runtimePodCount': sum(p['resourceKind'] == 'Pod' for p in pods),
            'modelCount': sum(p['resourceKind'] == 'Model' for p in pods),
            'workload': 'selected-model-tcp-pairs-and-external-wireless',
            'tcpSourceCount': sum(p['role'] == 'send' for p in pods),
            'runId': run, 'pods': pods, 'stats': stats, 'statsError': error,
            'statsAt': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()), 'error': None}


def acknowledgement_paths(marker):
    workers = [Path(str(marker) + f'.{branch}-{stream}-{role}.ack')
               for branch in ['original', 'managed'] for stream in demo_config.STREAMS for role in ['send', 'receive']]
    workers.append(Path(str(marker) + '.wireless-simulator.ack'))
    workers += [Path(str(marker) + f'.{name}.ack') for name in ['vehicle-receiver', 'vehicle-publisher']]
    return workers


def worker_id(annotations):
    role = annotations['io.pullpiri.role']
    if workload_artifacts.external(role):
        return workload_artifacts.EXTERNAL_ROLES[role][1]
    return '-'.join(annotations['io.pullpiri.' + k] for k in ['branch', 'stream', 'role'])


def pause_run(run, directory, paused):
    return demo_events.call('DemoControl', 'RuntimeWorkers', 'PauseWorkers',
        {'run_id': run, 'paused': paused}, lambda: pause_inner(run, directory, paused),
          lambda _: {'acknowledged': True, 'worker_count': len(json.loads((directory/(run+'.artifacts.json')).read_text())) if (directory/(run+'.artifacts.json')).exists() else len(acknowledgement_paths(directory/(run+'.pause')))})


def pause_inner(run, directory, paused):
    marker = directory / (run + '.pause')
    workers = acknowledgement_paths(marker)
    manifest = directory / (run + '.artifacts.json')
    if manifest.exists():
        artifacts = json.loads(manifest.read_text())
        workers = [Path(str(marker) + '.' + worker_id(a['model']['metadata']['annotations']) + '.ack') for a in artifacts]
    if paused:
        if not owned(run):
            raise RuntimeError('No owned receiver/sender Pods to pause')
        marker.touch()
    else:
        marker.unlink(missing_ok=True)
    deadline = time.monotonic() + 5
    while not all(path.exists() == paused for path in workers):
        if time.monotonic() >= deadline:
            if paused:
                marker.unlink(missing_ok=True)
            raise RuntimeError('Workers did not acknowledge ' + ('pause' if paused else 'resume'))
        time.sleep(.02)


def finish_application(run, directory, branch, stream):
    """Terminate both endpoints through native artifacts, preserving final counters."""
    manifest=directory/(run+'.artifacts.json')
    artifacts=json.loads(manifest.read_text())
    selected=[a for a in artifacts if all(a['model']['metadata']['annotations']['io.pullpiri.'+k]==v
        for k,v in [('branch',branch),('stream',stream)])]
    for artifact in selected:
        workload_artifacts.submit(artifact,'terminate')
    ids={a['model']['metadata']['name'] for a in selected}
    deadline=time.monotonic()+30
    while any((c.get('Labels') or {}).get('io.pullpiri.annotations.model') in ids for c in owned(run)):
        if time.monotonic()>deadline:raise RuntimeError('Completed application did not terminate')
        time.sleep(.2)
    write_json(manifest,[a for a in artifacts if a not in selected])


def worker_data(artifact, index, total=19):
    annotations = artifact['model']['metadata']['annotations']
    return {'step': index, 'total_steps': total, 'run_id': annotations['io.pullpiri.run'],
        'role': annotations['io.pullpiri.role'], 'branch': annotations['io.pullpiri.branch'],
        'stream': annotations['io.pullpiri.stream'], 'target_node': artifact['package']['spec']['models'][0]['node'],
        'resource_kind': 'ExternalPod' if workload_artifacts.external(annotations.get('io.pullpiri.role')) else 'Model'}


def wait_worker_ready(run, directory, artifact, overall_deadline=None):
    annotations = artifact['model']['metadata']['annotations']
    role, branch, stream = (annotations['io.pullpiri.' + field] for field in ['role', 'branch', 'stream'])
    name = artifact['model']['metadata']['name']
    counter = directory / (workload_artifacts.EXTERNAL_ROLES[role][2] if workload_artifacts.external(role) else
        f'{branch}-{stream}' + ('-source' if role == 'send' else '') + '.json')
    deadline = time.monotonic() + 45
    if overall_deadline is not None:
        deadline = min(deadline, overall_deadline)
    while time.monotonic() < deadline:
        if counter.exists():
            value = json.loads(counter.read_text())
            if value.get('run_id') == run:
                if value.get('error'):
                    raise RuntimeError(value['error'])
                # vehicle-publish is ready only after DDS discovery matched the receiver over the dedicated path.
                ready = value.get('configured_mbps') is not None if role == 'simulate' else \
                    True if role == 'vehicle-receive' else value.get('ready')
                if role == 'send':
                    ready = ready and value.get('connected') and value.get('startup_blocked')
                containers = [c for c in owned(run) if (c.get('Labels') or {}).get('io.pullpiri.annotations.model') == name]
                if ready and len(containers) == 1 and str(containers[0].get('State')).lower() == 'running':
                    return
        time.sleep(.1)
    raise RuntimeError(f'{role}/{branch}/{stream} did not become actually ready')


def start(run, directory, seconds, total, capacity=100, playback_rate=1, before_release=None, on_ready=None, on_release=None, config=None):
    if owned(run):
        raise RuntimeError('Run already owns Pods; reset first')
    interval = float(os.environ.get('PULLPIRI_DEMO_STARTUP_INTERVAL_SECONDS', '1'))
    if not 0 <= interval <= 5:
        raise ValueError('External startup interval must be 0..5 seconds')
    directory.mkdir(parents=True, exist_ok=True)
    marker = directory / (run + '.pause')
    marker.unlink(missing_ok=True)
    gate = directory / (run + '.start-gate')
    artifacts = workload_artifacts.build(run, directory, seconds, total,
        os.environ.get('PULLPIRI_WORKLOAD_NODE', ''), capacity, playback_rate, **({'config':config} if config is not None else {}))
    policy_file = directory / (run + '.wireless-config.json')
    policy_file.write_text(json.dumps(demo_config.wireless(config,seconds,playback_rate) if config is not None else qos_policy.wireless()))
    manifest = directory / (run + '.artifacts.json')
    manifest.write_text(json.dumps(artifacts))
    try:
        gate.touch()
        overall_deadline = time.monotonic() + 120
        steps = []
        for index, artifact in enumerate(artifacts, 1):
            if time.monotonic() >= overall_deadline:
                raise RuntimeError('Staged startup exceeded its bounded readiness deadline')
            requested = time.monotonic()
            workload_artifacts.submit(artifact, 'launch')
            data = worker_data(artifact, index, len(artifacts))
            demo_events.call('DemoControl', 'RuntimeWorkers', 'WorkerReady', data,
                lambda: wait_worker_ready(run, directory, artifact, overall_deadline), lambda _: {'ready': True})
            steps.append({**data, 'requested_monotonic': requested, 'ready_monotonic': time.monotonic()})
            if on_ready:
                on_ready(data)
            if index < len(artifacts):
                time.sleep(interval)
        current = status(run)
        streams = [a['stream'] for a in demo_config.selected(demo_config.validate(config) if config is not None else demo_config.defaults())]
        external = sum(workload_artifacts.external(a['model']['metadata']['annotations']['io.pullpiri.role']) for a in artifacts)
        if len(current['pods']) != len(artifacts) or current['runtimePodCount'] != external or current['tcpSourceCount'] != 2*len(streams):
            raise RuntimeError('Selected endpoint Models, Simulator Pod or TCP connections are not ready')
        counters = {}
        for branch in ['original', 'managed']:
            for stream in streams:
                for suffix in ['', '-source']:
                    key = f'{branch}-{stream}{suffix}'
                    value = json.loads((directory / (key + '.json')).read_text())
                    if value.get('run_id') != run or not value.get('connected') or not value.get('startup_blocked'):
                        raise RuntimeError('TCP connection/startup barrier is not ready')
                    if value['received_bytes'] or value['sent_bytes'] or value['elapsed_seconds']:
                        raise RuntimeError('TCP payload or worker clock advanced before common release')
                    counters[key] = {field: value[field] for field in ['received_bytes', 'sent_bytes', 'elapsed_seconds']}
        if before_release:
            before_release()
        released = time.monotonic()
        released_ms = int(time.time() * 1000)
        def release():
            gate.unlink()
            if on_release:
                on_release(released)
        demo_events.call('DemoControl', 'RuntimeWorkers', 'StartupBarrierReleased',
            {'run_id': run, 'workers': len(artifacts), 'tcp_sources': 2*len(streams)}, release,
            lambda _: {'all_ready': True, 'released': True})
        result = {'steps': steps, 'interval_seconds': interval, 'pre_release_counters': counters,
                  'released_monotonic': released, 'released_unix_ms': released_ms}
        write_json(directory / (run + '.startup-results.json'), result)
        return result
    except Exception as error:
        try:
            stop(run)
        except Exception as cleanup:
            raise RuntimeError(f'{error}; native startup cleanup failed: {cleanup}') from error
        raise


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('action', choices=['start', 'stop', 'status', 'pause', 'resume'])
    p.add_argument('run_id')
    p.add_argument('--directory', default='/run/pullpiri/network')
    p.add_argument('--seconds', type=int, default=300)
    p.add_argument('--total-bytes', type=int, default=1150000000)
    p.add_argument('--capacity', type=int, default=100)
    p.add_argument('--playback-rate', type=int, choices=[1, 5, 10], default=1)
    args = p.parse_args()
    if os.geteuid() != 0:
        p.error('Only the authorized Pullpiri lab service may execute this helper')
    run = str(uuid.UUID(args.run_id))
    if not 1 <= args.seconds <= 600:
        p.error('Invalid duration')
    if args.action == 'start':
        start(run, Path(args.directory), args.seconds, args.total_bytes, args.capacity, args.playback_rate)
    elif args.action == 'stop':
        stop(run)
        marker = Path(args.directory) / (run + '.pause')
        marker.unlink(missing_ok=True)
        for ack in Path(args.directory).glob(run + '.pause.*.ack'):
            ack.unlink(missing_ok=True)
        (Path(args.directory) / (run + '.wireless-config.json')).unlink(missing_ok=True)
    elif args.action in ('pause', 'resume'):
        pause_run(run, Path(args.directory), args.action == 'pause')
    print(json.dumps(status(run)))


if __name__ == '__main__':
    try:
        main()
    except Exception as exc:
        print(str(exc), file=sys.stderr)
        sys.exit(1)