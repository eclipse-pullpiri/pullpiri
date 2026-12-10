# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
import unittest
import tempfile
from pathlib import Path
from unittest.mock import patch
import yaml
import qos_policy
import wireless_network_simulator as simulator
from simulator_control import validate_start
import simulator_control

class PolicyTests(unittest.TestCase):
    def test_all_coverage_combinations_and_selected_radio_intervals(self):
        import itertools
        import simulator_config
        randomizer=unittest.mock.Mock()
        randomizer.randint.side_effect=lambda low,high:low
        for coverage in itertools.product(['4G','5G'],repeat=4):
            config=simulator_config.defaults();config['wirelessCoverage']=list(coverage)
            config['radios']['4G']['seconds']=2
            config['radios']['5G']['seconds']=5
            for rate in [1,5,10]:
                seconds=simulator_config.duration(config,rate)
                wireless=simulator_config.wireless(simulator_config.validate(config),seconds,rate)
                for slot,radio in enumerate(coverage):
                    entry=slot*seconds/4
                    for elapsed in [entry,entry+seconds/4-.001]:
                        actual,low,capacity=simulator.radio_segment(elapsed,wireless,rate,randomizer)
                        self.assertEqual((actual,low,capacity),(slot,radio=='4G',8 if radio=='4G' else 50))
                    interval=config['radios'][radio]['seconds']
                    self.assertEqual(simulator.radio_update_key(entry,wireless,rate),(slot,0))
                    self.assertEqual(simulator.radio_update_key(entry+interval,wireless,rate),(slot,1))

    def test_capacity_updates_both_radios_every_three_seconds(self):
        config = qos_policy.wireless()
        self.assertEqual(simulator.radio_update_key(0, config, 1), (0,0))
        self.assertEqual(simulator.radio_update_key(2.99, config, 1), (0,0))
        self.assertEqual(simulator.radio_update_key(3, config, 1), (0,1))
        self.assertEqual(simulator.radio_update_key(6, config, 1), (0,2))
        self.assertEqual(simulator.radio_update_key(7.49, config, 10), (0,2))
        self.assertEqual(simulator.radio_update_key(7.5, config, 10), (1,0))
        for rate in [1,5,10]:
            entry = 75 / rate
            self.assertEqual(simulator.radio_update_key(entry, config, rate), (1,0))
            self.assertEqual(simulator.radio_update_key(entry+.99, config, rate), (1,0))
            self.assertEqual(simulator.radio_update_key(entry+1, config, rate), (1,0))
            self.assertEqual(simulator.radio_update_key(entry+2, config, rate), (1,0))
            self.assertEqual(simulator.radio_update_key(entry+3, config, rate), (1,1))
            entry = 150 / rate
            self.assertEqual(simulator.radio_update_key(entry, config, rate), (2,0))
            self.assertEqual(simulator.radio_update_key(entry+2.99, config, rate), (2,0))
            self.assertEqual(simulator.radio_update_key(entry+3, config, rate), (2,1))

    def test_old_run_scalar_interval_uses_new_radio_specific_schedule(self):
        config = {**qos_policy.wireless(), 'update_seconds':3}
        self.assertEqual(simulator.radio_update_key(76, config, 1), (1,0))

    def test_four_equal_radio_segments_at_all_playback_rates(self):
        config = qos_policy.wireless()
        self.assertEqual(config['high_percent'], [50, 100])
        self.assertEqual(config['low_percent'], [8, 25])
        for rate in [1, 5, 10]:
            randomizer = unittest.mock.Mock()
            randomizer.randint.side_effect = lambda low, high: low
            for index in range(4):
                slot, low, capacity = simulator.radio_segment(index * 75 / rate, config, rate, randomizer)
                self.assertEqual(slot, index)
                self.assertEqual(low, index % 2 == 1)
                self.assertEqual(capacity, 8 if low else 50)
            self.assertEqual(simulator.radio_segment(330 / rate, config, rate, randomizer)[0], 3)
            randomizer.randint.side_effect = lambda low, high: high
            self.assertEqual(simulator.radio_segment(0, config, rate, randomizer)[2], 100)
            self.assertEqual(simulator.radio_segment(75 / rate, config, rate, randomizer)[2], 25)

    def test_zero_radio_disconnect_and_recovery(self):
        with patch.object(simulator, 'tc', return_value='qdisc tbf 1: root') as tc:
            simulator.apply_radio(0, 3.0, 5)
            simulator.apply_radio(50, 3.0, 5)
        plans = [' '.join(map(str, call.args)) for call in tc.call_args_list]
        self.assertTrue(any('rate 1kbit' in line for line in plans))
        self.assertTrue(any('loss random 100%' in line for line in plans))
        self.assertTrue(any('rate 50mbit' in line for line in plans))
        self.assertTrue(any('loss random 3.0%' in line for line in plans))

    def test_configured_per_radio_reaches_netem(self):
        import simulator_config
        config=simulator_config.defaults()
        config['radios']['4G']['perPercent']=7.5;config['radios']['5G']['perPercent']=1.5
        wireless=simulator_config.wireless(simulator_config.validate(config),300,1)
        self.assertEqual(simulator.radio_loss(wireless,'4G'),7.5)
        self.assertEqual(simulator.radio_loss(wireless,'5G'),1.5)
        self.assertEqual(simulator.radio_loss({'loss_percent':3.0},'4G'),3.0)
        with patch.object(simulator, 'tc', return_value='qdisc tbf 1: root') as tc:
            simulator.apply_radio(50,simulator.radio_loss(wireless,'4G'),wireless['one_way_delay_ms'])
        plans=[' '.join(map(str,call.args)) for call in tc.call_args_list]
        self.assertEqual(sum('loss random 7.5%' in line for line in plans),2)

    def test_zero_radio_readback_reports_no_capacity(self):
        with patch.object(simulator_control, 'execute', return_value=
            'qdisc tbf 1: root rate 1Kbit\nqdisc netem 10: parent 1:1 loss 100%'):
            self.assertEqual(simulator_control.wireless_capacity(),
                {'original_configured_mbps':0.0,'qos_configured_mbps':0.0})

    def test_simulator_only_owns_wireless_tbf_netem(self):
        with patch.object(simulator, 'tc', return_value='qdisc noqueue 0: root') as tc:
            simulator.apply_radio(23, 3.0, 5)
        plans = [' '.join(map(str, call.args)) for call in tc.call_args_list]
        self.assertTrue(any('tbf rate 23mbit' in line for line in plans))
        self.assertTrue(any('loss random 3.0%' in line for line in plans))
        self.assertFalse(any('htb' in line or 'class' in line for line in plans))
        self.assertTrue(any('radio_o' in line for line in plans))
        self.assertTrue(any('radio_r' in line for line in plans))
        self.assertFalse(any('sfq' in line for line in plans))

    def test_new_run_resets_only_owned_wireless_queues(self):
        with patch.object(simulator, 'tc', side_effect=['qdisc tbf 1: root', '', 'qdisc netem 0: root', '',
            'qdisc noqueue 0: root', 'qdisc noqueue 0: root']) as tc:
            simulator.reset_radio_queues()
        deleted = [call.args for call in tc.call_args_list if call.args[:2] == ('qdisc','del')]
        self.assertEqual(deleted, [('qdisc','del','dev','radio_o','root'),('qdisc','del','dev','source_o','root')])
        with patch.object(simulator, 'tc', return_value='qdisc htb ab: root'):
            with self.assertRaisesRegex(RuntimeError, 'Non-owned'):
                simulator.reset_radio_queues()

    def test_duplicate_fields_are_errors_and_configuration_is_separate(self):
        with self.assertRaisesRegex(ValueError, 'Duplicate'):
            yaml.load('allocation: {value: 1, value: 2}', Loader=qos_policy.StrictLoader)
        self.assertNotIn('allocation', qos_policy.wireless())

    def test_actual_map_goal_and_time_only_playback_validation(self):
        for rate in [1, 5, 10]:
            total, actual_rate, _, _ = validate_start({'totalBytes': 7_000_000, 'playbackRate': rate})
            self.assertEqual(total, 7_000_000)
            self.assertEqual(300 // actual_rate, {1: 300, 5: 60, 10: 30}[rate])
        for size in [0, 7_500_000, 1_000_000_000_001, float('nan'), True]:
            with self.assertRaises(ValueError):
                validate_start({'totalBytes': size})
        for cap in [1, 100]:
            self.assertEqual(validate_start({'capacityMbps': cap})[3], cap)
        for cap in [0, 101]:
            with self.assertRaises(ValueError):
                validate_start({'capacityMbps': cap})

    def test_idle_does_not_generate_old_verified_events_and_start_errors_persist(self):
        with tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parent) as directory:
            with patch.object(simulator_control, 'DIRECTORY', Path(directory)), patch.object(simulator_control, 'qos',
                return_value={'source': 'pullpiri-qos-network-manager', 'flows': [], 'error': None,
                              'policy': {'verified': True}}):
                manager = simulator_control.Manager()
                manager.state['trace'] = [{'operation': 'OldVerified'}]
                manager.tick()
                self.assertEqual(manager.state['trace'], [])
                manager.state.update(status='stopped', error='Explicit startup failure')
                manager.tick()
                self.assertEqual(manager.state['error'], 'Explicit startup failure')

if __name__ == '__main__':
    unittest.main()
