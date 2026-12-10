# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Privileged external simulator orchestration; never imported by product QoS."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import yaml
import network_workloads
import qos_policy
from worker_control import write_json
from journal_trace import JournalTrace
import simulator_events
import simulator_config
# The product owns Deadline calculation, so the simulator does not import the allocator.
import yaml_history

BASE = Path(__file__).resolve().parent
DIRECTORY = Path(os.environ.get('PULLPIRI_RECEIVER_DIR', '/run/pullpiri/network'))
CLIENT = Path(os.environ.get('PULLPIRI_QOS_CLIENT', str(BASE.parents[1] / 'src/tools/target/debug/qos-network-client')))
# Vehicle ETA received over DDS must be recent; matches the QoS Manager 5s observation expiry.
VEHICLE_MAX_AGE_MS = 5000
EXTERNAL_PODS = 3


def vehicle_state(run, now_ms=None):
    """Latest DDS speed/ETA recorded by qos-vehicle-bridge for this run; raises when missing or stale."""
    path = DIRECTORY / 'vehicle-receiver.json'
    if not path.exists():
        raise RuntimeError('Vehicle DDS receiver state missing')
    value = json.loads(path.read_text())
    if value.get('run_id') != run or value.get('error'):
        raise RuntimeError(value.get('error') or 'Vehicle DDS receiver run mismatch')
    now_ms = int(time.time() * 1000) if now_ms is None else now_ms
    eta, received = value.get('etaSeconds'), value.get('etaRxUnixMs')
    if eta is None or received is None:
        raise RuntimeError('Vehicle DDS ETA not yet received')
    if now_ms - received > VEHICLE_MAX_AGE_MS:
        raise RuntimeError('Vehicle DDS ETA is stale')
    return value


def execute(*args):
    result = subprocess.run(list(map(str, args)), capture_output=True, text=True, timeout=30)
    if result.returncode:
        raise RuntimeError(f'{args[0]} failed: {result.stderr.strip() or result.stdout.strip()}')
    return result.stdout


def qos(action, *args):
    if action != 'state':
        raise RuntimeError('SimulatorControl has read-only QoS access; ActionController owns lifecycle')
    return with_streams(json.loads(execute(CLIENT)))


def with_streams(state):
    # Simulator-only view: map product allocations (keyed by Model) back to simulator streams/ports for the Web UI.
    # An Upload run registers only Uplink flows; present that lane in the same place as Downlink.
    uplink = state.get('uplink') or {}
    if not ((state.get('policy') or {}).get('allocations')) and (uplink.get('policy') or {}).get('allocations'):
        state = {**state, 'policy': uplink['policy'], 'flows': uplink.get('flows', []), 'direction': 'upload'}
    for item in ((state.get('policy') or {}).get('allocations') or []) + (state.get('flows') or []):
        model = item.get('model') or ''
        if model.startswith('ppq-'):
            stream = network_workloads.identity(model)['stream']
            if stream in simulator_config.PORTS:
                item['stream'] = stream
                item['destinationPort'] = simulator_config.PORTS[stream]
    return state


def wireless_capacity(direction='download'):
    values = {}
    for branch, suffix in [('original', 'o'), ('qos', 'r')]:
        device = ('source_' if direction == 'upload' else 'radio_') + suffix
        raw = execute('ip', 'netns', 'exec', 'ppq-wireless', 'tc', 'qdisc', 'show', 'dev', device)
        match = re.search(r'\btbf 1:.*?\brate ([0-9.]+)([KMG]?)bit\b', raw)
        if not match:
            raise RuntimeError('Missing external wireless TBF readback')
        factor = {'': 1, 'K': 1000, 'M': 1_000_000, 'G': 1_000_000_000}[match[2]]
        # Zero-bandwidth radio uses a kernel 100% loss gate (TBF has no zero rate).
        disconnected = re.search(r'\bloss(?: random)? 100(?:\.0+)?%', raw)
        values[branch + '_configured_mbps'] = 0.0 if disconnected else float(match[1]) * factor / 1_000_000
    return values


def validate_start(body):
    total = body.get('totalBytes', 1_150_000_000)
    rate = body.get('playbackRate', 1)
    speed = body.get('speed', 120)
    capacity = body.get('capacityMbps', 100)
    if type(total) is not int or not 1_000_000 <= total <= 1_000_000_000_000 or total % 1_000_000:
        raise ValueError('MAP size must be 1..1000000 integer decimal MB')
    if type(rate) is not int or rate not in [1, 5, 10]:
        raise ValueError('Playback rate must be 1,5,10; only time is scaled')
    if type(speed) not in [int, float] or not 10 <= speed <= 150 or type(capacity) is not int or not 1 <= capacity <= 100:
        raise ValueError('Invalid speed or external wireless capacity')
    return total, rate, speed, capacity


class Manager:
    def __init__(self):
        DIRECTORY.mkdir(parents=True, exist_ok=True)
        self.path = DIRECTORY / 'simulator-state.json'
        self.state = json.loads(self.path.read_text()) if self.path.exists() else self.idle()
        if self.state['status'] == 'idle':
            self.state = self.idle()
        self.lock = threading.RLock()
        self.previous_original = None
        self.last = time.monotonic()
        self.last_stats = 0.0
        self.last_runtime = 0.0
        self.runtime_busy = False
        self.reported_demands = {}
        # Completed-application teardown runs off the observation loop so other flows keep updating.
        self.finishing = {}
        # Sequence numbers keep an old observation from overwriting newer input.
        self.observation_sequence = 0
        self.trace = JournalTrace(DIRECTORY)
        if self.trace.scope_run != self.state['run_id']:
            self.trace.begin_scope(self.state['run_id'])
        self.state['trace'], self.state['trace_collection'] = self.trace.snapshot()

    @staticmethod
    def idle():
        return {'source': 'external-tcp-simulator', 'runtime_version': 'qos-levels-v1', 'deadline_supported': True, 'run_id': None, 'status': 'idle',
                'total_bytes': 1_150_000_000, 'duration_seconds': 300, 'playback_rate': 1,
                'speed': 120, 'time': 0.0, 'error': None, 'qos_manager': None,
                'measurement_started_unix_ms': None,
                'original': None, 'qos': None, 'wireless': None,
                'radio': None, 'pod_monitoring': {'enabled': True, 'pods': [], 'stats': [], 'error': None,
                    'tcpSourceCount': 0, 'runtimePodCount': 0, 'modelCount': 0},
                'trace': [], 'vehicle': None}

    def save(self):
        write_json(self.path, self.state)

    def snapshot(self):
        # Commands serialize mutations; observation remains available during a
        # long, staged Start so journal/readiness progress can reach Web/SSE.
        value = dict(self.state)
        if value['status'] == 'running':
            value['time'] = min(value.get('time_limit_seconds', value['duration_seconds']), value['time'] + time.monotonic() - self.last)
        value['observed_unix_ms'] = int(time.time() * 1000)
        value['trace'], value['trace_collection'] = self.trace.snapshot()
        return value

    def finish_in_background(self, run, branch, stream):
        def work():
            try:
                network_workloads.finish_application(run, DIRECTORY, branch, stream)
            except Exception as error:
                print(f'Completed application teardown failed ({branch}-{stream}): {error}', file=sys.stderr)
        thread = threading.Thread(target=work, daemon=True)
        self.finishing[branch + '-' + stream] = thread
        thread.start()

    def stop(self, final_status):
        run = self.state['run_id']
        # Publish the final status first; worker teardown below can take tens of seconds.
        self.state['status'] = final_status
        self.save()
        if run:
            # One teardown covers every remaining worker, including apps whose background teardown is still running.
            network_workloads.stop(run)
            self.state['pod_monitoring'] = network_workloads.status(run)
        self.finishing.clear()
        self.save()

    def command(self, action, body):
        with self.lock:
            status = self.state['status']
            if action == 'start':
                if status != 'idle':
                    raise ValueError('Reset the current run before starting')
                observed = qos('state')
                if observed.get('source') != 'pullpiri-qos-network-manager' or observed.get('error') or (observed.get('uplink') or {}).get('error'):
                    raise RuntimeError('QosNetworkManager is not ready; verify the product service and its configuration')
                if (observed.get('policy') or {}).get('allocations') or ((observed.get('uplink') or {}).get('policy') or {}).get('allocations'):
                    raise RuntimeError('Stale QoS registrations remain; inspect native cleanup before Start')
                total, rate, speed, capacity = validate_start(body)
                config = simulator_config.validate(body['config']) if 'config' in body else simulator_config.defaults()
                seconds = simulator_config.duration(config, rate) if 'config' in body else 300 // rate
                speed = simulator_config.mean_speed(config) if 'config' in body else speed
                network_workloads.workload_artifacts.wait_api()
                run = str(uuid.uuid4())
                self.state.update({'run_id': run, 'status': 'deploying', 'total_bytes': total,
                    'duration_seconds': seconds, 'time_limit_seconds': max(seconds, simulator_config.max_duration(config, rate)) if 'config' in body else seconds,
                    'arrived': False, 'playback_rate': rate, 'speed': speed, 'config':config, 'time': 0.0, 'error': None,
                    'measurement_started_unix_ms': None})
                self.trace.begin_scope(run, (simulator_events.CONTEXT.get() or {}).get('started_ms'))
                self.save()
                try:
                    def ready(data):
                        self.state['deployment'] = data
                        self.state['pod_monitoring'] = network_workloads.status(run)
                    def release(at):
                        self.last = at
                        self.state['measurement_started_unix_ms'] = int(time.time() * 1000)
                        self.state['status'] = 'running'
                    startup = network_workloads.start(run, DIRECTORY, seconds, total,
                        capacity, rate, before_release=self.require_qos_ready, on_ready=ready, on_release=release,
                        **({'config':config} if 'config' in body else {}))
                    self.state['startup'] = startup
                    self.state['pod_monitoring'] = network_workloads.status(run)
                    self.state['wireless'] = wireless_capacity(simulator_config.direction(self.state.get('config')))
                    self.state['radio'] = json.loads((DIRECTORY / 'wireless.json').read_text())
                    self.state['qos_manager'] = qos('state')
                    self.state['qos'] = None
                    self.state['status'] = 'running'
                    self.last = startup['released_monotonic']
                    self.previous_original = None
                except Exception as error:
                    self.state['error'] = str(error)
                    try:
                        self.stop('stopped')
                    except Exception as cleanup:
                        self.state['error'] += '; cleanup failed: ' + str(cleanup)
                    self.state['status'] = 'stopped'
                    self.save()
                    raise RuntimeError(self.state['error']) from error
            elif action == 'pause':
                if status != 'running':
                    raise ValueError('No running drive')
                network_workloads.pause_run(self.state['run_id'], DIRECTORY, True)
                self.state['status'] = 'paused'
                # Report the paused state to the product so Deadline time is not consumed.
                self.state['qos_manager'] = self.report_source_demands(qos('state'))
            elif action == 'resume':
                if status != 'paused':
                    raise ValueError('No paused drive')
                self.state['measurement_started_unix_ms'] = int(time.time() * 1000)
                self.state['status'] = 'running'
                # Resume transfer on the same TCP connection after the new observation is applied.
                try:
                    self.state['qos_manager'] = self.report_source_demands(qos('state'))
                    network_workloads.pause_run(self.state['run_id'], DIRECTORY, False)
                except Exception:
                    # After a failed resume, keep the screen and the reported state paused.
                    self.state['status'] = 'paused'
                    raise
                self.last = time.monotonic()
                self.previous_original = None
            elif action in ['stop', 'reset']:
                if action == 'reset':
                    self.trace.begin_scope(None, (simulator_events.CONTEXT.get() or {}).get('started_ms'))
                self.stop('stopped')
                if action == 'reset':
                    self.state = self.idle()
                    yaml_history.clear(DIRECTORY)
            elif action == 'apply':
                if status != 'running':
                    raise ValueError('QoS apply requires an active drive')
                self.require_qos_ready()
            else:
                raise ValueError('Unknown external simulator command')
            self.save()
            return self.state

    def require_qos_ready(self):
        state = qos('state')
        policy = state.get('policy') or {}
        expected = len(simulator_config.selected(self.state.get('config',simulator_config.defaults())))
        if state.get('error') or not policy.get('verified') or len(policy.get('allocations', [])) != expected:
            raise RuntimeError('Selected Model QoS registrations are not kernel-verified; startup gate stays closed')
        state = self.report_source_demands(state)
        # Release the common start gate only after the product verified settings computed from raw observations.
        if state.get('error') or not (state.get('policy') or {}).get('settingsVerified'):
            raise RuntimeError('Raw observations are not product-verified; startup stays blocked')

    # Report only raw observations (not computed targets) as one batch.
    def report_source_demands(self, state):
        """Report raw observations; Pullpiri owns all QoS calculations."""
        ports = {port:stream for stream,port in simulator_config.PORTS.items()}
        apps = simulator_config.selected(self.state.get('config',simulator_config.defaults()))
        # Collect only raw demand, progress and drive time, independent of any budget.
        observations = []
        for allocation in (state.get('policy') or {}).get('allocations', []):
            stream = ports.get(allocation.get('destinationPort'))
            if not stream:
                continue
            source = json.loads((DIRECTORY / f'qos-{stream}-source.json').read_text())
            if source.get('run_id') != self.state['run_id']:
                raise RuntimeError('Source demand run mismatch')
            if source.get('offered_demand_mbps') is None:
                # A missing observation is not zero demand; treat it as an error.
                raise RuntimeError('Source offered demand missing')
            receiver_path = DIRECTORY / f'qos-{stream}.json'
            receiver = json.loads(receiver_path.read_text()) if receiver_path.exists() else {}
            if receiver and receiver.get('run_id') != self.state['run_id']:
                raise RuntimeError('Receiver counter run mismatch')
            app = next(a for a in apps if a['stream']==stream)
            if app['qosLevel']=='Deadline':
                if not receiver or (not receiver.get('completed') and self.state.get('status')=='running' and time.time()*1000-receiver.get('updated_unix_ms',0)>3000):
                    raise RuntimeError('Deadline receiver counter missing or stale')
            # Mbps and acceleration decisions stay with the product; send only actual bytes and time left.
            if not receiver or 'received_bytes' not in receiver:
                raise RuntimeError('Receiver progress missing')
            # Time left is the DDS drive ETA converted by the playback rate.
            vehicle = vehicle_state(self.state['run_id'])
            self.state['vehicle'] = vehicle
            observations.append({'modelId':allocation['model'], 'offeredMbps':source['offered_demand_mbps'],
                'deliveredBytes':receiver['received_bytes'],
                'secondsLeft':max(0, vehicle['etaSeconds'] / self.state.get('playback_rate', 1))})
        if not observations:
            return state
        # Send the whole round at once so the kernel is not updated between per-application reports.
        self.observation_sequence = getattr(self, 'observation_sequence', 0) + 1
        batch = {'direction':'uplink' if simulator_config.direction(self.state.get('config'))=='upload' else 'downlink',
            'sequence':self.observation_sequence, 'observedUnixMs':int(time.time()*1000),
            'paused':self.state.get('status') in ['paused','deploying'], 'applications':observations}
        result = subprocess.run([str(CLIENT), '--report-observations'], input=json.dumps(batch,allow_nan=False),
            capture_output=True,text=True,timeout=30)
        if result.returncode:
            raise RuntimeError('Raw observation report failed: ' + result.stderr.strip())
        reported = with_streams(json.loads(result.stdout))
        # Show only the product result; the simulator does not create its own Deadline target.
        details = (reported.get('policy') or {}).get('deadlineDetails', {})
        self.state['deadline_reconciliation'] = {ports[a['destinationPort']]:details[a['model']]
            for a in (reported.get('policy') or {}).get('allocations', []) if a['model'] in details}
        return reported

    def tick(self):
        with self.lock:
            now = time.monotonic()
            if self.state['status']=='paused':
                self.last=now
                return
            if now-self.last_runtime>=10 and not self.runtime_busy:
                self.runtime_busy=True
                self.last_runtime=now
                def observe_runtime():
                    import runtime_observation
                    try:
                        nodes=runtime_observation.collect()
                        with self.lock:
                            if self.state['status']!='paused':self.state['runtime_nodes']=nodes
                    finally:self.runtime_busy=False
                threading.Thread(target=observe_runtime,daemon=True).start()
            if self.state['status'] == 'running':
                self.state['time'] = min(self.state.get('time_limit_seconds', self.state['duration_seconds']), self.state['time'] + now - self.last)
            self.last = now
            self.state['trace'], self.state['trace_collection'] = self.trace.snapshot()
            try:
                self.state['qos_manager'] = qos('state')
                if self.state['status'] == 'running':
                    self.state['qos_manager'] = self.report_source_demands(self.state['qos_manager'])
                if self.state['qos_manager'].get('error'):
                    raise RuntimeError(self.state['qos_manager']['error'])
                if self.state['status'] in ['running', 'paused']:
                    previous_flows = {(f['branch'], f['stream']):f for f in self.state.get('flow_comparison', [])}
                    self.state['wireless'] = wireless_capacity(simulator_config.direction(self.state.get('config')))
                    self.state['radio'] = None
                    radio_path = DIRECTORY / 'wireless.json'
                    if radio_path.exists():
                        radio = json.loads(radio_path.read_text())
                        if radio.get('run_id') == self.state['run_id']:
                            self.state['radio'] = radio
                    current = {}
                    comparisons = []
                    completed=[]
                    for branch in ['original', 'qos']:
                        values = {}
                        for stream in [a['stream'] for a in simulator_config.selected(self.state.get('config',simulator_config.defaults()))]:
                            value = json.loads((DIRECTORY / f'{branch}-{stream}.json').read_text())
                            if value.get('run_id') != self.state['run_id'] or value.get('error'):
                                raise RuntimeError(value.get('error') or 'Payload counter run mismatch')
                            key = f'{branch}-{stream}'
                            current[key] = value['received_bytes']
                            mbps = None
                            if self.state['status'] == 'paused':
                                mbps = previous_flows.get((branch, stream), {}).get('throughputMbps')
                            if self.previous_original and self.state['status'] == 'running':
                                at, old = self.previous_original
                                if current[key] < old[key]: raise RuntimeError('Payload counter reset')
                                mbps = (current[key]-old[key])*8/(now-at)/1_000_000
                            values[stream] = mbps
                            comparisons.append({'branch':branch,'stream':stream,'throughputMbps':mbps,
                                'receivedBytes':value['received_bytes']})
                            source = json.loads((DIRECTORY / f'{branch}-{stream}-source.json').read_text())
                            comparisons[-1]['offeredDemandMbps'] = source.get('offered_demand_mbps')
                            app = next(a for a in self.state.get('config',simulator_config.defaults())['applications'] if a['stream']==stream)
                            comparisons[-1].update(requiredReceiveMbps=app['requiredMbps'],level=app.get('qosLevel',simulator_config.DEFAULT_LEVELS[stream]),
                                completed=value.get('completed',False),
                                averageMbps=value['received_bytes']*8/max(.001,value.get('elapsed_seconds',0))/1000000)
                            if value.get('completed') and key not in self.state.get('completed_applications',[]):
                                completed.append((branch,stream))
                        values.update(throughput=sum(v for v in values.values() if v is not None),
                            measurement_unix_ms=int(time.time()*1000),sample_seconds=now-self.previous_original[0] if self.previous_original else None)
                        self.state[branch] = values
                    self.previous_original = (now, current)
                    self.state['flow_comparison'] = comparisons
                    for branch,stream in completed:
                        # Mark first so the next tick does not start a second teardown.
                        self.state.setdefault('completed_applications',[]).append(branch+'-'+stream)
                        self.finish_in_background(self.state['run_id'],branch,stream)
                    for key in [k for k,thread in self.finishing.items() if not thread.is_alive()]:
                        del self.finishing[key]
                    if now - self.last_stats >= 3:
                        self.state['pod_monitoring'] = network_workloads.status(self.state['run_id'])
                        # Pod count is only exact when no teardown is in progress.
                        if not self.finishing and len(self.state['pod_monitoring']['pods']) != EXTERNAL_PODS+4*len(simulator_config.selected(self.state.get('config',simulator_config.defaults())))-2*len(self.state.get('completed_applications',[])):
                            raise RuntimeError('Unexpected number of active native simulator workers')
                        self.last_stats = now
                    try:
                        self.state['vehicle'] = vehicle_state(self.state['run_id'])
                    except RuntimeError as error:
                        self.state['vehicle'] = {'error': str(error)}
                    for branch in ['original', 'qos']:
                        for stream in [a['stream'] for a in simulator_config.selected(self.state.get('config',simulator_config.defaults()))]:
                            for suffix in ['', '-source']:
                                counter = json.loads((DIRECTORY / f'{branch}-{stream}{suffix}.json').read_text())
                                if counter.get('run_id') != self.state['run_id'] or counter.get('error'):
                                    raise RuntimeError(counter.get('error') or 'Worker counter has wrong run')
                if self.state['status'] != 'stopped':
                    self.state['error'] = None
                # (a) End on actual DDS arrival at the border (ETA 0), not on the planned mean-speed clock.
                vehicle = self.state.get('vehicle') or {}
                if self.state['status'] == 'running' and not vehicle.get('error') and vehicle.get('etaSeconds') is not None \
                        and vehicle['etaSeconds'] <= 0:
                    self.state['arrived'] = True
                    self.stop('finished')
                elif self.state['status'] == 'running' and self.state['time'] >= self.state.get('time_limit_seconds', self.state['duration_seconds']):
                    # Safety bound only (slowest-speed drive time); arrival is the normal end.
                    self.stop('finished')
            except Exception as error:
                self.state['error'] = str(error)
                print('External simulator observation failed: ' + str(error), file=sys.stderr)
            self.save()


def main():
    if os.geteuid() != 0:
        raise PermissionError('External lab orchestration requires authorized root')
    manager = Manager()
    manager.trace.start()

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path != '/state':
                self.send_error(404)
                return
            self.respond(200, manager.snapshot())

        def do_POST(self):
            try:
                size = int(self.headers.get('Content-Length', '0'))
                if not 0 < size <= 4096:
                    raise ValueError('Invalid command size')
                body = json.loads(self.rfile.read(size))
                action = self.path.removeprefix('/')
                value = simulator_events.command(action if action in ['start', 'pause', 'resume', 'stop', 'reset', 'apply'] else 'unknown',
                    {}, lambda: manager.command(action, body), self.headers.get('X-Pullpiri-Parent-Correlation'),
                    self.headers.get('X-Pullpiri-Trace-Start-Unix-Ms'))
                self.respond(200, manager.snapshot())
            except Exception as error:
                self.respond(400, {'error': str(error)})

        def respond(self, status, value):
            payload = json.dumps(value).encode()
            self.send_response(status)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def log_message(self, *_):
            pass

    def observe():
        while True:
            manager.tick()
            time.sleep(.5)

    threading.Thread(target=observe, daemon=True).start()
    ThreadingHTTPServer(('127.0.0.1', 50092), Handler).serve_forever()


if __name__ == '__main__':
    main()
