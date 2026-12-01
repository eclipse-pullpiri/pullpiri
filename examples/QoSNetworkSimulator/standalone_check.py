# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Opt-in real-traffic verification without Web or the DemoControl HTTP service."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import time

import demo_config
import demo_control


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    if os.geteuid() != 0:
        parser.error('Authorized root access is required for the isolated network lab')
    for port in (11832, 50092):
        import socket
        with socket.socket() as sock:
            if sock.connect_ex(('127.0.0.1', port)) == 0:
                parser.error(f'Stop the Web and DemoControl listeners first (port {port})')
    listeners = subprocess.run(['ss', '-ltnH'], check=True, capture_output=True, text=True).stdout
    if any(line.split()[3].rsplit(':', 1)[-1] in ('11832', '50092') for line in listeners.splitlines()):
        parser.error('A Web or DemoControl listener is still running')
    manager = demo_control.Manager()
    if manager.state['status'] not in ('idle', 'finished', 'stopped'):
        parser.error('An active or paused run exists; do not interrupt it')
    policy = demo_control.qos('state')
    if (policy.get('policy') or {}).get('allocations'):
        parser.error('Stale registrations exist; inspect cleanup before testing')
    result = {'passed': False, 'mode': 'direct-python-no-http-controller', 'samples': [],
              'webListener': False, 'demoControlListener': False}
    started = False
    try:
        manager.command('reset', {})
        config = demo_config.defaults()
        config['wirelessCoverage'] = ['5G','4G','5G','4G']
        config['borderKm'] = 1.6
        config['applications'][3]['downloadMB'] = 25
        for radio, capacity in [('5G', 87), ('4G', 8)]:
            config['radios'][radio].update(minMbps=capacity, maxMbps=capacity)
        started = True
        manager.command('start', {'config': config, 'capacityMbps': 100})
        result['runId'] = manager.state['run_id']
        original_slots = None
        deadline = time.monotonic() + 85
        while manager.state['status'] == 'running' and time.monotonic() < deadline:
            manager.tick()
            state = manager.snapshot()
            policy = (state.get('qos') or {}).get('policy') or {}
            allocations = policy.get('allocations', [])
            slots = {a['destinationPort']: a['classId'] for a in allocations}
            if 23104 in slots and original_slots is None:
                original_slots = slots
            sample = {'time': state['time'], 'status': state['status'],
                      'capacity': (state.get('radio') or {}).get('configured_mbps'),
                      'managed': state.get('managed'), 'original': state.get('original'),
                      'flows': state.get('flow_comparison'), 'allocations': allocations,
                      'completed': state.get('completed_applications', []),
                      'error': state.get('error'), 'qosError': (state.get('qos') or {}).get('error')}
            result['samples'].append(sample)
            if sample['error'] or sample['qosError']:
                raise RuntimeError(str(sample))
            if 'managed-deadline' in sample['completed'] and allocations:
                if original_slots is None:
                    raise AssertionError('No initial Deadline registration was observed')
                for port in (23101, 23102, 23103):
                    assert slots[port] == original_slots[port], 'Surviving class identifier changed'
            print(json.dumps(sample), flush=True)
            time.sleep(.6)
        samples = result['samples']
        assert manager.state['status'] == 'finished', 'Run did not finish naturally'
        assert any('managed-deadline' in s['completed'] for s in samples), 'Deadline did not complete'
        assert any(s['capacity'] == 8 and any(a['destinationPort'] == 23102 and a['allocatedMbps'] == 0 for a in s['allocations']) for s in samples), 'No zero allocation was observed'
        recovered = [s for s in samples if s['time'] > 24 and s['capacity'] == 87 and ((s['managed'] or {}).get('ivi') or 0) > 5]
        assert recovered, 'VideoStream did not recover on the second 5G segment'
        result['firstRecoveryActiveSeconds'] = recovered[0]['time'] - 24
        assert any(((s['original'] or {}).get('ivi') or 0) > 5 for s in samples), 'Legacy no-QoS traffic was not observed'
        result['passed'] = True
    except Exception as error:
        result['error'] = str(error)
        raise
    finally:
        try:
            if started:
                manager.command('reset', {})
            final = demo_control.qos('state')
            result['finalAllocations'] = (final.get('policy') or {}).get('allocations', [])
            assert not result['finalAllocations'], 'Registrations remain after cleanup'
        finally:
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(json.dumps(result, indent=2) + '\n')


if __name__ == '__main__':
    main()