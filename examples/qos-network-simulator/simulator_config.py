# SPDX-FileCopyrightText: Copyright 2026 LG Electronics Inc.
# SPDX-License-Identifier: Apache-2.0
"""Validated external receiver-scenario configuration, not product PodSpec."""
import math
import copy

STREAMS = ('ad', 'realtime', 'ivi', 'deadline')
PORTS = dict(zip(STREAMS, (23101, 23103, 23102, 23104)))
LEVELS = ('Emergency', 'Realtime', 'Deadline', 'BestEffort')
DEFAULT_LEVELS = dict(zip(STREAMS, ('Emergency', 'Realtime', 'BestEffort', 'Deadline')))
DIRECTIONS = ('download', 'upload')
# Default Model names per traffic direction (same QoS levels).
NAMES = {'download': dict(zip(STREAMS, ('EmergncyLocation', 'VideoPhone', 'VideoStream', 'ADMapDownload'))),
         'upload': dict(zip(STREAMS, ('EmergencyEvent', 'OTATelemetry', 'UXStatistics', 'ADDataUpload')))}

def direction(config):
    return (config or {}).get('direction', 'download')

def defaults():
    return {'applications': [dict(stream=s, name=n, requiredMbps=b, downloadMB=500 if s=='deadline' else 0, enabled=True, qosLevel=DEFAULT_LEVELS[s], protocol='TCP', congestionControl='bbr', udpAdapt=True)
        for s,n,b in [('ad','EmergncyLocation',7),('realtime','VideoPhone',15),('ivi','VideoStream',30),('deadline','ADMapDownload',80)]],
        'radios': {'5G':dict(minMbps=50,maxMbps=100,seconds=3,perPercent=3),
                   '4G':dict(minMbps=8,maxMbps=25,seconds=3,perPercent=3)},
        # DDS Simulator speed profile: changes every second inside Min..Max by at most Step.
        'speedMinKmh':100, 'speedMaxKmh':140, 'speedStepKmh':3,
        'borderKm':10, 'wirelessCoverage':['4G','5G','4G','5G'], 'direction':'download'}

def mean_speed(config):
    return (config['speedMinKmh'] + config['speedMaxKmh']) / 2

def validate(value):
    value = copy.deepcopy(value)
    if isinstance(value,dict):
        value.setdefault('wirelessCoverage', ['5G','4G','5G','4G'])
        # Older saved CONFIG used one shared value; split it per radio.
        shared_per = value.pop('blerPercent', 3)
        if isinstance(value.get('radios'), dict):
            for radio in value['radios'].values():
                if isinstance(radio, dict):
                    radio.setdefault('perPercent', shared_per)
        # Saved single-speed scenarios become a fixed Min=Max profile.
        if 'speedKmh' in value and not {'speedMinKmh','speedMaxKmh'} & set(value):
            speed = value.pop('speedKmh')
            value.update(speedMinKmh=speed, speedMaxKmh=speed)
        value.setdefault('speedStepKmh', 3)
        value.setdefault('direction', 'download')
    if not isinstance(value,dict) or set(value)!=set(defaults()):
        raise ValueError('Invalid CONFIG fields')
    if value['direction'] not in DIRECTIONS:
        raise ValueError('Direction must be download or upload')
    coverage=value['wirelessCoverage']
    if not isinstance(coverage,list) or len(coverage)!=4 or any(type(r) is not str or r not in ('4G','5G') for r in coverage):
        raise ValueError('Wireless Coverage requires four 4G/5G selections')
    def number(n,lo,hi):
        return type(n) in (int,float) and math.isfinite(n) and lo<=n<=hi
    apps=value['applications']
    if not isinstance(apps,list) or len(apps) not in (3,4):
        raise ValueError('CONFIG requires four applications')
    # Old saved scenarios keep their three selected applications.
    if len(apps)==3:
        app=defaults()['applications'][3]
        app['enabled']=False
        apps.append(app)
    names=set()
    for app,stream in zip(apps,STREAMS):
        required_fields = {'stream','name','requiredMbps','downloadMB'}
        if not isinstance(app, dict) or not required_fields <= set(app) or set(app) - required_fields - {'qosLevel','minBandwidthMbps','enabled','protocol','congestionControl','udpAdapt'} or app['stream']!=stream:
            raise ValueError('Invalid application fields/order')
        app.setdefault('qosLevel', DEFAULT_LEVELS[stream])
        # Removed None level: saved scenarios map to BestEffort (omitted QoS rank).
        if app['qosLevel'] == 'None':
            app['qosLevel'] = 'BestEffort'
        app.setdefault('enabled', True)
        # Traffic Generator options; older saved scenarios were TCP with BBR.
        app.setdefault('protocol', 'TCP')
        app.setdefault('congestionControl', 'bbr')
        app.setdefault('udpAdapt', True)
        if type(app['udpAdapt']) is not bool:
            raise ValueError('UDP rate adaptation must be boolean')
        if app['protocol'] not in ('TCP', 'UDP'):
            raise ValueError('Protocol must be TCP or UDP')
        if app['congestionControl'] not in ('bbr', 'cubic', 'reno'):
            raise ValueError('TCP congestion control must be bbr, cubic or reno')
        if app['protocol'] == 'UDP' and app['qosLevel'] == 'Deadline':
            raise ValueError('Deadline requires TCP: UDP has no retransmission, so the byte goal may not be reached')
        if type(app['enabled']) is not bool:
            raise ValueError('Deploy selection must be boolean')
        if app['qosLevel'] not in LEVELS:
            raise ValueError('QoS Level must be Emergency, Realtime, Deadline or BestEffort')
        name=app['name']
        if not isinstance(name,str) or not name.strip() or len(name)>32 or name in names:
            raise ValueError('Application names must be unique and 1..32 characters')
        names.add(name)
        if type(app['requiredMbps']) is not int or not 1<=app['requiredMbps']<=100:
            raise ValueError('Required RX must be integer 1..100 Mbps')
        if 'minBandwidthMbps' in app and (type(app['minBandwidthMbps']) is not int or not 0<=app['minBandwidthMbps']<=app['requiredMbps']):
            raise ValueError('Minimum must be integer 0..Required RX Mbps')
        if type(app['downloadMB']) is not int or not 0<=app['downloadMB']<=1000000:
            raise ValueError('Download size must be integer 0..1000000 MB')
        if app['enabled'] and app['qosLevel']=='Deadline' and app['downloadMB']==0:
            raise ValueError('Deadline simulation requires Download (MB) of at least 1 MB.')
    if not any(a['enabled'] for a in apps):
        raise ValueError('Select at least one application to Deploy')
    if not isinstance(value['radios'],dict) or set(value['radios'])!={'5G','4G'}:
        raise ValueError('CONFIG requires 5G and 4G')
    for radio in value['radios'].values():
        if not isinstance(radio,dict) or set(radio)!={'minMbps','maxMbps','seconds','perPercent'} \
                or any(type(radio[k]) is not int for k in ('minMbps','maxMbps','seconds')):
            raise ValueError('Invalid radio fields')
        if not number(radio['perPercent'],0,100):
            raise ValueError('PER must be 0..100 percent')
        if not 0<=radio['minMbps']<=radio['maxMbps']<=100 or not 1<=radio['seconds']<=60:
            raise ValueError('Radio BW must be 0..100 Mbps and interval 1..60 seconds')
    if not number(value['speedMinKmh'],10,150) or not number(value['speedMaxKmh'],10,150) \
            or value['speedMinKmh'] > value['speedMaxKmh']:
        raise ValueError('Speed Min/Max must be 10..150 km/h and Min must not exceed Max')
    if not number(value['speedStepKmh'],.1,30):
        raise ValueError('Speed step must be 0.1..30 km/h')
    if not number(value['borderKm'],.01,1000):
        raise ValueError('Invalid border distance')
    return value

def selected(config):
    return [a for a in config['applications'] if a.get('enabled',True)]

def duration(config,rate):
    # Planned duration uses the average speed; the DDS ETA tracks the actual profile.
    seconds=round(config['borderKm']/mean_speed(config)*3600/rate)
    if not 1<=seconds<=630:
        raise ValueError('Drive duration must be 1..630 seconds; adjust distance/speed/playback')
    return seconds

def max_duration(config,rate):
    # Slowest-speed bound: the run ends on DDS arrival, so workers must outlive any speed profile.
    return math.ceil(config['borderKm']/config['speedMinKmh']*3600/rate)

def wireless(config,seconds,rate):
    import qos_policy
    result=qos_policy.wireless()
    result.update(high_percent=[config['radios']['5G'][k] for k in ['minMbps','maxMbps']],
                  low_percent=[config['radios']['4G'][k] for k in ['minMbps','maxMbps']],
                  update_seconds={k:v['seconds'] for k,v in config['radios'].items()},
                  wirelessCoverage=list(config.get('wirelessCoverage', defaults()['wirelessCoverage'])),
                  period_seconds=seconds*rate/4,
                  loss_percent={k:v['perPercent'] for k,v in config['radios'].items()},
                  direction=direction(config))
    return result