# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Traffic Generator sanity (TCP and UDP): loopback send/receive, pacing, rate adaptation and CONFIG validation."""
import copy
import json
import subprocess
import sys
import tempfile
import time
import unittest
import uuid
from pathlib import Path

import simulator_config

BASE = Path(__file__).resolve().parent


def run_pair(port, rate_mbps, seconds):
    run = str(uuid.uuid4())
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        def args(role, name):
            return [sys.executable, str(BASE / 'traffic_gen.py'), role, '--protocol', 'udp', '--host', '127.0.0.1',
                    '--port', str(port), '--run-id', run, '--worker-id', name, '--pause-file', str(tmp / 'p'),
                    '--counter-file', str(tmp / (name + '.json')), '--seconds', str(seconds)]
        receiver = subprocess.Popen(args('receive', 'r'))
        time.sleep(.5)
        sender = subprocess.Popen(args('send', 's') + ['--demand-mbps', str(rate_mbps)])
        sender.wait(timeout=seconds + 10)
        receiver.wait(timeout=seconds + 10)
        return (json.loads((tmp / 'r.json').read_text()), json.loads((tmp / 's.json').read_text()))


def run_tcp(port, seconds, total_bytes, rate_mbps=None, congestion='cubic', receiver_total=None):
    """Real TCP receiver and sender on loopback; returns both counter files and exit codes."""
    run = str(uuid.uuid4())
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        def args(role, name, total):
            return [sys.executable, str(BASE / 'traffic_gen.py'), role, '--protocol', 'tcp', '--host', '127.0.0.1',
                    '--port', str(port), '--run-id', run, '--worker-id', name, '--pause-file', str(tmp / 'p'),
                    '--counter-file', str(tmp / (name + '.json')), '--seconds', str(seconds),
                    '--total-bytes', str(total), '--congestion-control', congestion]
        receiver = subprocess.Popen(args('receive', 'r', total_bytes if receiver_total is None else receiver_total),
                                    stderr=subprocess.DEVNULL)
        time.sleep(.5)
        extra = ['--demand-mbps', str(rate_mbps)] if rate_mbps else []
        sender = subprocess.Popen(args('send', 's', total_bytes) + extra, stderr=subprocess.DEVNULL)
        codes = (sender.wait(timeout=seconds + 15), receiver.wait(timeout=seconds + 15))
        return (json.loads((tmp / 's.json').read_text()), json.loads((tmp / 'r.json').read_text()), codes)


class TcpStreamTest(unittest.TestCase):
    def test_receiver_counts_exactly_the_byte_goal_and_both_sides_complete(self):
        sent, received, codes = run_tcp(23961, 5, 2_000_000)
        self.assertEqual(codes, (0, 0))
        self.assertEqual((sent['protocol'], received['protocol']), ('TCP', 'TCP'))
        self.assertEqual((sent['sent_bytes'], received['received_bytes']), (2_000_000, 2_000_000))
        self.assertTrue(sent['completed'] and received['completed'])
        self.assertTrue(sent['connected'] and received['connected'])
        self.assertIsNone(sent['error']); self.assertIsNone(received['error'])

    def test_offered_rate_caps_the_sender_and_congestion_control_is_applied(self):
        # 1 MB at 2 Mbps cannot finish in under about 4 seconds; unpaced loopback would finish instantly.
        sent, received, codes = run_tcp(23963, 7, 1_000_000, rate_mbps=2, congestion='reno')
        self.assertEqual(codes, (0, 0))
        self.assertEqual(received['received_bytes'], 1_000_000)
        self.assertGreater(sent['elapsed_seconds'], 4.0, 'paced sender must not finish at loopback speed')
        self.assertEqual(sent['tcp']['congestion_control'], 'reno')
        self.assertEqual(sent['offered_demand_mbps'], 2)

    def test_receiver_rejects_a_source_with_a_different_byte_goal(self):
        _, received, codes = run_tcp(23965, 4, 1_000_000, receiver_total=2_000_000)
        self.assertNotEqual(codes[1], 0, 'receiver must stop when the identity header does not match')
        self.assertIn('does not match', received['error'] or '')


class UdpStreamTest(unittest.TestCase):
    def test_sender_paces_at_offered_rate_and_receiver_counts_payload(self):
        received, sent = run_pair(23991, 8, 4)
        self.assertEqual((received['protocol'], sent['protocol']), ('UDP', 'UDP'))
        self.assertIsNone(sent['error']); self.assertIsNone(received['error'])
        expected = 8 * 1_000_000 / 8 * 3.5   # about 3.5 s of sending at 8 Mbps
        self.assertGreater(sent['sent_bytes'], expected * .6)
        self.assertLess(sent['sent_bytes'], expected * 1.5, 'must not send at line rate')
        self.assertGreater(received['received_bytes'], sent['sent_bytes'] * .9, 'loopback has no QoS drop')

    def test_config_protocol_defaults_and_validation(self):
        base = simulator_config.defaults()
        self.assertTrue(all(a['protocol'] == 'TCP' and a['congestionControl'] == 'bbr' for a in base['applications']))
        old = copy.deepcopy(base)
        for a in old['applications']:
            del a['protocol'], a['congestionControl']
        self.assertEqual(simulator_config.validate(old)['applications'][0]['protocol'], 'TCP')
        udp = copy.deepcopy(base); udp['applications'][0]['protocol'] = 'UDP'
        self.assertEqual(simulator_config.validate(udp)['applications'][0]['protocol'], 'UDP')
        for mutate in (lambda c: c['applications'][0].update(protocol='SCTP'),
                       lambda c: c['applications'][0].update(congestionControl='vegas'),
                       lambda c: c['applications'][3].update(protocol='UDP')):   # Deadline + UDP
            bad = copy.deepcopy(base); mutate(bad)
            with self.assertRaises(ValueError):
                simulator_config.validate(bad)



def run_limited(port, offered_mbps, limit_mbps, adapt, seconds):
    """Sender -> relay (drops above limit_mbps, like a narrow wireless link) -> receiver.

    Loss is measured end to end (sender bytes vs receiver bytes), not by the relay's own count."""
    import select, socket, threading
    run = str(uuid.uuid4())
    front = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); front.bind(('127.0.0.1', port))
    front.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4 * 1024 * 1024)
    back = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); back.connect(('127.0.0.1', port + 1))
    stop, sender_address = threading.Event(), [None]
    def forward():
        tokens, last = 0.0, time.monotonic()
        while not stop.is_set():
            ready = select.select([front, back], [], [], .05)[0]
            now = time.monotonic(); tokens = min(30000, tokens + (now - last) * limit_mbps * 125000); last = now
            for sock in ready:
                for _ in range(512):
                    try:
                        data = sock.recv(65535) if sock is back else None
                        if sock is front:
                            data, sender_address[0] = front.recvfrom(65535)
                    except (BlockingIOError, ConnectionRefusedError):
                        break
                    except OSError:
                        break
                    if sock is front:
                        if tokens >= len(data):
                            tokens -= len(data)
                            try: back.send(data)
                            except OSError: pass
                    elif sender_address[0]:
                        front.sendto(data, sender_address[0])   # receiver reports go back to the sender
    front.setblocking(False); back.setblocking(False)
    thread = threading.Thread(target=forward, daemon=True); thread.start()
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        def args(role, name, host, p):
            return [sys.executable, str(BASE / 'traffic_gen.py'), role, '--protocol', 'udp', '--host', host, '--port', str(p),
                    '--run-id', run, '--worker-id', name, '--pause-file', str(tmp / 'p'),
                    '--counter-file', str(tmp / (name + '.json')), '--seconds', str(seconds), '--udp-adapt', adapt]
        receiver = subprocess.Popen(args('receive', 'r', '127.0.0.1', port + 1)); time.sleep(.5)
        sender = subprocess.Popen(args('send', 's', '127.0.0.1', port) + ['--demand-mbps', str(offered_mbps)])
        sender.wait(timeout=seconds + 10); receiver.wait(timeout=seconds + 10)
        stop.set(); thread.join(2); front.close(); back.close()
        return json.loads((tmp / 's.json').read_text()), json.loads((tmp / 'r.json').read_text())


class UdpAdaptTest(unittest.TestCase):
    def test_adaptive_sender_backs_off_below_the_link_limit_and_fixed_sender_does_not(self):
        sent_a, recv_a = run_limited(23981, 30, 5, 'on', 8)
        sent_f, recv_f = run_limited(23983, 30, 5, 'off', 8)
        loss = lambda s, r: 1 - r['received_bytes'] / max(1, s['sent_bytes'])
        self.assertTrue(sent_a['rate_adaptation']); self.assertFalse(sent_f['rate_adaptation'])
        self.assertGreater(loss(sent_f, recv_f), .7, 'fixed 30 Mbps into a 5 Mbps link keeps losing most packets')
        self.assertLess(sent_a['udp_rate_mbps'], 12, 'adaptive sender must come down from 30 Mbps toward the 5 Mbps link')
        self.assertLess(loss(sent_a, recv_a), loss(sent_f, recv_f) - .25, 'far less loss than a fixed-rate sender')

    def test_config_udp_adapt_default_and_validation(self):
        base = simulator_config.defaults()
        self.assertTrue(all(a['udpAdapt'] is True for a in base['applications']))
        old = copy.deepcopy(base)
        for a in old['applications']:
            del a['udpAdapt']
        self.assertIs(simulator_config.validate(old)['applications'][0]['udpAdapt'], True)
        bad = copy.deepcopy(base); bad['applications'][0]['udpAdapt'] = 'yes'
        with self.assertRaises(ValueError):
            simulator_config.validate(bad)


if __name__ == '__main__':
    unittest.main()
