# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Offered demand bridge regressions; no native services are started."""
import json
from pathlib import Path
import tempfile
import time
import unittest
from types import SimpleNamespace
from unittest.mock import patch
import simulator_control


class DemandReportingTests(unittest.TestCase):
    # 목표 계산 대신 원본 수요와 진행량을 회차별로 일괄 보고하는지 확인한다.
    def test_source_target_is_reported_once_and_zero_can_recover(self):
        manager = simulator_control.Manager.__new__(simulator_control.Manager)
        manager.state = {'run_id': 'run','status':'running','duration_seconds':300,'time':10,'playback_rate':10}
        manager.reported_demands = {}
        state = {'policy': {'allocations': [{'model': 'location', 'destinationPort': 23101}]}}
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            source = directory / 'qos-ad-source.json'
            # 원본 수신 진행량이 없는 보고는 실패하도록 실제 fixture를 함께 제공한다.
            (directory/'qos-ad.json').write_text(json.dumps({'run_id':'run','received_bytes':1234}))
            # DDS로 받은 실제 주행 ETA 2900초는 x10 재생에서 290초가 된다.
            (directory/'vehicle-receiver.json').write_text(json.dumps({'run_id':'run','speedKmh':120.0,
                'etaSeconds':2900.0,'etaRxUnixMs':int(time.time()*1000)+60000}))
            def demand(value):
                source.write_text(json.dumps({'run_id': 'run', 'offered_demand_mbps': value,
                                              'sent_bytes': 0, 'received_bytes': 0}))
            with patch.object(simulator_control, 'DIRECTORY', directory), patch.object(
                    simulator_control.subprocess, 'run', return_value=SimpleNamespace(returncode=0,stdout=json.dumps(state),stderr='')) as execute:
                demand(10)
                manager.report_source_demands(state)
                manager.report_source_demands(state)
                # 값이 같아도 관측 시각을 갱신하며 계산된 Mbps가 아닌 원본 값을 보낸다.
                self.assertEqual(execute.call_count, 2)
                self.assertEqual(execute.call_args.args[0][1:], ['--report-observations'])
                batch=json.loads(execute.call_args.kwargs['input'])
                self.assertEqual(batch['sequence'],2)
                self.assertEqual(batch['applications'],[{'modelId':'location','offeredMbps':10,'deliveredBytes':1234,'secondsLeft':290}])
                demand(0)
                manager.report_source_demands(state)
                demand(10)
                manager.report_source_demands(state)
                # 0 공급과 회복도 한 회차의 원본 보고로 전달한다.
                self.assertEqual(execute.call_count, 4)
                source.write_text(json.dumps({'run_id': 'old', 'offered_demand_mbps': 10}))
                with self.assertRaisesRegex(RuntimeError, 'run mismatch'):
                    manager.report_source_demands(state)

    def test_vehicle_eta_requires_matching_run_and_fresh_sample(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp); path = directory/'vehicle-receiver.json'
            with patch.object(simulator_control, 'DIRECTORY', directory):
                with self.assertRaisesRegex(RuntimeError, 'missing'):
                    simulator_control.vehicle_state('run', 10_000)
                path.write_text(json.dumps({'run_id':'run','etaSeconds':None,'etaRxUnixMs':None}))
                with self.assertRaisesRegex(RuntimeError, 'not yet received'):
                    simulator_control.vehicle_state('run', 10_000)
                path.write_text(json.dumps({'run_id':'run','etaSeconds':300.0,'etaRxUnixMs':10_000}))
                self.assertEqual(simulator_control.vehicle_state('run', 15_000)['etaSeconds'], 300.0)
                with self.assertRaisesRegex(RuntimeError, 'stale'):
                    simulator_control.vehicle_state('run', 15_001)
                with self.assertRaisesRegex(RuntimeError, 'run mismatch'):
                    simulator_control.vehicle_state('other', 10_000)


if __name__ == '__main__':
    unittest.main()