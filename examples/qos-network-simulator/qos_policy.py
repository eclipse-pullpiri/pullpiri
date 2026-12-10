# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Separate external simulator configuration from generic allocation YAML."""
from pathlib import Path
import yaml

BASE = Path(__file__).resolve().parent
TEMPLATE = BASE / 'simulator-model.yaml'

class StrictLoader(yaml.SafeLoader):
    def construct_mapping(self, node, deep=False):
        keys = [self.construct_object(key, deep=deep) for key, _ in node.value]
        if len(keys) != len(set(keys)):
            raise ValueError('Duplicate YAML field')
        return super().construct_mapping(node, deep=deep)


def load():
    documents = list(yaml.load_all(TEMPLATE.read_text(), Loader=StrictLoader))
    if [d['kind'] for d in documents] != ['Scenario', 'Package', 'Model']:
        raise ValueError('Expected Scenario/Package/Model worker template')
    return documents


def wireless():
    value = yaml.load((BASE / 'simulator-wireless.yaml').read_text(), Loader=StrictLoader)
    if set(value) != {'low_percent', 'high_percent', 'period_seconds', 'update_seconds', 'loss_percent', 'one_way_delay_ms', 'congestion_control'}:
        raise ValueError('Invalid external wireless fields')
    for key in ['low_percent', 'high_percent']:
        if len(value[key]) != 2 or any(type(n) is not int or not 0 <= n <= 100 for n in value[key]) or value[key][0] > value[key][1]:
            raise ValueError('Invalid wireless percentage range')
    if value['loss_percent'] != 3.0 or not 1 <= value['period_seconds'] <= 300 or not 1 <= value['one_way_delay_ms'] <= 100:
        raise ValueError('Expected random PER3% and valid radio period/delay')
    if value['congestion_control'] not in ['bbr', 'cubic', 'reno']:
        raise ValueError('Invalid TCP congestion control')
    intervals = value['update_seconds']
    if not isinstance(intervals, dict) or intervals != {'5G':3, '4G':3} or any(type(n) is not int for n in intervals.values()):
        raise ValueError('Wireless capacity updates require three seconds for both radios')
    return value
