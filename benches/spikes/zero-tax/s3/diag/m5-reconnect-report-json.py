"""m5-reconnect-diag.sh・m5-reconnect-spawn.sh の生データから、レポートの正本 JSON を組み立てる（#1107）。

使い方: python3 -I m5-reconnect-report-json.py <1 回目の出力（m5diag）> <2 回目の出力（m5diag2）> <出力 json>
生データにはホスト名・ホームのパスが入りうるのでコミットしない。出力 JSON には要約値だけを入れる。
"""
import json
import os
import re
import sys

def _load_analyzer():
    import importlib.util

    p = os.path.join(os.path.dirname(os.path.abspath(__file__)), "m5-reconnect-analyze.py")
    spec = importlib.util.spec_from_file_location("m5_reconnect_analyze", p)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


AN = _load_analyzer()
R1, R2, OUTP = sys.argv[1], sys.argv[2], sys.argv[3]


def load(root):
    rows = []
    for name in sorted(os.listdir(root)):
        d = os.path.join(root, name)
        lj = os.path.join(d, "load.json")
        if os.path.isdir(d) and os.path.exists(lj) and os.path.getsize(lj) > 0:
            r = AN.analyze(d, name)
            r['_dir'] = d
            rows.append(r)
    return rows


def runlog(d):
    """実験の 1 つ上の出力ディレクトリの diag.log から、実験名 -> {threads, env, setup} を読む（実験時の指定の記録）。"""
    out = {}
    for line in open(os.path.join(os.path.dirname(d), 'diag.log')):
        m = re.match(r'\S+ (\S+): \S+ \S+ c=\d+ threads=(\d+) env=(\S+) setup=(\S+) perf=\d+ srv=(\S+)', line)
        if m: out[m.group(1)] = {'threads': int(m.group(2)), 'env': m.group(3), 'setup': m.group(4)}
    return out
def envtxt(d, key):
    m = re.search(r'\b' + key + r'=(\S+)', open(os.path.join(os.path.dirname(d), 'env.txt')).read())
    return m.group(1) if m else None
def setup_text(setup, r):
    srv, lg = cpulist(r['server_cpus']), r['loadgen_cpus']
    return {'rps_srv': f'lo の RPS をサーバのコア（cpu {srv}）へ', 'rps_lg': f'lo の RPS を負荷生成のコア（cpu {lg}）へ',
            'tw_wide': 'tcp_tw_reuse=1・ip_local_port_range=1024-65535', 'no_haltpoll': 'guest_halt_poll_ns=0'}[setup]
def uniform_rows(names, key):
    vals={cpulist(r[key]) if isinstance(r[key],list) else r[key] for r in rowsraw if r['name'] in names}
    if len(vals)!=1: raise SystemExit(f'{names} の {key} が一様でない: {sorted(vals)}')
    return vals.pop()
def cpulist(cpus):
    return ','.join(map(str,cpus))
def row(r, pass_, binary):
    n=r['name']; d=r['_dir']
    rl=runlog(d)[n]
    env=None if rl['env']=='none' else rl['env']
    setup=None if rl['setup']=='none' else setup_text(rl['setup'], r)
    p=os.path.join(d,'lg_threads.txt')
    thr=int(open(p).read()) if os.path.exists(p) else rl['threads']  # 実験時に記録した負荷生成のスレッド数
    tot=sum(t['jiffies'] for t in r['server_active_threads']) or 1
    main=sum(t['jiffies'] for t in r['server_active_threads'] if t['comm']=='reject-server')
    s=r['server_cores']; l=r['loadgen_cores']
    return {'name':n,'pass':pass_,'server_binary':binary,'path':r['path'],'lifetime':r['lifetime'],'connections':r['connections'],
      'loadgen_threads':thr,'server_cpus':cpulist(r['server_cpus']),'loadgen_cpus':r['loadgen_cpus'],'loadgen_cpus_source':r['loadgen_cpus_source'],'server_env':env,'setup':setup,
      'rps':r['rps'],'conn_errors':r['conn_errors'],'unexpected_status':r['unexpected_status'],
      'server_cores_pct':{k:s[k] for k in ['busy','user','system','softirq','irq','idle','steal']},
      'server_per_cpu_idle_pct':{c:v['idle'] for c,v in r['server_per_cpu'].items()},
      'loadgen_cores_pct':{k:l[k] for k in ['busy','softirq','idle','steal']},
      'loadgen_proc_pct':r.get('loadgen_proc_pct'),
      'server_proc_cpu_us_per_req':r['server_proc_cpu_us_per_req'],
      'server_threads':r['server_threads_n'],
      'main_thread_share_of_server_cpu_pct':round(main/tot*100,1),
      'main_thread_vol_ctxsw_per_req':r['vol_ctxsw_per_req'],
      'net_rx_softirq_per_req':{'server':r['softirqs'].get('NET_RX',{}).get('server_per_req'),'loadgen':r['softirqs'].get('NET_RX',{}).get('loadgen_per_req')},
      'listen_overflows':r['net_delta'].get('TcpExt.ListenOverflows'),
      'tw_recycled':r['net_delta'].get('TcpExt.TWRecycled')}
r1,r2s,r2b=load(R1),load(os.path.join(R2, 'spawn')),load(os.path.join(R2, 'base'))
rowsraw=r1+r2s+r2b
rows=[row(r,1,'base') for r in r1]+[row(r,2,'spawn') for r in r2s]+[row(r,2,'base') for r in r2b]
ROOTS=sorted({os.path.dirname(r['_dir']) for r in rowsraw})
UNKNOWN='不明'
def env_values(key):
    """各出力ディレクトリの env.txt の key=値。無い・空・unknown は None。"""
    out={}
    for root in ROOTS:
        t=open(os.path.join(root,'env.txt')).read()
        # 行頭の key=値（値は行末まで）。なければ nproc= の行にある key=値（空白まで）
        m=re.search(r'^'+re.escape(key)+r'=(.*)$', t, re.M) or re.search(r'(?:^|\s)'+re.escape(key)+r'=(\S*)', t)
        v=m.group(1).strip() if m else ''
        out[root]=None if v in ('','unknown') else v
    return out
def env_one(key):
    """全出力で一致する env.txt の値。記録のない出力があれば None（不明）、食い違えば失敗。"""
    vals=set(env_values(key).values())
    if None in vals: return None
    if len(vals)!=1: raise SystemExit(f'出力間で env.txt の {key} が一様でない: {sorted(vals)}')
    return vals.pop()
def uniform_env(key):
    v=env_one(key)
    if v is None: raise SystemExit(f'env.txt に {key} の記録がない')
    return v
def physical_cores(d, spec):
    cpus=AN.expand(spec); core={}
    for line in open(os.path.join(os.path.dirname(d),'lscpu.txt')):
        if line.startswith('#'): continue
        c,k,sk=line.strip().split(','); core[int(c)]=(k,sk)
    return len({core[c] for c in cpus})
def uniform(key, skip=()):
    vals={r[key] for r in rows if not any(k in r['name'] for k in skip)}
    if len(vals)!=1: raise SystemExit(f'実験間で {key} が一様でない: {sorted(vals)}')
    return vals.pop()
ENV_SERVER_CPUS=uniform('server_cpus', skip=('_srv1',))  # _srv1 はサーバを 1 vCPU にする対照実験（srv= 指定）
ENV_LG_CPUS=uniform('loadgen_cpus')
_obs={envtxt(r['_dir'],'obs_cpu') for r in rowsraw}
if len(_obs)!=1: raise SystemExit(f'出力間で obs_cpu が一様でない: {sorted(map(str,_obs))}')
_o=_obs.pop()
OBS=_o if _o else '7（生データに記録なし。スクリプトの既定値と仮定）'
OBS_SRC='env.txt の obs_cpu' if _o else '生データに記録なし（スクリプトの既定値 7 と仮定）'
harness={}
for k in ['base','spawn']:
    res=json.load(open(os.path.join(R2, f'harness-{k}', 'result.json'))); summ=json.load(open(os.path.join(R2, f'harness-{k}', 'summary.json')))
    cases=[]
    for c,p in zip(res['cases'],summ['paths']):
        cond=c['saturation']['conditions']
        cases.append({'path':p['path'],'lifetime':p['lifetime'],'status':c['saturation']['status'],
          'server_cpu_pct':cond['server_cpu']['value'],'loadgen_cpu_pct':cond['loadgen_cpu']['value'],'rps_growth_pct':cond['rps_growth']['value'],
          'errors':cond['errors']['value'],'rps':p['rps'],'cpu_per_request_us':p['cpu_per_request_us'],
          'denominator_saturated':p.get('denominator_saturated')})
    harness[k]=cases

# --- 環境（記録された値だけを使う。記録がなければ「不明」。出典は environment_sources） ---
SRC={}
def pick(key, name, *fallbacks):
    """env.txt の値 -> 既存の生データ内の確かな出典（fallbacks: (出典名, 値 or None) の列）-> 不明。"""
    v=env_one(key)
    if v is not None:
        SRC[name]='env.txt の '+key; return v
    for src,val in fallbacks:
        if val is not None:
            SRC[name]=src; return val
    SRC[name]='生データに記録なし'; return UNKNOWN
def harness_res(k): return json.load(open(os.path.join(R2, f'harness-{k}', 'result.json')))
hres={k:harness_res(k) for k in ['base','spawn']}
def harness_one(getter):
    vals={json.dumps(getter(h)) for h in hres.values()}
    return json.loads(vals.pop()) if len(vals)==1 else None
def tokio_from_buildlog():
    p=os.path.join(R1,'build.log'); vs=set()
    if os.path.exists(p):
        vs=set(re.findall(r'Downloaded tokio v(\S+)', open(p).read()))
    return vs.pop() if len(vs)==1 else None
def lscpu_siblings(d):
    g={}
    for line in open(os.path.join(os.path.dirname(d),'lscpu.txt')):
        if line.startswith('#'): continue
        c,k,sk=line.strip().split(','); g.setdefault((k,sk),[]).append(int(c))
    return ' '.join('('+','.join(map(str,v))+')' for v in g.values())
def lscpu_n(d): return sum(1 for l in open(os.path.join(os.path.dirname(d),'lscpu.txt')) if not l.startswith('#'))
mt,zone=env_one('machine_type'),env_one('zone')
machine=pick('machine_type','machine')
if zone is not None: machine=f'{machine}（zone {zone}）'
sysctl={}
for k in sorted({m.group(1) for root in ROOTS for m in re.finditer(r'^((?:net|kernel)\.[^=]+)=', open(os.path.join(root,'env.txt')).read(), re.M)}):
    sysctl[k]=pick(k,'sysctl.'+k)
SRC['sysctl']='env.txt の各キー'
steal=max([r['server_cores']['steal'] for r in rowsraw]+[r['loadgen_cores']['steal'] for r in rowsraw])
d0=r1[0]['_dir']
harness_args={k:harness_one(lambda h,k=k: h['harness']['args'][k]) for k in ('connections_sweep','runs','duration_s')}
harness_args['script']=harness_one(lambda h: h['harness']['script'])
assert None not in harness_args.values(), harness_args
hrun=[hres[k]['run'] for k in ('base','spawn')]
ENVIRONMENT={
 'machine':machine,'vcpus':pick('vcpus','vcpus',('lscpu.txt の CPU 行数',lscpu_n(d0))),
 'cpu_model':pick('cpu_model','cpu_model',('harness-*/result.json の environment.cpu_model',harness_one(lambda h: h['environment'].get('cpu_model')))),
 'topology':'SMT 兄弟（lscpu.txt の (CORE, SOCKET) が同じ CPU）: '+lscpu_siblings(d0),
 'server_cpus':ENV_SERVER_CPUS+f'（{physical_cores(d0,ENV_SERVER_CPUS)} 物理コア）',
 'loadgen_cpus':ENV_LG_CPUS+f'（{physical_cores(d0,ENV_LG_CPUS)} 物理コア。各実験の loadgen_cpus_source（lg_cpus.txt か env.txt）の記録から、実験間で一様であることを検査済み）',
 'observer_cpu':OBS,'observer_cpu_note':'診断スクリプト・mpstat・perf の後処理を載せた CPU',
 'os':pick('os','os'),'kernel':pick('kernel','kernel'),
 'rustc':pick('rustc','rustc',('harness-*/result.json の environment.rustc',harness_one(lambda h: h['environment'].get('rustc')))),
 'tokio':pick('tokio','tokio',('R1 の build.log の Downloaded tokio',tokio_from_buildlog())),
 'commit':pick('commit','commit',('harness-*/result.json の run.commit_sha（base・spawn 一致。診断自体のコミットは記録なし）',harness_one(lambda h: h['run']['commit_sha']))),
 'dirty':pick('dirty','dirty',('harness-*/result.json の run.dirty',harness_one(lambda h: h['run']['dirty']))),
 'duration_s':int(uniform_env('dur')),'warmup_s':int(uniform_env('warm')),
 'cpuidle':f"driver={pick('cpuidle_driver','cpuidle_driver')}、governor={pick('cpuidle_governor','cpuidle_governor')}",
 'haltpoll':{k:pick('haltpoll.'+k,'haltpoll.'+k) for k in sorted({m.group(1) for root in ROOTS for m in re.finditer(r'^haltpoll\.([^=]+)=', open(os.path.join(root,'env.txt')).read(), re.M)})},
 'lo_rps_cpus':pick('lo_rps_cpus','lo_rps_cpus'),'rps_sock_flow_entries':pick('rps_sock_flow_entries','rps_sock_flow_entries'),
 'smt':pick('smt','smt'),'clocksource':pick('clocksource','clocksource'),
 'sysctl':sysctl,
 'steal_pct':f'全実験の server_cores・loadgen_cores の steal の最大値 {steal:.2f}',
}
SRC['observer_cpu']=OBS_SRC
ENVIRONMENT['sources']=SRC
perf={}
perf_cpus=uniform_rows(['perf_ka_401','perf_re_413'],'server_cpus')
for n in ['perf_ka_401','perf_re_413']:
    comm={}
    for line in open(os.path.join(R1, n, 'perf-comm.txt')):
        m=re.match(r'\s+([\d.]+)%\s+(\S+)',line)
        if m: comm[m.group(2)]=float(m.group(1))
    halt=None
    for line in open(os.path.join(R1, n, 'perf-report.txt')):
        if 'safe_halt' in line: halt=float(line.split('%')[0])
    st={}
    for line in open(os.path.join(R1, n, 'perf-stat.txt')):
        m=re.match(r'\s+(\d+)\s+(\S+)',line)
        if m: st[m.group(2)]=int(m.group(1))
    perf[n]={'samples_by_comm_pct':comm,'halt_pct':halt,'events_2s_on_server_cpus':st}
perf_note=f'perf record -C {perf_cpus} -g -F 997 を 8 秒（計測窓の 3 秒目から）、続けて perf stat を 2 秒。同じ回の rps・CPU は perf の負荷を含む'
def harness_cpus(k):
    p=os.path.join(R2,f'harness-{k}.args')
    if not os.path.exists(p): return UNKNOWN+'（harness の SERVER_CPUS・LOADGEN_CPUS は生データに記録なし）'
    return open(p).read().replace('\n',' ').strip()
_paths=sorted({p['path'] for k in ('base','spawn') for p in json.load(open(os.path.join(R2,f'harness-{k}','summary.json')))['paths']})
_warm={c['load']['warmup_s'] for h in hres.values() for c in h['cases']}
harness_note=(f"{harness_args['script']}（paths={' '.join(_paths)}、connections_sweep={harness_args['connections_sweep']}、runs={harness_args['runs']}、"
  f"duration_s={harness_args['duration_s']}、warmup_s={'/'.join(map(str,sorted(_warm)))}、base: {harness_cpus('base')}、spawn: {harness_cpus('spawn')}）を base と spawn で 1 回ずつ。"
  "値は接続数の最大の点（3 回の中央値）。rps_growth は小さい接続数の点から大きい点への増加率（出典: result.json の conditions.rps_growth.compared_with_connections）")
doc={'schema':'issue1107-s3-m5-reconnect-diag/v1','issue':1107,
 'environment':ENVIRONMENT,
 'definitions':{'server_cores_pct':'サーバのコア（各実験の server_cpus）の /proc/stat 差分の内訳。busy=user+nice+system+irq+softirq（bench-reject.sh の server_cpu_pct と同じ定義）',
   'loadgen_cores_pct':'負荷生成のコア（各実験の loadgen_cpus）の /proc/stat 差分の内訳（softirq を含むコア単位の値）',
   'loadgen_proc_pct':'reject-load の utime+stime /(経過秒 x loadgen_cpus の CPU 数)（bench-reject.sh の loadgen_cpu_pct とほぼ同じ定義）',
   'server_proc_cpu_us_per_req':'reject-server の全スレッドの utime+stime / 完了数（M5 の CPU/req と同じ定義）',
   'main_thread_share_of_server_cpu_pct':'reject-server の CPU のうち main スレッド（#[tokio::main] の block_on。accept ループが乗る）の割合',
   'main_thread_vol_ctxsw_per_req':'/proc/<pid>/status の voluntary_ctxt_switches（main スレッドだけの値）の増分 / 完了数','server_threads':'reject-server の総スレッド数（/proc/<pid>/status の Threads。計測窓の終わり。CPU を使っていない main も数える）','server_binary':'base = 現行の reject-server。spawn = main で bound.run() を tokio::spawn して await する変種（それ以外は同一）'},
 'experiments':rows,'harness':harness,'perf':perf,'perf_note':perf_note,
 'harness_note':harness_note}
json.dump(doc,open(OUTP, 'w'),ensure_ascii=False,indent=1)
print(len(rows))
