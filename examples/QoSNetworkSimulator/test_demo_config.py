# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
import copy
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
import demo_config
import workload_artifacts
import network_workloads
import json

class ConfigTests(unittest.TestCase):
    def test_wireless_coverage_validation_legacy_and_worker_config(self):
        legacy=demo_config.defaults();legacy.pop('wirelessCoverage')
        self.assertEqual(demo_config.validate(legacy)['wirelessCoverage'],['5G','4G','5G','4G'])
        self.assertNotIn('wirelessCoverage',legacy)
        for coverage in [['4G']*4,['5G']*4,['4G','5G','5G','4G']]:
            config=demo_config.defaults();config['wirelessCoverage']=coverage
            validated=demo_config.validate(config)
            wireless=demo_config.wireless(validated,300,1)
            self.assertEqual(wireless['wirelessCoverage'],coverage)
            wireless['wirelessCoverage'][0]='changed'
            self.assertEqual(validated['wirelessCoverage'],coverage)
        for coverage in [None,'5G',[],['4G']*3,['5G']*5,['5G','4G','3G','5G'],[{},'4G','5G','4G']]:
            config=demo_config.defaults();config['wirelessCoverage']=coverage
            with self.assertRaisesRegex(ValueError,'Wireless Coverage'):demo_config.validate(config)

    def test_dds_speed_profile_validation_and_legacy_speed(self):
        c=demo_config.defaults()
        self.assertEqual((c['speedMinKmh'],c['speedMaxKmh'],c['speedStepKmh']),(100,140,3))
        self.assertEqual(demo_config.duration(c,1),300)
        legacy=demo_config.defaults()
        for k in ('speedMinKmh','speedMaxKmh','speedStepKmh'):legacy.pop(k)
        legacy['speedKmh']=90
        v=demo_config.validate(legacy)
        self.assertEqual((v['speedMinKmh'],v['speedMaxKmh'],v['speedStepKmh']),(90,90,3))
        for key,value in [('speedMinKmh',150),('speedMaxKmh',5),('speedStepKmh',0),('speedStepKmh',31)]:
            bad=demo_config.defaults();bad[key]=value
            with self.assertRaises(ValueError):demo_config.validate(bad)

    def test_defaults_and_fixed_wireless(self):
        c=demo_config.defaults()
        self.assertEqual([a['name'] for a in c['applications']],['EmergncyLocation','VideoPhone','VideoStream','ADMapDownload'])
        self.assertEqual([a['requiredMbps'] for a in c['applications']],[7,15,30,80])
        self.assertEqual(c['applications'][3]['downloadMB'],500)
        self.assertEqual(c['wirelessCoverage'],['4G','5G','4G','5G'])
        self.assertEqual(demo_config.duration(c,1),300)
        c['radios']['4G'].update(minMbps=10,maxMbps=10,seconds=2)
        c['borderKm']=5
        self.assertEqual(demo_config.duration(c,1),150)
        wireless=demo_config.wireless(demo_config.validate(c),150,1)
        self.assertEqual(wireless['low_percent'],[10,10])
        self.assertEqual(wireless['update_seconds']['4G'],2)

    def test_config_changes_receiver_and_source_and_byte_goal(self):
        c=demo_config.defaults()
        c['applications'][2].update(name='Video',requiredMbps=20,downloadMB=7)
        built=workload_artifacts.build('test',Path('/tmp'),300,1000000,'HPC',config=c)
        for a in built:
            model=a['model'];ann=model['metadata']['annotations']
            if ann['io.pullpiri.stream']=='ivi':
                args=model['spec']['containers'][0]['args']
                self.assertEqual(args[args.index('--total-bytes')+1],'7000000')
                if ann['io.pullpiri.role']=='send':
                    self.assertEqual(args[args.index('--demand-mbps')+1],'20')
                elif ann['io.pullpiri.branch']=='managed':
                    # 제품 계산에 원본 상한과 목표를 넘기되 예약으로 취급하지 않는다.
                    self.assertEqual(model['spec']['qos']['targetBandwidthMbps'],20)
                    self.assertEqual(model['spec']['qos']['downloadTargetBytes'],7000000)
                    self.assertNotIn('minBandwidthMbps',model['spec']['qos'])

    def test_config_rx_changes_both_branch_sources(self):
        c=demo_config.defaults()
        c['applications'][0]['requiredMbps']=9
        c['applications'][1]['requiredMbps']=18
        built=workload_artifacts.build('run',Path('/tmp'),300,1000000,'HPC',config=c)
        matched=[]
        for artifact in built:
            model=artifact['model'];ann=model['metadata']['annotations']
            stream=ann['io.pullpiri.stream']
            if ann['io.pullpiri.role']=='send' and stream in ('ad','realtime'):
                args=model['spec']['containers'][0]['args']
                self.assertEqual(args[args.index('--demand-mbps')+1],str({'ad':9,'realtime':18}[stream]))
                matched.append((ann['io.pullpiri.branch'],stream))
        self.assertEqual(set(matched),{(b,s) for b in ('original','managed') for s in ('ad','realtime')})

    def test_invalid_config(self):
        for edit in [lambda c:c.update(borderKm=0), lambda c:c['radios']['4G'].update(minMbps=30,maxMbps=10),
                     lambda c:c['applications'][0].update(downloadMB=-1),lambda c:c['applications'][0].update(requiredMbps=0)]:
            c=copy.deepcopy(demo_config.defaults());edit(c)
            with self.assertRaises(ValueError):demo_config.validate(c)

    def test_application_names_reach_native_resources_and_cleanup_yaml(self):
        c=demo_config.defaults()
        c['applications'][2]['name']='VideoStream'
        built=workload_artifacts.build('12345678-test',Path('/tmp'),300,1000000,'HPC',config=c)
        names=[]
        for artifact in built:
            model=artifact['model'];ann=model['metadata']['annotations']
            name=model['metadata']['name'];names.append(name)
            self.assertEqual(artifact['scenario']['metadata']['name'],name)
            self.assertEqual(artifact['scenario']['spec']['target'],name)
            self.assertEqual(artifact['package']['spec']['models'][0]['name'],name)
            self.assertEqual(ann['io.pullpiri.annotations.package-name'],name)
            if ann['io.pullpiri.stream']=='ivi':
                self.assertIn('-videostream-ivi-',name)
                self.assertEqual(ann['io.pullpiri.application-name'],'VideoStream')
                self.assertIn(name,workload_artifacts.render(artifact,'terminate'))
        self.assertEqual(len(set(names)),19)
        self.assertEqual(workload_artifacts.application_identifier('Video / Phone!', 'realtime'),'video-phone-realtime')
        self.assertEqual(workload_artifacts.application_identifier('넷플릭스', 'ivi'),'ivi')
        self.assertNotEqual(workload_artifacts.application_identifier('Same!', 'ad'),workload_artifacts.application_identifier('Same?', 'ivi'))

    def test_qos_levels_validate_legacy_config_and_native_yaml(self):
        legacy=demo_config.defaults();legacy['applications']=legacy['applications'][:3]
        for app in legacy['applications']:app.pop('qosLevel')
        normalized=demo_config.validate(legacy)
        self.assertEqual([a['qosLevel'] for a in normalized['applications']],['Emergency','Realtime','BestEffort','Deadline'])
        self.assertFalse(normalized['applications'][3]['enabled'])
        self.assertNotIn('qosLevel',legacy['applications'][0], 'Validation must not mutate caller settings')
        for level in demo_config.LEVELS:
            c=demo_config.defaults()
            for app in c['applications']:app.update(qosLevel=level,downloadMB=250 if level=='Deadline' else 0)
            built=workload_artifacts.build('test',Path('/tmp'),300,1000000,'HPC',config=c)
            receivers=[a['model'] for a in built if a['model']['metadata']['annotations']['io.pullpiri.branch']=='managed'
                       and a['model']['metadata']['annotations']['io.pullpiri.role']=='receive']
            self.assertEqual(len(receivers),4)
            for model in receivers:
                qos=model['spec']['qos']
                self.assertEqual(qos['level'],level)
                self.assertNotIn('minBandwidthMbps',qos)
                # 공급 상한은 제품에 전달하고 Deadline은 유한 다운로드 목표도 선언한다.
                self.assertGreater(qos['targetBandwidthMbps'],0)
                if level=='Deadline':self.assertEqual(qos['downloadTargetBytes'],250000000)
        bad=demo_config.defaults();bad['applications'][0]['qosLevel']='Invalid'
        with self.assertRaises(ValueError):demo_config.validate(bad)

    def test_explicit_minimum_is_preserved_in_native_yaml(self):
        c=demo_config.defaults()
        c['applications'][2]['minBandwidthMbps']=4
        demo_config.validate(c)
        built=workload_artifacts.build('test',Path('/tmp'),300,1000000,'HPC',config=c)
        receiver=next(a['model'] for a in built if all(a['model']['metadata']['annotations']['io.pullpiri.'+k]==v
            for k,v in [('branch','managed'),('stream','ivi'),('role','receive')]))
        self.assertEqual(receiver['spec']['qos']['minBandwidthMbps'],4)
        c['applications'][2]['minBandwidthMbps']=31
        with self.assertRaises(ValueError):demo_config.validate(c)

    def test_completed_application_terminates_native_endpoints(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory=Path(tmp)
            built=workload_artifacts.build('test',directory,300,1000000,'HPC')
            manifest=directory/'test.artifacts.json';manifest.write_text(json.dumps(built))
            with patch.object(network_workloads,'owned',return_value=[]),patch.object(workload_artifacts,'submit') as submit:
                network_workloads.finish_application('test',directory,'managed','ivi')
            self.assertEqual(submit.call_count,2)
            self.assertEqual(len(json.loads(manifest.read_text())),17)

    def test_selected_download_only_builds_both_endpoint_pairs(self):
        config=demo_config.defaults()
        for app in config['applications']:app['enabled']=app['stream']=='deadline'
        built=workload_artifacts.build('run',Path('/tmp'),300,1000000,'HPC',config=config)
        self.assertEqual(len(built),7)
        endpoints=[a['model'] for a in built[3:]]
        self.assertEqual({m['metadata']['annotations']['io.pullpiri.stream'] for m in endpoints},{'deadline'})
        for model in endpoints:
            args=model['spec']['containers'][0]['args']
            self.assertEqual(args[args.index('--total-bytes')+1],'500000000')
            self.assertEqual(args[args.index('--port')+1],'23104')
        config['applications'][3]['downloadMB']=0
        with self.assertRaisesRegex(ValueError,'Download'):demo_config.validate(config)
        config['applications'][3]['enabled']=False
        with self.assertRaisesRegex(ValueError,'at least one'):demo_config.validate(config)

if __name__=='__main__':unittest.main()