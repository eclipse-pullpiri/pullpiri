#!/usr/bin/env python3
# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Product-only sanity check for Pullpiri QoS network management (no Simulator needed).

Deploys two Models on a `networkType: wan` Network through the Artifact API, then verifies the
registration, WAN attachment, Downlink/Uplink kernel queues and a clean release.
Run as root on the node that hosts the QoS Manager (tc, iptables and podman are inspected).
"""
import argparse
import json
import os
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

import yaml

WAN = {'wanIf': 'qoschk-up'}
# The QoS Manager names the Podman network after the WAN interface, not after the Network artifacts.
WAN['name'] = 'pullpiri-wan-' + WAN['wanIf']
MODELS = [('qoschk-emergency', 'Emergency'), ('qoschk-besteffort', 'BestEffort')]
results = []


def check(name, ok, detail=''):
    results.append(bool(ok))
    print(('PASS ' if ok else 'FAIL ') + name + (f' - {detail}' if detail else ''), flush=True)
    return bool(ok)


def run(*args, check_rc=True):
    out = subprocess.run(args, capture_output=True, text=True)
    if check_rc and out.returncode:
        raise RuntimeError(f"{' '.join(args)}: {out.stderr.strip()}")
    return out.stdout


def settings():
    path = Path('/etc/pullpiri/settings.yaml')
    value = yaml.safe_load(path.read_text())['host'] if path.exists() else {}
    ip = value.get('ip', '127.0.0.1')
    return ('127.0.0.1' if ip == '0.0.0.0' else ip), value.get('name', 'HPC')


def documents(name, level, node, action):
    flow = {'targetBandwidthMbps': 10}
    network = {'apiVersion': 'v1', 'kind': 'Network', 'metadata': {'name': name},
               'spec': {'networkType': 'wan', 'wanIf': WAN['wanIf'],
                        'wanQoS': {'level': level, 'downlink': flow, 'uplink': flow}}}
    return [
        {'apiVersion': 'v1', 'kind': 'Scenario', 'metadata': {'name': name},
         'spec': {'condition': None, 'action': action, 'target': name}},
        network,
        {'apiVersion': 'v1', 'kind': 'Package', 'metadata': {'name': name},
         'spec': {'pattern': [{'type': 'plain'}],
                  'models': [{'name': name, 'node': node, 'resources': {'volume': None, 'network': name}}]}},
        {'apiVersion': 'v1', 'kind': 'Model',
         'metadata': {'name': name, 'labels': {'app': 'qos-network-check'},
                      'annotations': {'io.pullpiri.annotations.package-name': name}},
         'spec': {'hostNetwork': False, 'restartPolicy': 'Never',
                  'containers': [{'name': 'idle', 'image': 'docker.io/library/alpine:3.21.3',
                                  'command': ['sleep', '3600']}]}},
    ]


def post(endpoint, docs):
    request = urllib.request.Request(endpoint, data=yaml.safe_dump_all(docs, sort_keys=False).encode(),
                                     headers={'Content-Type': 'text/plain'}, method='POST')
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.status == 200


def state(client):
    return json.loads(run(client))


def wait(predicate, timeout=40):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        try:
            value = predicate()
            if value:
                return value
        except Exception:
            pass
        time.sleep(1)
    return None


def keep_capacity_fresh(path, stop):
    # The QoS Manager rejects an observation older than 5 s; the Simulator normally provides it.
    while not stop.is_set():
        Path(path).write_text(json.dumps({'downlinkCapacityMbps': 100, 'uplinkCapacityMbps': 100,
                                          'observedUnixMs': int(time.time() * 1000)}))
        stop.wait(1)


def model_ips():
    ips = {}
    for name, _ in MODELS:
        found = json.loads(run('podman', 'ps', '--filter', f'label=io.pullpiri.annotations.model={name}',
                               '--format', 'json', check_rc=False) or '[]')
        info = json.loads(run('podman', 'inspect', found[0]['Id'])) if found else []
        nets = ((info[0].get('NetworkSettings') or {}).get('Networks') or {}) if info else {}
        ips[name] = (nets.get(WAN['name']) or {}).get('IPAddress')
    return ips


def verify(args, node, endpoint):
    initial = state(args.client)
    if not check('QoS Manager reachable and idle', initial.get('source') == 'pullpiri-qos-network-manager'
                 and not initial.get('error') and not (initial.get('policy') or {}).get('allocations'),
                 str(initial.get('error'))):
        return
    for name, level in MODELS:
        post(endpoint, documents(name, level, node, 'launch'))
    count = lambda s: len((s.get('policy') or {}).get('allocations') or [])
    up_count = lambda s: len(((s.get('uplink') or {}).get('policy') or {}).get('allocations') or [])
    # Each Model registers Downlink then Uplink, so wait until both directions are complete.
    down = wait(lambda: (lambda s: s if count(s) == 2 and up_count(s) == 2 else None)(state(args.client)))
    if not check('Downlink and Uplink: 2 Models registered in each', down):
        return
    check('QoS Manager reports no error', not down.get('error'), str(down.get('error')))
    order = {a['model']: a['classId'] for a in down['policy']['allocations']}
    check('Downlink bands follow level (Emergency before BestEffort)',
          order.get('qoschk-emergency') == '7a:1' and order.get('qoschk-besteffort') == '7a:2', str(order))
    ips = model_ips()
    check('Each Model has a WAN IP', all(ips.values()), str(ips))
    bridge = json.loads(run('podman', 'network', 'inspect', WAN['name']))[0].get('network_interface', '')
    tc_down = run('tc', 'qdisc', 'show', 'dev', bridge, check_rc=False)
    check('Downlink HTB + fq_codel queue on the WAN bridge', 'htb 7a:' in tc_down and 'fq_codel' in tc_down, bridge)
    # The eBPF classifier reports itself in the policy; the CLI fallback is checked through tc filters.
    down_policy = down.get('policy') or {}
    up_policy = (down.get('uplink') or {}).get('policy') or {}
    if down_policy.get('classifier') == 'ebpf-model-wan-ip':
        attach = down_policy.get('classifierAttach')
        check('Downlink eBPF classifier attached (tcx or cls_bpf)', attach in ('tcx', 'cls_bpf'), str(attach))
    else:
        filters = run('tc', 'filter', 'show', 'dev', bridge, 'parent', '7a:', check_rc=False)
        hexes = [''.join(f'{int(p):02x}' for p in ip.split('.')) for ip in ips.values() if ip]
        check('Downlink classifiers match each Model WAN IP', hexes and all(h in filters for h in hexes))
    tc_up = run('tc', 'qdisc', 'show', 'dev', WAN['wanIf'], check_rc=False)
    check('Uplink HTB + fq_codel queue on the modem interface', 'htb 7b:' in tc_up and 'fq_codel' in tc_up)
    if up_policy.get('classifier') == 'ebpf-model-wan-ip':
        attach = up_policy.get('classifierAttach')
        check('Uplink eBPF classifier attached (tcx or cls_bpf)', attach in ('tcx', 'cls_bpf'), str(attach))
    else:
        rules = run('iptables', '-t', 'mangle', '-S', 'POSTROUTING', check_rc=False)
        check('Uplink CLASSIFY rules for both Models', rules.count('pullpiri-qos-uplink') == 2
              and all(ip in rules for ip in ips.values() if ip), f"{rules.count('pullpiri-qos-uplink')} rules")
    levels = dict(MODELS)
    for name, _ in MODELS:
        post(endpoint, documents(name, levels[name], node, 'terminate'))
    empty = lambda s: not (s.get('policy') or {}).get('allocations') \
        and not ((s.get('uplink') or {}).get('policy') or {}).get('allocations')
    check('Release: no registrations remain', wait(lambda: (lambda s: s if empty(s) else None)(state(args.client)), 60))
    check('Release: Uplink CLASSIFY rules removed',
          'pullpiri-qos-uplink' not in run('iptables', '-t', 'mangle', '-S', 'POSTROUTING', check_rc=False))
    check('Release: queues removed', 'htb 7a:' not in run('tc', 'qdisc', 'show', 'dev', bridge, check_rc=False)
          and 'htb 7b:' not in run('tc', 'qdisc', 'show', 'dev', WAN['wanIf'], check_rc=False))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--client', default=os.environ.get('PULLPIRI_QOS_CLIENT', 'qos-network-client'))
    parser.add_argument('--capacity-file', default='/run/pullpiri-qos/network/capacity.json')
    args = parser.parse_args()
    if os.geteuid() != 0:
        parser.error('root is required to inspect tc, iptables and podman')
    host, node = settings()
    endpoint = os.environ.get('PULLPIRI_ARTIFACT_ENDPOINT', f'http://{host}:47099/api/artifact')
    stop = threading.Event()
    threading.Thread(target=keep_capacity_fresh, args=(args.capacity_file, stop), daemon=True).start()
    created = False
    try:
        # A test veth stands in for the modem interface (no root qdisc, like an unconfigured port).
        if subprocess.run(['ip', 'link', 'show', WAN['wanIf']], capture_output=True).returncode:
            run('ip', 'link', 'add', WAN['wanIf'], 'type', 'veth', 'peer', 'name', 'qoschk-peer')
            run('ip', 'link', 'set', WAN['wanIf'], 'up')
            run('ip', 'link', 'set', 'qoschk-peer', 'up')
            created = True
        verify(args, node, endpoint)
    except Exception as error:
        check('unexpected error', False, str(error))
    finally:
        stop.set()
        if created:
            subprocess.run(['ip', 'link', 'del', WAN['wanIf']], capture_output=True)
        # The QoS Manager creates the WAN network but never deletes it; remove the test network here.
        subprocess.run(['podman', 'network', 'rm', '-f', WAN['name']], capture_output=True)
    print(f"\n{sum(results)}/{len(results)} checks passed")
    return 0 if results and all(results) else 1


if __name__ == '__main__':
    sys.exit(main())
