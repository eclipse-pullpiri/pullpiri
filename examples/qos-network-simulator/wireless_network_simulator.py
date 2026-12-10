# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""External wireless emulation only. No traffic sources or application classes."""
import argparse
from pathlib import Path
import json
import random
import subprocess
import sys
import time
import uuid
from worker_control import Clock, write_json


def tc(*args):
    return subprocess.run(['tc', *map(str, args)], check=True, capture_output=True, text=True).stdout


def devices(suffix, direction):
    # Shaped radio egress per direction: toward the vehicle (download) or toward the server (upload).
    radio, source = 'radio_' + suffix, 'source_' + suffix
    return (source, radio) if direction == 'upload' else (radio, source)


def reset_radio_queues():
    # Only known simulator-owned qdiscs, after old workers have been terminated.
    # Recreate on each run instead of carrying corrupted/stale queues forward.
    for suffix in ['o', 'r']:
        for device in ['radio_' + suffix, 'source_' + suffix]:
            current = tc('qdisc', 'show', 'dev', device)
            if 'qdisc tbf 1:' in current or 'qdisc netem' in current:
                tc('qdisc', 'del', 'dev', device, 'root')
            elif not all(not line or 'noqueue' in line for line in current.splitlines()):
                raise RuntimeError('Non-owned wireless queue exists on ' + device)


def apply_radio(capacity, loss, delay, direction='download'):
    # TBF cannot represent zero. A 100% loss gate models a disconnected radio.
    rate = f'{capacity}mbit' if capacity else '1kbit'
    actual_loss = loss if capacity else 100
    for suffix in ['o', 'r']:
        device, other = devices(suffix, direction)
        current = tc('qdisc', 'show', 'dev', device)
        if 'qdisc tbf 1:' not in current:
            tc('qdisc', 'add', 'dev', device, 'root', 'handle', '1:', 'tbf',
               'rate', rate, 'burst', '32768', 'latency', '100ms')
            tc('qdisc', 'add', 'dev', device, 'parent', '1:1', 'handle', '10:',
               'netem', 'loss', 'random', f'{actual_loss}%', 'delay', f'{delay}ms', 'limit', '200')
            tc('qdisc', 'add', 'dev', other, 'root', 'netem', 'delay', f'{delay}ms')
        else:
            # Change rate in place; preserve existing queue and random-loss state.
            tc('qdisc', 'change', 'dev', device, 'root', 'handle', '1:', 'tbf',
               'rate', rate, 'burst', '32768', 'latency', '100ms')
            tc('qdisc', 'change', 'dev', device, 'parent', '1:1', 'handle', '10:',
               'netem', 'loss', 'random', f'{actual_loss}%', 'delay', f'{delay}ms', 'limit', '200')


def radio_technology(slot, config):
    return config.get('wirelessCoverage', ['5G','4G','5G','4G'])[slot]


def radio_loss(config, technology):
    # Older runs use one shared loss value; new CONFIG sets PER per radio.
    loss = config['loss_percent']
    return loss[technology] if isinstance(loss, dict) else loss


def radio_segment(elapsed, config, playback_rate, randomizer):
    slot = min(3, int(elapsed / (config['period_seconds'] / playback_rate)))
    constrained = radio_technology(slot, config) == '4G'
    limits = config['low_percent'] if constrained else config['high_percent']
    capacity = randomizer.randint(*limits)
    return slot, constrained, capacity


def radio_update_key(elapsed, config, playback_rate):
    duration = config['period_seconds'] / playback_rate
    segment = min(3, int(elapsed / duration))
    technology = radio_technology(segment, config)
    intervals = config.get('update_seconds', {'5G':3, '4G':3})
    # Old per-run configurations may still contain the former scalar interval.
    if not isinstance(intervals, dict):
        intervals = {'5G':3, '4G':3}
    # Actual active seconds since segment entry; playback scales segments only.
    return segment, int(max(0, elapsed - segment * duration) / intervals[technology])


def worker(args):
    run = uuid.UUID(args.run_id)
    config = json.loads(open(args.config).read())
    clock = Clock(args.pause_file, 'wireless-simulator', args.start_gate)
    randomizer = random.Random(run.int)
    previous_key = None
    capacity = args.capacity
    try:
        reset_radio_queues()
        while clock.elapsed < args.seconds:
            paused = clock.update()
            slot = min(3, int(clock.elapsed / (config['period_seconds'] / args.playback_rate)))
            constrained = radio_technology(slot, config) == '4G'
            key = radio_update_key(clock.elapsed, config, args.playback_rate)
            if previous_key is None or not paused and key != previous_key:
                _, constrained, capacity = radio_segment(clock.elapsed, config, args.playback_rate, randomizer)
                technology = '4G' if constrained else '5G'
                apply_radio(capacity, radio_loss(config, technology), config['one_way_delay_ms'], config.get('direction', 'download'))
                previous_key = key
            write_json(str(Path(args.counter_file).parent / 'capacity.json'), {'downlinkCapacityMbps': capacity, 'uplinkCapacityMbps': capacity, 'observedUnixMs': int(time.time()*1000)})
            write_json(args.counter_file, {'run_id': str(run), 'owner': 'external-wireless-simulator',
                'configured_mbps': capacity, 'technology': '4G' if constrained else '5G',
                'bars': 0 if capacity == 0 else 2 if constrained else 5, 'slot': slot,
                'loss_percent': radio_loss(config, '4G' if constrained else '5G') if capacity else 100,
                'elapsed_seconds': clock.elapsed, 'startup_blocked': bool(clock.start_gate and clock.start_gate.exists()),
                'direction': config.get('direction', 'download'),
                'qdiscs': {suffix: tc('-s', '-j', 'qdisc', 'show', 'dev', devices(suffix, config.get('direction', 'download'))[0]) for suffix in ['o', 'r']},
                'updated_unix_ms': int(time.time() * 1000), 'error': None})
            time.sleep(.2)
    except Exception as error:
        write_json(args.counter_file, {'run_id': str(run), 'error': str(error), 'updated_unix_ms': int(time.time() * 1000)})
        raise
    finally:
        clock.ack.unlink(missing_ok=True)


if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    for field in ['run-id', 'config', 'pause-file', 'counter-file']:
        p.add_argument('--' + field, required=True)
    p.add_argument('--capacity', type=int, default=100)
    p.add_argument('--seconds', type=int, default=330)
    p.add_argument('--playback-rate', type=int, choices=[1, 5, 10], default=1)
    p.add_argument('--start-gate')
    args = p.parse_args()
    if not 1 <= args.capacity <= 100:
        p.error('Wireless capacity must be 1..100 Mbps')
    try:
        worker(args)
    except Exception as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
