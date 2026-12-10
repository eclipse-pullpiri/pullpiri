# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Two independent bidirectional wireless paths followed by application QoS.

No management interface is created, bridged or shaped.
"""
import argparse
import os
import subprocess

NAMES = ('ppq-original-source', 'ppq-qos-source', 'ppq-wireless',
         'ppq-original-input', 'ppq-original')
# QoS Models are attached by the QoS Manager to a Podman network that Podman addresses itself.
LEGACY_NAMES = ('ppq-source', 'ppq-managed-input', 'ppq-managed', 'ppq-managed-source')
# Host-side simulator modem interface (`wanIf`): wireless output enters the host, which routes it into the WAN bridge.
# The WAN bridge subnet is chosen by Podman, so forwarding is allowed per interface, not per subnet.
WAN_IF, WAN_IF_ADDRESS = 'ppq-wan-net', '10.253.2.254/24'
FORWARD_RULES = [['-i', WAN_IF, '-j', 'ACCEPT'], ['-o', WAN_IF, '-j', 'ACCEPT']]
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
        # Original (no QoS): source -> wireless -> bridge -> receiver namespace.
        pair('ppq-original-source', 'tx0', 'ppq-wireless', 'source_o')
        pair('ppq-wireless', 'radio_o', 'ppq-original-input', 'in0')
        pair('ppq-original-input', 'out0', 'ppq-original', 'rx0')
        bridge('ppq-wireless', 'br-o', ['source_o', 'radio_o'])
        bridge('ppq-original-input', 'br-app', ['in0', 'out0'])
        run('ip', '-n', 'ppq-original-source', 'addr', 'add', '10.253.1.1/24', 'dev', 'tx0')
        run('ip', '-n', 'ppq-original', 'addr', 'add', '10.253.1.2/24', 'dev', 'rx0')
        # QoS: source -> wireless -> host uplink; the host routes into the WAN bridge (QoS on routed egress).
        pair('ppq-qos-source', 'tx0', 'ppq-wireless', 'source_r')
        run('ip', '-n', 'ppq-wireless', 'link', 'add', 'radio_r', 'type', 'veth', 'peer', 'name', WAN_IF, 'netns', '1')
        link('ppq-wireless', 'radio_r')
        run('ip', 'link', 'set', WAN_IF, 'up')
        run('ethtool', '-K', WAN_IF, 'tso', 'off', 'gso', 'off', 'gro', 'off')
        run('ip', 'addr', 'add', WAN_IF_ADDRESS, 'dev', WAN_IF)
        bridge('ppq-wireless', 'br-r', ['source_r', 'radio_r'])
        run('ip', '-n', 'ppq-qos-source', 'addr', 'add', '10.253.2.1/24', 'dev', 'tx0')
        # The source only needs to reach the WAN: everything else goes through the modem interface.
        run('ip', '-n', 'ppq-qos-source', 'route', 'add', 'default', 'via', WAN_IF_ADDRESS.split('/')[0])
        for rule in FORWARD_RULES:
            run('iptables', '-I', 'FORWARD', '1', *rule)
        vehicle_setup()
        print('Created separate wireless and application queues with reverse TCP ACK paths')
    except Exception as error:
        failures = []
        try:
            wan_cleanup()
        except Exception as wan_error:
            failures.append(f'wan: {wan_error}')
        for name in reversed(created):
            result = subprocess.run(['ip', 'netns', 'del', name], capture_output=True, text=True)
            if result.returncode:
                failures.append(f'{name}: {result.stderr.strip()}')
        if failures:
            raise RuntimeError(f'{error}; setup cleanup failed: {failures}') from error
        raise


def wan_cleanup():
    for rule in FORWARD_RULES:
        while subprocess.run(['iptables', '-C', 'FORWARD', *rule], capture_output=True).returncode == 0:
            run('iptables', '-D', 'FORWARD', *rule)
    if subprocess.run(['ip', 'link', 'show', WAN_IF], capture_output=True).returncode == 0:
        run('ip', 'link', 'del', WAN_IF)


def cleanup():
    vehicle_cleanup()
    wan_cleanup()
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
