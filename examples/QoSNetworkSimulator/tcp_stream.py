# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Independent TCP test payload source/receiver, not a real MAP content service.

Four sources have identical saturated demand. A bounded socket/application buffer
allows genuine ACK, congestion-control and backpressure responses to QoS.
"""
import argparse
import json
from pathlib import Path
import select
import socket
import struct
import sys
import time
import uuid
from worker_control import Clock, write_json

HEADER = struct.Struct('!16sQ')
PAYLOAD = bytes(range(256)) * 256


def receive_suspended(path, run, port):
    if not path:
        return False
    try:
        value = json.loads(Path(path).read_text())
        if value.get('run_id') != str(run):
            return True
        allocation = next(a for a in value['allocations'] if a['destinationPort'] == port)
        return allocation['allocatedMbps'] == 0
    except (OSError, ValueError, KeyError, TypeError, StopIteration):
        # A missing policy cannot accidentally authorize payload reads.
        return True


def tcp_info(sock):
    raw = sock.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 104)
    return {'total_retransmissions': struct.unpack_from('I', raw, 100)[0],
            'rtt_us': struct.unpack_from('I', raw, 68)[0],
            'congestion_control': sock.getsockopt(socket.IPPROTO_TCP, socket.TCP_CONGESTION, 32).split(b'\0')[0].decode()}


def worker(args):
    run = uuid.UUID(args.run_id)
    clock = Clock(args.pause_file, args.worker_id, args.start_gate)
    received, sent = 0, 0
    connected = False
    info = None
    first_payload_unix_ms = None
    tokens = 0.0
    paced_at = 0.0
    updated = 0
    sock, listener = None, None
    suspended = False

    def publish(error=None):
        write_json(args.counter_file, {'run_id': str(run), 'worker_id': args.worker_id,
            'protocol': 'TCP', 'role': args.action, 'target_bytes': args.total_bytes,
            'received_bytes': received, 'sent_bytes': sent, 'connected': connected,
            'ready': listener is not None or connected, 'elapsed_seconds': clock.elapsed,
            'startup_blocked': bool(clock.start_gate and clock.start_gate.exists()),
            'receive_suspended': suspended,
            'first_payload_unix_ms': first_payload_unix_ms,
            'completed': bool(args.total_bytes and (received if args.action=='receive' else sent)>=args.total_bytes),
            'offered_demand_mbps': (args.next_demand_mbps if args.demand_after_seconds is not None
                and clock.elapsed >= args.demand_after_seconds else args.demand_mbps) if args.action == 'send' else None,
            'tcp': info, 'updated_unix_ms': int(time.time() * 1000), 'error': error})

    try:
        if args.action == 'receive':
            listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            listener.bind((args.host, args.port))
            listener.listen(1)
            listener.settimeout(.2)
            publish()
            while sock is None:
                clock.update()
                if clock.elapsed >= args.seconds:
                    raise TimeoutError('No TCP source connected before worker expiry')
                try:
                    sock, _ = listener.accept()
                except socket.timeout:
                    continue
            sock.settimeout(.2)
            connected = True
            header = bytearray()
            while len(header) < HEADER.size:
                clock.update(before_ack=publish)
                if clock.elapsed >= args.seconds:
                    raise TimeoutError('TCP identity header not received before worker expiry')
                publish()
                try:
                    chunk = sock.recv(HEADER.size - len(header))
                except socket.timeout:
                    continue
                if not chunk:
                    raise ConnectionError('TCP source closed before header')
                header.extend(chunk)
            actual_run, actual_total = HEADER.unpack(header)
            if actual_run != run.bytes or actual_total != args.total_bytes:
                raise ValueError('TCP run identity or actual MAP byte goal does not match')
        else:
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 262144)
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_CONGESTION, args.congestion_control.encode())
            if hasattr(socket, 'TCP_NOTSENT_LOWAT'):
                sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NOTSENT_LOWAT, 16384)
            sock.settimeout(15)
            sock.connect((args.host, args.port))
            sock.sendall(HEADER.pack(run.bytes, args.total_bytes))
        connected = True
        sock.setblocking(False)
        while clock.elapsed < args.seconds:
            paused = clock.update(before_ack=publish)
            now = time.monotonic()
            if args.action == 'receive':
                suspended = receive_suspended(args.receive_policy, run, args.port)
            if now - updated >= .2:
                info = tcp_info(sock)
                publish()
                updated = now
            if paused:
                time.sleep(.02)
                continue
            if args.action == 'receive':
                if suspended:
                    time.sleep(.02)
                    continue
                if args.total_bytes and received>=args.total_bytes:
                    # Keep lifecycle/telemetry alive, but stop receiving payload.
                    time.sleep(.05)
                    continue
                ready, _, _ = select.select([sock], [], [], .05)
                if ready:
                    data = sock.recv(len(PAYLOAD))
                    if not data:
                        raise ConnectionError('TCP source disconnected unexpectedly')
                    received += len(data)
                    if first_payload_unix_ms is None:
                        first_payload_unix_ms = int(time.time() * 1000)
                    if args.total_bytes and received > args.total_bytes:
                        raise ValueError('Source exceeded actual MAP payload goal')
            elif args.total_bytes and sent >= args.total_bytes:
                time.sleep(.05)
            else:
                demand = args.demand_mbps
                if args.demand_after_seconds is not None and clock.elapsed >= args.demand_after_seconds:
                    demand = args.next_demand_mbps
                amount_limit = len(PAYLOAD)
                if demand is not None:
                    tokens = min(len(PAYLOAD), tokens + max(0,clock.elapsed-paced_at)*demand*1_000_000/8)
                    paced_at = clock.elapsed
                    amount_limit = int(tokens)
                    if amount_limit < 1:
                        time.sleep(.005)
                        continue
                _, ready, _ = select.select([], [sock], [], .05)
                if ready:
                    amount = min(amount_limit, args.total_bytes - sent) if args.total_bytes else amount_limit
                    try:
                        transferred = sock.send(memoryview(PAYLOAD)[:amount])
                        sent += transferred
                        if demand is not None: tokens -= transferred
                        if transferred and first_payload_unix_ms is None:
                            first_payload_unix_ms = int(time.time() * 1000)
                    except BlockingIOError:
                        continue
        info = tcp_info(sock)
        publish()
    except Exception as error:
        publish(str(error))
        raise
    finally:
        for resource in [sock, listener]:
            if resource is not None:
                resource.close()
        clock.ack.unlink(missing_ok=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('action', choices=['send', 'receive'])
    p.add_argument('--host', required=True)
    p.add_argument('--port', type=int, required=True)
    p.add_argument('--run-id', required=True)
    p.add_argument('--worker-id', required=True)
    p.add_argument('--pause-file', required=True)
    p.add_argument('--counter-file', required=True)
    p.add_argument('--start-gate')
    p.add_argument('--receive-policy', help='Run-scoped QoS allocation observation for receiver read suspension')
    p.add_argument('--seconds', type=int, default=330)
    p.add_argument('--total-bytes', type=int, default=0)
    p.add_argument('--congestion-control', default='bbr')
    p.add_argument('--demand-mbps', type=float)
    p.add_argument('--demand-after-seconds', type=float)
    p.add_argument('--next-demand-mbps', type=float)
    args = p.parse_args()
    if not 1 <= args.port <= 65535 or args.total_bytes < 0 or not 1 <= args.seconds <= 660:
        p.error('Invalid TCP port, byte goal or lifetime')
    import math
    for value in [args.demand_mbps,args.next_demand_mbps,args.demand_after_seconds]:
        if value is not None and (not math.isfinite(value) or value < 0): p.error('Invalid demand schedule')
    if args.demand_after_seconds is not None and args.next_demand_mbps is None: p.error('next-demand-mbps required')
    worker(args)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print(str(error), file=sys.stderr)
        sys.exit(1)
