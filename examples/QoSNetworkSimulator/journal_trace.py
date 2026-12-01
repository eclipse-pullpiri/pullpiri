# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""One bounded collector, with independent cursors for three exact journal sources."""
from collections import deque
from datetime import datetime, timezone
import json
import hashlib
from pathlib import Path
import re
import subprocess
import threading
import time
from worker_control import write_json

UNIT = 'pullpiri-qosnetworkmanager.service'
PREFIX = 'PULLPIRI_QOS_EVENT '
PRODUCERS = {
    'qos': {'unit': UNIT, 'prefix': PREFIX, 'type': 'pullpiri.qos.event',
            'modules': {'NetworkService', 'NetworkQoS', 'NetworkPolicyExecutor'}},
    'demo': {'unit': 'pullpiri-demo-control.service', 'prefix': 'PULLPIRI_DEMO_EVENT ',
             'type': 'pullpiri.demo.event', 'modules': {'DemoControl', 'NetworkClient', 'ArtifactAPI', 'ExternalSimulator', 'RuntimeWorkers'}},
    'web': {'unit': 'pullpiri-qos-web.service', 'prefix': 'PULLPIRI_WEB_EVENT ',
            'type': 'pullpiri.web.event', 'modules': {'HttpClient', 'WebServer', 'DemoControl'}},
}
LIMIT, BATCH = 1000, 500
NATIVE_MODULES={'APIServer','FilterGateway','ActionController','PolicyManager','QosNetworkManager','NodeAgent','Kernel'}
CONTAINER_MODULES={'apiserver':'APIServer','filtergateway':'FilterGateway',
                   'actioncontroller':'ActionController','qosnetworkmanager':'QosNetworkManager'}
for name in ['apiserver','filtergateway','actioncontroller','qosnetworkmanager']:
    PRODUCERS['native-'+name]={'container':'pullpiri-'+name,'prefix':'PULLPIRI_NATIVE_EVENT ',
        'type':'pullpiri.native.event','modules':NATIVE_MODULES}


def read_journal(cursor, lines, producer='qos', since_ms=None):
    source = PRODUCERS[producer]
    args = ['journalctl', '--output=json', '--no-pager', '--quiet', '--lines', str(lines)]
    if source.get('container'):
        args += ['CONTAINER_NAME='+source['container']]
    elif producer == 'web':
        args += ['_SYSTEMD_USER_UNIT=' + source['unit'],
                 '_UID=' + str(Path(__file__).resolve().parent.stat().st_uid)]
    else:
        args += ['--unit', source['unit']]
    if cursor:
        args += ['--after-cursor', cursor]
    elif since_ms is not None:
        args += ['--since', '@' + str(since_ms / 1000)]
    result = subprocess.run(args, capture_output=True, text=True, timeout=5)
    if result.returncode:
        raise RuntimeError(f'Journal read failed (exit {result.returncode})')
    if len(result.stdout) > 8 * 1024 * 1024:
        raise RuntimeError('Journal batch exceeds bounded output limit')
    records = []
    for line in result.stdout.splitlines():
        record = json.loads(line)
        if not isinstance(record, dict) or not isinstance(record.get('__CURSOR'), str):
            raise ValueError('Malformed journal envelope')
        records.append(record)
    return records


def parse_event(record, producer='qos'):
    source = PRODUCERS[producer]
    message = record.get('MESSAGE')
    if not isinstance(message, str):
        return None
    if not message.startswith(source['prefix']):
        return parse_log_activity(record, producer)
    if len(message) > 8192:
        raise ValueError('Structured event exceeds size limit')
    value = json.loads(message[len(source['prefix']):],
        parse_constant=lambda _: (_ for _ in ()).throw(ValueError('Nonfinite JSON value')))
    if not isinstance(value, dict) or value.get('type') != source['type'] or value.get('schema_version') != 1:
        raise ValueError('Unsupported structured event schema')
    for field in ['event_id', 'process_instance_id', 'correlation_id', 'operation', 'event']:
        if not isinstance(value.get(field), str) or not re.fullmatch(r'[A-Za-z0-9:_-]{1,160}', value[field]):
            raise ValueError('Invalid event identifier')
    parent = value.get('parent_correlation_id')
    if parent is not None and (not isinstance(parent, str) or not re.fullmatch(r'[A-Za-z0-9:_-]{1,160}', parent)):
        raise ValueError('Invalid parent correlation identifier')
    for field in ['sequence', 'timestamp_unix_ms', 'monotonic_ms']:
        if type(value.get(field)) is not int or value[field] < (1 if field != 'monotonic_ms' else 0):
            raise ValueError('Invalid event time/order')
    if value.get('from') not in source['modules'] or value.get('to') not in source['modules']:
        raise ValueError('Unknown producer module')
    if value.get('phase') not in ['request', 'return', 'error', 'observation', 'decision']:
        raise ValueError('Unknown event phase')
    if value.get('level') not in ['INFO', 'OK', 'ERROR'] or not isinstance(value.get('payload'), dict):
        raise ValueError('Invalid event status/payload')
    duration = value.get('duration_ms')
    if duration is not None and (type(duration) not in [int, float] or duration < 0):
        raise ValueError('Invalid event duration')
    fields = ['event_id', 'process_instance_id', 'correlation_id', 'sequence', 'timestamp_unix_ms',
              'monotonic_ms', 'from', 'to', 'operation', 'phase', 'event', 'level', 'duration_ms', 'payload']
    event = {field: value[field] for field in fields}
    event.update(producer=producer, parent_correlation_id=parent, id=value['event_id'],
        cycle=value['correlation_id'], kind='ACTUAL', transport='journal · actual internal call log',
        timestamp_utc=datetime.fromtimestamp(value['timestamp_unix_ms'] / 1000, timezone.utc).isoformat(timespec='milliseconds'))
    return event


def parse_log_activity(record, producer):
    """Podman journald log activity, NOT an inferred RPC or success result.

    Container names are selected by the fixed journal query. Never retain raw
    messages: ordinary logs may include application YAML, addresses or secrets.
    Journal cursor/time identify observations; they are not native correlations.
    """
    name = PRODUCERS[producer].get('container', '').removeprefix('pullpiri-')
    if name not in CONTAINER_MODULES:
        return None
    message = record.get('MESSAGE', '')
    if not message.strip() or message.startswith('PULLPIRI_'):
        return None
    cursor, stamp = record.get('__CURSOR'), record.get('__REALTIME_TIMESTAMP')
    if not isinstance(cursor, str) or not isinstance(stamp, str) or not stamp.isdigit():
        return None
    micros = int(stamp)
    if not 0 < micros <= 9_007_199_254_740_991:
        return None
    module = CONTAINER_MODULES[name]
    identifier = 'log-' + hashlib.sha256(cursor.encode()).hexdigest()[:24]
    return dict(id=identifier, event_id=identifier, journal_cursor=cursor, process_instance_id='log-'+name,
        sequence=micros, timestamp_unix_ms=micros//1000,
        producer=producer, kind='LOG_ACTIVITY', transport='podman log · journald',
        **{'from':module,'to':module}, operation='ContainerLogActivity',
        phase='observation', event='LogObserved', level='INFO', duration_ms=None,
        payload={'container':PRODUCERS[producer]['container'], 'messageRedacted':True},
        timestamp_utc=datetime.fromtimestamp(micros/1_000_000,timezone.utc).isoformat(timespec='milliseconds'))


class JournalTrace:
    def __init__(self, directory, reader=read_journal, sources=('qos', 'demo', 'web', 'native-apiserver', 'native-filtergateway', 'native-actioncontroller', 'native-qosnetworkmanager')):
        if not sources or any(source not in PRODUCERS for source in sources):
            raise ValueError('Collector sources must be exactly allowlisted')
        self.path = Path(directory) / 'trace-journal-state.json'
        self.reader, self.sources = reader, sources
        self.lock = threading.RLock()
        self.events = deque(maxlen=LIMIT)
        self.cursors = {source: None for source in sources}
        self.baseline_ms = {source: None for source in sources}
        self.sequences, self.instances, self.errors, self.last_reads = {}, {}, {}, {}
        self.scope_ms, self.scope_run = int(time.time() * 1000), None
        self.notices = deque(maxlen=10)
        self.error, self.dropped, self.last_read_ms, self.started = None, 0, None, False
        if self.path.exists():
            try:
                saved = json.loads(self.path.read_text())
                cursors = saved.get('cursors', {'qos': saved.get('cursor')})
                for source in sources:
                    cursor = cursors.get(source)
                    if cursor is not None and (not isinstance(cursor, str) or len(cursor) > 2048):
                        raise ValueError('Invalid saved cursor')
                    self.cursors[source] = cursor
                    self.baseline_ms[source] = saved.get('baseline_ms', {}).get(source)
                if not isinstance(saved['events'], list) or len(saved['events']) > LIMIT:
                    raise ValueError('Invalid saved retention')
                for event in saved['events']:
                    producer = event.get('producer', 'qos')
                    if producer not in sources:
                        continue
                    config = PRODUCERS[producer]
                    if event.get('kind')=='LOG_ACTIVITY':
                        # Rebuild retained observations from their journal identity;
                        # do not accept arbitrary modules/payload from a checkpoint.
                        activity=parse_log_activity({'MESSAGE':'redacted',
                            '__CURSOR':event['journal_cursor'],
                            '__REALTIME_TIMESTAMP':str(event['sequence'])},producer)
                        if activity:self.events.append(activity)
                        continue
                    self.events.append(parse_event({'MESSAGE': config['prefix'] + json.dumps({
                        **event, 'type': config['type'], 'schema_version': 1})}, producer))
                self.scope_ms, self.scope_run = int(saved['scope_ms']), saved['scope_run']
                self.sequences = {(key if '|' in key else 'qos|' + key): int(value)
                                  for key, value in saved['sequences'].items()}
                self.instances = saved.get('instances', {'qos': saved.get('instance')})
                self.dropped = int(saved.get('dropped', 0))
                self.notices.extend(saved.get('notices', [])[-10:])
            except (OSError, ValueError, KeyError, TypeError, AttributeError):
                self.events.clear()
                self.cursors = dict.fromkeys(sources)
                self.notice('checkpoint_invalid', 'Invalid retained trace checkpoint; establishing a fresh baseline')

    @property
    def cursor(self):
        return self.cursors.get('qos')

    def notice(self, code, message, producer=None):
        if self.notices and all(self.notices[-1].get(k) == v for k, v in
                                [('code', code), ('message', message), ('producer', producer)]):
            self.notices[-1]['repeats'] = self.notices[-1].get('repeats', 1) + 1
            return
        self.notices.append({'kind': 'COLLECTOR', 'code': code, 'message': message,
                             'producer': producer, 'timestamp_unix_ms': int(time.time() * 1000)})

    def persist(self):
        write_json(self.path, {'cursors': self.cursors, 'baseline_ms': self.baseline_ms, 'events': list(self.events),
            'sequences': self.sequences, 'instances': self.instances, 'scope_ms': self.scope_ms,
            'scope_run': self.scope_run, 'dropped': self.dropped, 'notices': list(self.notices)})

    def begin_scope(self, run, started_ms=None):
        with self.lock:
            self.scope_ms, self.scope_run = started_ms if started_ms is not None else int(time.time() * 1000), run
            try:
                self.persist()
            except OSError:
                self.error = 'Trace checkpoint write failed; control is independent'
                self.notice('checkpoint_write_failed', self.error)

    def remember(self, event, producer):
        instance, sequence = event['process_instance_id'], event['sequence']
        key = producer + '|' + instance
        previous = self.sequences.get(key)
        if previous is not None:
            if sequence <= previous:
                return False
            if event['kind']!='LOG_ACTIVITY' and sequence > previous + 1:
                self.notice('journal_gap', f'Event sequence gap: {previous + 1}..{sequence - 1}', producer)
        if event['kind']!='LOG_ACTIVITY' and self.instances.get(producer) and self.instances[producer] != instance:
            self.notice('controller_restart', 'Producer process instance changed; correlations stay distinct', producer)
        if event['kind']!='LOG_ACTIVITY':self.instances[producer] = instance
        self.sequences[key] = sequence
        if len(self.sequences) > 96:
            self.sequences.pop(next(iter(self.sequences)))
        return True

    def poll(self):
        with self.lock:
            pending = list(self.events)
            for producer in self.sources:
                try:
                    baseline = self.cursors[producer] is None and self.baseline_ms[producer] is None
                    records = self.reader(self.cursors[producer], 1 if baseline else BATCH,
                                          producer, self.baseline_ms[producer])
                    self.last_reads[producer] = int(time.time() * 1000)
                    if baseline:
                        if records:
                            self.cursors[producer] = records[-1]['__CURSOR']
                            try:
                                anchor = parse_event(records[-1], producer)
                                if anchor:
                                    self.remember(anchor, producer)
                            except (ValueError, KeyError, TypeError, OverflowError, OSError):
                                self.notice('malformed_event', 'Malformed baseline record rejected (contents redacted)', producer)
                        else:
                            self.baseline_ms[producer] = int(time.time() * 1000)
                        self.notice('fresh_baseline', 'Trace starts at this source baseline; older logs are not replayed', producer)
                    else:
                        latest_activity = None
                        for record in records:
                            if record['__CURSOR'] == self.cursors[producer]:
                                continue
                            try:
                                event = parse_event(record, producer)
                            except (ValueError, KeyError, TypeError, OverflowError, OSError):
                                self.notice('malformed_event', 'Malformed structured record rejected (contents redacted)', producer)
                                event = None
                            self.cursors[producer] = record['__CURSOR']
                            if event and self.remember(event, producer):
                                if event['kind']=='LOG_ACTIVITY':latest_activity=event
                                else:pending.append(event)
                        if latest_activity:pending.append(latest_activity)
                        if len(records) == BATCH:
                            self.notice('batch_limit', 'Journal batch limit reached; unread history may be truncated', producer)
                    self.errors.pop(producer, None)
                except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
                    self.errors[producer] = 'Journal collection failed; control is independent'
                    self.notice('journal_read_failed', self.errors[producer], producer)
                    if self.cursors[producer] is not None and isinstance(error, RuntimeError):
                        self.notice('journal_gap', 'Unreadable journal cursor; fresh source baseline required', producer)
                        self.cursors[producer], self.baseline_ms[producer] = None, None
            pending.sort(key=lambda event: (event['timestamp_unix_ms'], event['producer'], event['sequence']))
            self.dropped += max(0, len(pending) - LIMIT)
            self.events = deque(pending[-LIMIT:], maxlen=LIMIT)
            self.error = '; '.join(f'{source}: {message}' for source, message in self.errors.items()) or None
            self.last_read_ms = max(self.last_reads.values(), default=None)
            try:
                self.persist()
            except OSError:
                self.error = 'Trace checkpoint write failed; control is independent'
                self.notice('checkpoint_write_failed', self.error)

    def snapshot(self):
        with self.lock:
            events = [{**event, 'time': round((event['timestamp_unix_ms'] - self.scope_ms) / 1000, 3)}
                      for event in self.events if event['timestamp_unix_ms'] >= self.scope_ms]
            return events, {'source': 'journal · actual internal call log', 'unit': UNIT,
                'error': self.error, 'last_read_unix_ms': self.last_read_ms,
                'scope_start_unix_ms': self.scope_ms, 'scope_run_id': self.scope_run,
                'retained_events': len(self.events), 'retention_limit': LIMIT, 'evicted_events': self.dropped,
                'process_instance_id': self.instances.get('qos'), 'notices': list(self.notices),
                'producers': {source: {'unit': PRODUCERS[source].get('unit'), 'container': PRODUCERS[source].get('container'), 'instance_id': self.instances.get(source),
                                      'error': self.errors.get(source), 'last_read_unix_ms': self.last_reads.get(source)}
                              for source in self.sources}}

    def start(self):
        with self.lock:
            if self.started:
                raise RuntimeError('Journal collector is already started')
            self.started = True
        def follow():
            while True:
                self.poll()
                time.sleep(1)
        threading.Thread(target=follow, name='qos-journal-collector', daemon=True).start()
