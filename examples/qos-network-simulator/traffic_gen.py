# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Independent TCP/UDP test traffic generator (source/receiver), not a real MAP content service.

Four sources have identical saturated demand. A bounded socket/application buffer
allows genuine ACK, congestion-control and backpressure responses to QoS.
"""
import argparse
import json
from pathlib import Path
import select
import socket
import subprocess
import struct
import sys
import time
import uuid
from worker_control import Clock, write_json

HEADER = struct.Struct('!16sQ')
PAYLOAD = bytes(range(256)) * 256


def tcp_info(sock):
    raw = sock.getsockopt(socket.IPPROTO_TCP, socket.TCP_INFO, 104)
    return {'total_retransmissions': struct.unpack_from('I', raw, 100)[0],
            'rtt_us': struct.unpack_from('I', raw, 68)[0],
            'congestion_control': sock.getsockopt(socket.IPPROTO_TCP, socket.TCP_CONGESTION, 32).split(b'\0')[0].decode()}


UDP_CHUNK = 1200   # payload bytes per datagram (stays below a typical path MTU)
UDP_BURST = 64     # datagrams sent per loop pass, so Python can reach high bit rates
UDP_HEADER = struct.Struct('!16sQQ')   # run id, byte goal, datagram sequence
UDP_REPORT = struct.Struct('!16sI')    # run id, receiver-measured loss in 1/1000 (like an RTCP receiver report)
UDP_REPORT_SECONDS = .1
UDP_LOSS_HOLD, UDP_LOSS_CUT = .02, .10  # loss below HOLD: probe up; above CUT: back off; between: hold
UDP_MIN_MBPS = .1


def udp_worker(args):
    """UDP source/receiver.

    UDP itself has no congestion control. Like real UDP services (QUIC, RTP/WebRTC video) the
    receiver reports its loss every 100 ms and the source adapts its rate to it, never above
    the offered maximum. Without adaptation (--udp-adapt off) a UDP source keeps sending at a
    fixed rate and packets above the QoS limit are simply dropped.
    """
    run = uuid.UUID(args.run_id)
    clock = Clock(args.pause_file, args.worker_id, args.start_gate)
    received, sent = 0, 0
    connected, ready = False, False
    first_payload_unix_ms = None
    tokens, paced_at, updated = 0.0, 0.0, 0
    sequence, max_seq, last_max_seq, interval_count = 0, 0, 0, 0
    peer, last_report, loss_percent = None, 0.0, None
    adaptive = args.udp_adapt == 'on'
    rate_mbps, last_feedback = None, time.monotonic()
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)

    def publish(error=None):
        write_json(args.counter_file, {'run_id': str(run), 'worker_id': args.worker_id,
            'protocol': 'UDP', 'role': args.action, 'target_bytes': args.total_bytes,
            'received_bytes': received, 'sent_bytes': sent, 'connected': connected,
            'ready': ready or connected, 'elapsed_seconds': clock.elapsed,
            'startup_blocked': bool(clock.start_gate and clock.start_gate.exists()),
            'first_payload_unix_ms': first_payload_unix_ms,
            'completed': bool(args.total_bytes and (received if args.action=='receive' else sent)>=args.total_bytes),
            'offered_demand_mbps': args.demand_mbps if args.action == 'send' else None,
            'rate_adaptation': adaptive, 'udp_rate_mbps': rate_mbps, 'udp_loss_percent': loss_percent,
            'tcp': None, 'updated_unix_ms': int(time.time() * 1000), 'error': error})

    try:
        if args.action == 'receive':
            sock.bind((args.host, args.port))
            ready = True
            connected = True  # no handshake in UDP: a bound socket is ready for the startup barrier
        else:
            if args.wait_route_dev:
                end = time.monotonic() + 40
                while args.wait_route_dev not in subprocess.run(['ip', 'route', 'get', args.host],
                        capture_output=True, text=True).stdout.split():
                    if time.monotonic() > end:
                        raise TimeoutError('WAN route not attached before worker expiry')
                    time.sleep(.25)
            sock.connect((args.host, args.port))  # no handshake: only fixes the destination
            connected = True
        sock.setblocking(False)
        publish()
        while clock.elapsed < args.seconds:
            paused = clock.update(before_ack=publish)
            now = time.monotonic()
            if now - updated >= .2:
                publish()
                updated = now
            if paused:
                last_feedback = now  # no reports are expected while paused or gated
                time.sleep(.02)
                continue
            if args.action == 'receive':
                if select.select([sock], [], [], .05)[0]:
                    for _ in range(256):
                        try:
                            data, address = sock.recvfrom(65535)
                        except BlockingIOError:
                            break
                        if len(data) < UDP_HEADER.size or UDP_HEADER.unpack_from(data)[0] != run.bytes:
                            continue  # not this run's datagram
                        sequence_number = UDP_HEADER.unpack_from(data)[2]
                        received += len(data) - UDP_HEADER.size
                        max_seq, interval_count, peer = max(max_seq, sequence_number), interval_count + 1, address
                        if first_payload_unix_ms is None:
                            first_payload_unix_ms = int(time.time() * 1000)
                if peer and now - last_report >= UDP_REPORT_SECONDS:
                    expected, last_report = max_seq - last_max_seq, now
                    if interval_count:  # silence is detected by the source (no report)
                        loss = max(0.0, 1 - interval_count / expected) if expected > 0 else 0.0
                        loss_percent = loss * 100
                        try:
                            sock.sendto(UDP_REPORT.pack(run.bytes, int(loss * 1000)), peer)
                        except OSError:
                            pass
                    last_max_seq, interval_count = max_seq, 0
                continue
            if args.total_bytes and sent >= args.total_bytes:
                time.sleep(.05)
                continue
            demand = args.demand_mbps
            if args.demand_after_seconds is not None and clock.elapsed >= args.demand_after_seconds:
                demand = args.next_demand_mbps
            if adaptive and demand is not None:
                if first_payload_unix_ms is None:
                    last_feedback = now
                rate_mbps = demand if rate_mbps is None else min(rate_mbps, demand)
                while True:
                    try:
                        report = sock.recv(256)
                    except (BlockingIOError, ConnectionRefusedError):
                        break
                    if len(report) != UDP_REPORT.size:
                        continue
                    report_run, permille = UDP_REPORT.unpack(report)
                    if report_run != run.bytes:
                        continue
                    last_feedback, loss = now, permille / 1000
                    if loss > UDP_LOSS_CUT:
                        rate_mbps = max(UDP_MIN_MBPS, rate_mbps * (1 - loss / 2))
                    elif loss < UDP_LOSS_HOLD:
                        rate_mbps = min(demand, rate_mbps * 1.05 + .05)
                if now - last_feedback > .5:  # reports stopped: almost everything is being lost
                    rate_mbps, last_feedback = max(UDP_MIN_MBPS, rate_mbps / 2), now
                demand = rate_mbps
            cap = UDP_BURST * UDP_CHUNK
            if demand is None:
                tokens = cap
            else:
                tokens = min(cap, tokens + max(0, clock.elapsed - paced_at) * demand * 1_000_000 / 8)
                paced_at = clock.elapsed
            for _ in range(UDP_BURST):
                amount = min(UDP_CHUNK, args.total_bytes - sent) if args.total_bytes else UDP_CHUNK
                if amount < 1 or tokens < amount:
                    break
                try:
                    sequence += 1
                    sock.send(UDP_HEADER.pack(run.bytes, args.total_bytes, sequence) + PAYLOAD[:amount])
                except (BlockingIOError, ConnectionRefusedError):
                    break  # send buffer full or receiver not listening yet: the datagram is lost
                sent += amount
                tokens -= amount
                if first_payload_unix_ms is None:
                    first_payload_unix_ms = int(time.time() * 1000)
            time.sleep(.002)
        publish()
    except Exception as error:
        publish(str(error))
        raise
    finally:
        sock.close()
        clock.ack.unlink(missing_ok=True)


def worker(args):
    if args.protocol == 'udp':
        return udp_worker(args)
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

    def publish(error=None):
        write_json(args.counter_file, {'run_id': str(run), 'worker_id': args.worker_id,
            'protocol': 'TCP', 'role': args.action, 'target_bytes': args.total_bytes,
            'received_bytes': received, 'sent_bytes': sent, 'connected': connected,
            'ready': listener is not None or connected, 'elapsed_seconds': clock.elapsed,
            'startup_blocked': bool(clock.start_gate and clock.start_gate.exists()),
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
            if args.wait_route_dev:
                # Wait until traffic to the server leaves through the WAN interface (QoS-classified path).
                end = time.monotonic() + 40
                while args.wait_route_dev not in subprocess.run(['ip', 'route', 'get', args.host],
                        capture_output=True, text=True).stdout.split():
                    if time.monotonic() > end:
                        raise TimeoutError('WAN route not attached before worker expiry')
                    time.sleep(.25)
            sock.settimeout(15)
            sock.connect((args.host, args.port))
            sock.sendall(HEADER.pack(run.bytes, args.total_bytes))
        connected = True
        sock.setblocking(False)
        while clock.elapsed < args.seconds:
            paused = clock.update(before_ack=publish)
            now = time.monotonic()
            if now - updated >= .2:
                info = tcp_info(sock)
                publish()
                updated = now
            if paused:
                time.sleep(.02)
                continue
            if args.action == 'receive':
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
    p.add_argument('--seconds', type=int, default=330)
    p.add_argument('--total-bytes', type=int, default=0)
    p.add_argument('--protocol', choices=['tcp', 'udp'], default='tcp')
    p.add_argument('--congestion-control', default='bbr')
    p.add_argument('--udp-adapt', choices=['on', 'off'], default='on')
    p.add_argument('--demand-mbps', type=float)
    p.add_argument('--demand-after-seconds', type=float)
    p.add_argument('--next-demand-mbps', type=float)
    p.add_argument('--wait-route-dev')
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
