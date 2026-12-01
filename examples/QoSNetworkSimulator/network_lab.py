# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Two independent bidirectional wireless paths followed by application QoS.

No management interface is created, bridged or shaped.
"""
import argparse
import os
import subprocess

NAMES = ('ppq-original-source', 'ppq-managed-source', 'ppq-wireless',
         'ppq-original-input', 'ppq-managed-input', 'ppq-original', 'ppq-managed')
LEGACY_NAMES = ('ppq-source',)
# Vehicle DDS uses its own path: no wireless bridge, no QoS egress queue, separate subnet.
VEHICLE_LINKS = {'ppq-vehicle-tx': ('vtx0', '10.254.0.1/30'), 'ppq-vehicle-rx': ('vrx0', '10.254.0.2/30')}
VEHICLE_NAMES = tuple(VEHICLE_LINKS)


def run(*args):
    return subprocess.run(args, check=True, capture_output=True, text=True).stdout


def link(namespace, device):
    run('ip', '-n', namespace, 'link', 'set', device, 'up')
    # Packet error rate must apply to packets, not large offload aggregates.
    run('ip', 'netns', 'exec', namespace, 'ethtool', '-K', device,
        'tso', 'off', 'gso', 'off', 'gro', 'off')


def pair(left, device, right, peer):
    run('ip', '-n', left, 'link', 'add', device, 'type', 'veth',
        'peer', 'name', peer, 'netns', right)
    link(left, device)
    link(right, peer)


def bridge(namespace, name, devices):
    run('ip', '-n', namespace, 'link', 'add', name, 'type', 'bridge')
    run('ip', '-n', namespace, 'link', 'set', name, 'up')
    for device in devices:
        run('ip', '-n', namespace, 'link', 'set', device, 'master', name)


def namespaces():
    return {line.split()[0] for line in run('ip', 'netns', 'list').splitlines()}


def vehicle_setup():
    if namespaces().intersection(VEHICLE_NAMES):
        raise RuntimeError('Vehicle DDS namespaces exist; inspect/clean them first')
    created = []
    try:
        for name in VEHICLE_NAMES:
            run('ip', 'netns', 'add', name)
            created.append(name)
            run('ip', '-n', name, 'link', 'set', 'lo', 'up')
        run('ip', '-n', 'ppq-vehicle-tx', 'link', 'add', 'vtx0', 'type', 'veth',
            'peer', 'name', 'vrx0', 'netns', 'ppq-vehicle-rx')
        for name, (device, address) in VEHICLE_LINKS.items():
            run('ip', '-n', name, 'addr', 'add', address, 'dev', device)
            run('ip', '-n', name, 'link', 'set', device, 'up')
            # RTPS SPDP discovery uses multicast 239.255.0.1.
            run('ip', '-n', name, 'route', 'add', '224.0.0.0/4', 'dev', device)
        print('Created dedicated vehicle DDS path 10.254.0.0/30 (not shaped)')
    except Exception as error:
        for name in reversed(created):
            subprocess.run(['ip', 'netns', 'del', name], capture_output=True, text=True)
        raise RuntimeError(f'Vehicle DDS path setup failed: {error}') from error


def vehicle_cleanup():
    existing = namespaces()
    for name in VEHICLE_NAMES:
        if name in existing and run('ip', 'netns', 'pids', name).strip():
            raise RuntimeError(f'{name} has live processes; refusing cleanup')
    for name in reversed(VEHICLE_NAMES):
        if name in existing:
            run('ip', 'netns', 'del', name)


def setup():
    existing = {line.split()[0] for line in run('ip', 'netns', 'list').splitlines()}
    if existing.intersection((*NAMES, *LEGACY_NAMES)):
        raise RuntimeError('Owned lab namespaces exist; inspect/clean them first')
    created = []
    try:
        for name in NAMES:
            run('ip', 'netns', 'add', name)
            created.append(name)
            run('ip', '-n', name, 'link', 'set', 'lo', 'up')
        for branch, number, suffix in [('original', 1, 'o'), ('managed', 2, 'r')]:
            source, allocation, receiver = f'ppq-{branch}-source', f'ppq-{branch}-input', f'ppq-{branch}'
            pair(source, 'tx0', 'ppq-wireless', f'source_{suffix}')
            pair('ppq-wireless', f'radio_{suffix}', allocation, 'in0')
            pair(allocation, 'out0', receiver, 'rx0')
            bridge('ppq-wireless', f'br-{suffix}', [f'source_{suffix}', f'radio_{suffix}'])
            bridge(allocation, 'br-app', ['in0', 'out0'])
            run('ip', '-n', source, 'addr', 'add', f'10.253.{number}.1/24', 'dev', 'tx0')
            run('ip', '-n', receiver, 'addr', 'add', f'10.253.{number}.2/24', 'dev', 'rx0')
        vehicle_setup()
        print('Created separate wireless and application queues with reverse TCP ACK paths')
    except Exception as error:
        failures = []
        for name in reversed(created):
            result = subprocess.run(['ip', 'netns', 'del', name], capture_output=True, text=True)
            if result.returncode:
                failures.append(f'{name}: {result.stderr.strip()}')
        if failures:
            raise RuntimeError(f'{error}; setup cleanup failed: {failures}') from error
        raise


def cleanup():
    vehicle_cleanup()
    existing = {line.split()[0] for line in run('ip', 'netns', 'list').splitlines()}
    for name in (*NAMES, *LEGACY_NAMES):
        if name in existing and run('ip', 'netns', 'pids', name).strip():
            raise RuntimeError(f'{name} has live processes; refusing cleanup')
    for name in reversed((*NAMES, *LEGACY_NAMES)):
        if name in existing:
            run('ip', 'netns', 'del', name)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('action', choices=['setup', 'cleanup', 'status', 'vehicle-setup', 'vehicle-cleanup'])
    args = p.parse_args()
    if os.geteuid() != 0:
        p.error('Authorized root required')
    if args.action == 'setup':
        setup()
    elif args.action == 'cleanup':
        cleanup()
    elif args.action == 'vehicle-setup':
        vehicle_setup()
    elif args.action == 'vehicle-cleanup':
        vehicle_cleanup()
    else:
        for name in (*NAMES, *VEHICLE_NAMES):
            print(name, run('ip', '-n', name, '-brief', 'address'))
