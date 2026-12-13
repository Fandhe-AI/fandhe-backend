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
def uniform_env(key):
    vals={envtxt(r['_dir'], key) for r in rowsraw}
    if len(vals)!=1: raise SystemExit(f'出力間で env.txt の {key} が一様でない: {sorted(map(str,vals))}')
    return vals.pop()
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
perf={}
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
perf_note='perf record -C 0,4 -g -F 997 を 8 秒（計測窓の 3 秒目から）、続けて perf stat を 2 秒。同じ回の rps・CPU は perf の負荷を含む'
doc={'schema':'issue1107-s3-m5-reconnect-diag/v1','issue':1107,
 'environment':{'machine':'c3-standard-8（GCP、asia-northeast1-b、1 台）','topology':'cpu N と N+4 が SMT 兄弟（lscpu の (SOCKET, CORE)）',
   'server_cpus':ENV_SERVER_CPUS+f'（SMT 兄弟。{physical_cores(r1[0]["_dir"],ENV_SERVER_CPUS)} 物理コア）','loadgen_cpus':ENV_LG_CPUS+f'（{physical_cores(r1[0]["_dir"],ENV_LG_CPUS)} 物理コア。各実験の loadgen_cpus_source（lg_cpus.txt か env.txt）の記録から、実験間で一様であることを検査済み）','observer_cpu':OBS,'observer_cpu_note':'診断スクリプト・mpstat・perf の後処理を載せた CPU',
   'kernel':'7.0.0-1021-gcp（Ubuntu 24.04）','tokio':'1.54.2','commit':'e545f3713f6b9575cd79a8021927e0ec6690dae4',
   'duration_s':int(uniform_env('dur')),'warmup_s':int(uniform_env('warm')),'cpuidle_driver':'none（menu governor、guest haltpoll のパラメータあり）','lo_rps_cpus':'00（既定）',
   'sysctl':{'somaxconn':4096,'tcp_max_syn_backlog':2048,'ip_local_port_range':'32768 60999','tcp_tw_reuse':2,'tcp_fin_timeout':60},
   'steal_pct':'全実験で 0.00'},
 'definitions':{'server_cores_pct':'サーバのコア（各実験の server_cpus）の /proc/stat 差分の内訳。busy=user+nice+system+irq+softirq（bench-reject.sh の server_cpu_pct と同じ定義）',
   'loadgen_cores_pct':'負荷生成のコア（各実験の loadgen_cpus）の /proc/stat 差分の内訳（softirq を含むコア単位の値）',
   'loadgen_proc_pct':'reject-load の utime+stime /(経過秒 x loadgen_cpus の CPU 数)（bench-reject.sh の loadgen_cpu_pct とほぼ同じ定義）',
   'server_proc_cpu_us_per_req':'reject-server の全スレッドの utime+stime / 完了数（M5 の CPU/req と同じ定義）',
   'main_thread_share_of_server_cpu_pct':'reject-server の CPU のうち main スレッド（#[tokio::main] の block_on。accept ループが乗る）の割合',
   'main_thread_vol_ctxsw_per_req':'/proc/<pid>/status の voluntary_ctxt_switches（main スレッドだけの値）の増分 / 完了数','server_threads':'reject-server の総スレッド数（/proc/<pid>/status の Threads。計測窓の終わり。CPU を使っていない main も数える）','server_binary':'base = 現行の reject-server。spawn = main で bound.run() を tokio::spawn して await する変種（それ以外は同一）'},
 'experiments':rows,'harness':harness,'perf':perf,'perf_note':perf_note,
 'harness_note':'bench-reject.sh（PATHS=gate_401 payload_too_large_413 malformed_400、CONNECTIONS_SWEEP=128 256、RUNS=3、DURATION_S=15、WARMUP_S=5、SERVER_CPUS=0,4、LOADGEN_CPUS=1-3,5-7、SKIP_BUILD=1）を base と spawn で 1 回ずつ。値は接続 256 の点（3 回の中央値）。rps_growth は 128→256'}
json.dump(doc,open(OUTP, 'w'),ensure_ascii=False,indent=1)
print(len(rows))
