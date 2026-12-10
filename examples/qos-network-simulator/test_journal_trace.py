# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import journal_trace as journal


def record(sequence, instance='process-1', cursor=None, timestamp=None):
    event = {'type': 'pullpiri.qos.event', 'schema_version': 1,
        'event_id': f'{instance}:{sequence}', 'process_instance_id': instance,
        'correlation_id': f'{instance}-op-1', 'sequence': sequence,
        'timestamp_unix_ms': timestamp or 2_000_000_000_000 + sequence,
        'monotonic_ms': sequence, 'from': 'NetworkService', 'to': 'NetworkQoS',
        'operation': 'ApplyPolicy', 'phase': 'request', 'event': 'CallStarted',
        'level': 'INFO', 'duration_ms': None, 'payload': {}}
    return {'__CURSOR': cursor or f'cursor-{instance}-{sequence}', 'MESSAGE': journal.PREFIX + json.dumps(event)}


class JournalTests(unittest.TestCase):
    def test_exact_allowlisted_command_and_non_event_filter(self):
        with patch.object(journal.subprocess, 'run') as run:
            run.return_value.returncode = 0
            run.return_value.stdout = json.dumps({'__CURSOR': 'c', 'MESSAGE': 'ordinary warning'})
            self.assertEqual(len(journal.read_journal('opaque;not-a-command', 500)), 1)
            args = run.call_args.args[0]
            self.assertEqual(args[args.index('--unit') + 1], journal.UNIT)
            self.assertIn('opaque;not-a-command', args)
            self.assertFalse(run.call_args.kwargs.get('shell', False))
        self.assertIsNone(journal.parse_event({'MESSAGE': 'ordinary warning'}))
        with self.assertRaises(ValueError):
            journal.parse_event({'MESSAGE': journal.PREFIX + '{"secret":"redacted-malformed"}'})

    def test_cursor_dedup_restart_and_scope_preserve_actual_ids(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).parent) as directory:
            batches = [
                [{'__CURSOR': 'baseline', 'MESSAGE': 'ordinary'}],
                [record(1), record(2), record(2, cursor='duplicate-cursor')],
                [record(3), record(1, 'process-2')],
            ]
            trace = journal.JournalTrace(directory, lambda *_: batches.pop(0), sources=('qos',))
            trace.scope_ms = 1
            trace.poll()
            trace.poll()
            self.assertEqual(len(trace.events), 2)
            resumed = journal.JournalTrace(directory, lambda *_: batches.pop(0), sources=('qos',))
            resumed.poll()
            self.assertEqual(len(resumed.events), 4)
            self.assertEqual(resumed.cursor, 'cursor-process-2-1')
            self.assertTrue(any(n['code'] == 'controller_restart' for n in resumed.notices))
            with patch.object(journal.time, 'time', return_value=2_000_000_000.010):
                resumed.begin_scope(None)
            self.assertEqual(resumed.snapshot()[0], [])
            # Time-based scope filtering never changes core correlation/instance IDs.
            resumed.scope_ms = 2_000_000_000_003
            selected, _ = resumed.snapshot()
            self.assertEqual(selected[0]['event_id'], 'process-1:3')
            self.assertEqual(selected[0]['correlation_id'], 'process-1-op-1')

    def test_malformed_gap_retention_and_rotation_are_explicit_not_fake_events(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).parent) as directory:
            batches = [[{'__CURSOR': 'baseline', 'MESSAGE': 'plain'}],
                       [record(1), {'__CURSOR': 'bad', 'MESSAGE': journal.PREFIX + '{invalid'}],
                       [record(4), record(5), record(6)]]
            with patch.object(journal, 'LIMIT', 3):
                trace = journal.JournalTrace(directory, lambda *_: batches.pop(0), sources=('qos',))
                trace.scope_ms = 1
                for _ in range(3):
                    trace.poll()
                events, status = trace.snapshot()
                self.assertEqual(len(events), 3)
                self.assertEqual(status['evicted_events'], 1)
                self.assertTrue(any(n['code'] == 'malformed_event' for n in status['notices']))
                self.assertTrue(any(n['code'] == 'journal_gap' for n in status['notices']))
                self.assertTrue(all(e['kind'] == 'ACTUAL' for e in events))
                trace.reader = lambda *_: (_ for _ in ()).throw(RuntimeError('cursor unavailable'))
                trace.poll()
                self.assertIsNotNone(trace.snapshot()[1]['error'])
                self.assertIsNone(trace.cursor)
                self.assertEqual(len(trace.events), 3)
                trace.reader = lambda *_: [{'__CURSOR': 'new-baseline', 'MESSAGE': 'plain'}]
                trace.poll()
                self.assertIsNone(trace.snapshot()[1]['error'])
                self.assertTrue(any(n['code'] == 'journal_gap' for n in trace.notices))

    def test_fixed_sources_have_independent_cursors_ids_and_errors(self):
        def source_record(source, sequence):
            config = journal.PRODUCERS[source]
            base = record(sequence, instance=source + '-instance')
            event = json.loads(base['MESSAGE'][len(journal.PREFIX):])
            event.update(type=config['type'], **{'from': sorted(config['modules'])[0], 'to': sorted(config['modules'])[0]})
            base['MESSAGE'] = config['prefix'] + json.dumps(event)
            return base
        with tempfile.TemporaryDirectory(dir=Path(__file__).parent) as directory:
            calls = {}
            def reader(cursor, lines, source, _since):
                calls[source] = calls.get(source, 0) + 1
                if calls[source] == 1:
                    return [{'__CURSOR': source + '-baseline', 'MESSAGE': 'plain'}]
                return [source_record(source, 1)]
            trace = journal.JournalTrace(directory, reader)
            trace.scope_ms = 1
            trace.poll();trace.poll();trace.poll()
            # LogService lines are plain text, not structured JSON, so they are covered by their own test.
            structured = [s for s in trace.sources if s != 'logservice']
            self.assertEqual(len(trace.events), len(structured))
            self.assertEqual({e['producer'] for e in trace.events}, set(structured))
            self.assertEqual(len(set(trace.cursors.values())), len(trace.sources))
            replay = journal.JournalTrace(directory, reader)
            replay.poll()
            self.assertEqual(len(replay.events), len(structured))
            with patch.object(journal.subprocess, 'run') as run:
                run.return_value.returncode = 0;run.return_value.stdout = ''
                journal.read_journal(None, 1, 'web')
                args = run.call_args.args[0]
                self.assertIn('_SYSTEMD_USER_UNIT=pullpiri-qos-web.service', args)
                self.assertTrue(any(a.startswith('_UID=') for a in args))
                journal.read_journal(None, 1, 'native-apiserver')
                self.assertIn('CONTAINER_NAME=pullpiri-apiserver', run.call_args.args[0])
                journal.read_journal(None, 1, 'native-qosnetworkmanager')
                self.assertIn('CONTAINER_NAME=pullpiri-qosnetworkmanager', run.call_args.args[0])
            events, metadata = trace.snapshot()
            self.assertEqual(len(events), len(structured))
            self.assertEqual(metadata['producers']['native-apiserver']['container'], 'pullpiri-apiserver')
            self.assertEqual(metadata['producers']['native-qosnetworkmanager']['container'], 'pullpiri-qosnetworkmanager')
            with self.assertRaises(ValueError):
                journal.JournalTrace(directory, sources=('unrelated.service',))

    def test_existing_container_logs_are_redacted_node_activity_not_rpc(self):
        record={'MESSAGE':'trigger_action scenario: private-secret',
                '__CURSOR':'log-cursor-1','__REALTIME_TIMESTAMP':'2000000000000001'}
        event=journal.parse_event(record,'native-actioncontroller')
        self.assertEqual(event['kind'],'LOG_ACTIVITY')
        self.assertEqual(event['from'],event['to'])
        self.assertEqual(event['from'],'ActionController')
        self.assertNotIn('correlation_id',event)
        self.assertNotIn('private-secret',json.dumps(event))
        self.assertIsNone(journal.parse_event(record,'simulator'))
        self.assertIsNone(journal.parse_event({'MESSAGE':'plain'},'native-actioncontroller'))
        with tempfile.TemporaryDirectory() as directory:
            batches=[[dict(record,__CURSOR='baseline')],
                [dict(record,__CURSOR='log-2',__REALTIME_TIMESTAMP='2000000000000002'),
                 dict(record,__CURSOR='log-3',__REALTIME_TIMESTAMP='2000000000000003')],[]]
            trace=journal.JournalTrace(directory,lambda *_:batches.pop(0),sources=('native-actioncontroller',))
            trace.scope_ms=1
            trace.poll();self.assertEqual(len(trace.events),0)
            trace.poll();self.assertEqual(len(trace.events),1,'Coalesce log batches per container')
            replay=journal.JournalTrace(directory,lambda *_:[],sources=('native-actioncontroller',))
            self.assertEqual(len(replay.events),1)
            self.assertEqual(replay.events[0]['event_id'],trace.events[0]['event_id'])
            replay.poll();self.assertEqual(len(replay.events),1)
            self.assertFalse(any(n['code']=='journal_gap' for n in trace.notices))

    def test_logservice_tags_light_supporting_services_without_keeping_messages(self):
        sep = '\u2502'
        def line(tag, cursor, message='secret application text'):
            return {'__CURSOR': cursor, '__REALTIME_TIMESTAMP': '2000000000000001',
                    'MESSAGE': f'2026-12-10 02:10:29.155  {sep} D  {sep} {tag:<30} {sep} {message}'}
        events = journal.parse_event(line('statemanager', 'c1'), 'logservice')
        self.assertEqual({e['from'] for e in events}, {'LogService', 'StateManager'})
        self.assertTrue(all(e['kind'] == 'LOG_ACTIVITY' and e['payload'] == {'container': 'pullpiri-logservice', 'messageRedacted': True} for e in events))
        self.assertNotIn('secret', json.dumps(events))
        # Other services' logs still show LogService itself; unknown tags and malformed lines add nothing extra.
        self.assertEqual({e['from'] for e in journal.parse_event(line('apiserver', 'c2'), 'logservice')}, {'LogService'})
        self.assertEqual({e['from'] for e in journal.parse_event(line('monitoringserver', 'c3'), 'logservice')}, {'LogService', 'MonitoringServer'})
        self.assertIsNone(journal.parse_event({'__CURSOR': 'c4', '__REALTIME_TIMESTAMP': '2000000000000001', 'MESSAGE': 'no separators'}, 'logservice'))
        with patch.object(journal.subprocess, 'run') as run:
            run.return_value.returncode = 0; run.return_value.stdout = ''
            journal.read_journal(None, 1, 'logservice')
            self.assertIn('CONTAINER_NAME=pullpiri-logservice', run.call_args.args[0])

    def test_qos_result_log_lines_become_call_pairs(self):
        record={'MESSAGE':'2026-12-03 01:00:00.000  │ I  │ actioncontroller │ QoS RegisterModel ok: ppq-1-qos-x-receive',
                '__CURSOR':'c1','__REALTIME_TIMESTAMP':'2000000000000001'}
        request,reply=journal.parse_event(record,'native-actioncontroller')
        self.assertEqual((request['from'],request['to'],request['operation'],request['phase']),('ActionController','QosNetworkManager','RegisterModel','request'))
        self.assertEqual((reply['phase'],reply['level']),('return','OK'))
        self.assertNotIn('ppq-1',json.dumps([request,reply]))
        failed=journal.parse_event(dict(record,MESSAGE='QoS ApplyNetworkClasses failed: boom',__CURSOR='c2'),'native-qosnetworkmanager')
        self.assertEqual((failed[1]['from'],failed[1]['to'],failed[1]['phase']),('Kernel','QosNetworkManager','error'))
        self.assertEqual(journal.parse_event(dict(record,MESSAGE='ordinary log'),'native-actioncontroller')['kind'],'LOG_ACTIVITY')
        with tempfile.TemporaryDirectory() as directory:
            batches=[[dict(record,__CURSOR='baseline')],[dict(record,__CURSOR='c3',__REALTIME_TIMESTAMP='2000000000000003')],[]]
            trace=journal.JournalTrace(directory,lambda *_:batches.pop(0),sources=('native-actioncontroller',))
            trace.scope_ms=1
            trace.poll();trace.poll()
            self.assertEqual([e['phase'] for e in trace.events],['request','return'])


if __name__ == '__main__':
    unittest.main()
