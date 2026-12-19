# #1321: mimalloc・jemalloc（alloc-ref）で large-rc のセッションを測る

アロケータだけを替えた 4 腕（glibc・番兵 glibcaa・mimalloc・jemalloc）で、large-rc の独立セッション（毎回再起動）をプロファイル付きで 80 回ずつ測り、glibc で出る「遅い回」が消えるかを見た結果です。
判定基準は計測の前に [事前登録](issue1320-1322-preregistration.md) の 3 節で固定しました。基準は変えていません。**手動専用**（CI には配線しない）。値は「この VM 組・この日・この commit」の観測値で、環境差で揺れます。

## 1. 結論（先に）

- **glibc の遅い回は再現した**。遅い回かつシグネチャありが glibc 13/80・glibcaa 8/80 で、k = 21/160（判定に要るのは 8 以上）。
- **事前登録 3.3 節の判定: mimalloc・jemalloc とも、遅い回は「消えた」**（どちらも 0/80。片側 Fisher p = 0.00013）。0/80 は「0%」ではない。遅い回の割合の上限は 95% の片側で約 3.7%。
- RPS の中央値は glibc 59,151 に対し mimalloc 64,305（+8.7%）・jemalloc 63,658（+7.6%）。**速い回同士でも約 7〜9% 高い**ので、差の大部分は遅い回が消えたためではない。
- **mimalloc は RSS が大きい**（13.1 MiB 対 5.6 MiB、約 2.3 倍）。jemalloc は 6.6 MiB（約 1.2 倍）。依存の unsafe・C 本体・バイナリサイズも増える（#1140）。**どちらも採用は勧めない**（利用者が自分の条件で測って決める材料にとどめる）。
- 扱い: **利用者向けの案内の材料**とし、`core-bench`・ADR-1 の計測条件は変えない（6 節）。本体へ `#[global_allocator]` は入れない。

## 2. 腕ごとの集計（large-rc、c=256、各 80 セッション、全回プロファイル付き）

遅い回 = RPS < 自分の腕の RPS 中央値 x 0.975。値は中央値。

| 腕 | 遅い回 | 遅い回かつシグネチャ | 遅い回かつ ctxt/s > 6,000 | シグネチャ（全回） | RPS | glibc 比 | p99（µs） | 最大 RSS（MiB） |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| glibc | 13/80 | 13 | 13 | 14 | 59,151 | 1.000 | 5,434 | 5.6 |
| glibcaa（glibc と byte 同一） | 8/80 | 8 | 8 | 8 | 59,313 | 1.003 | 5,421 | 5.6 |
| mimalloc | 0/80 | 0 | 0 | 0 | 64,305 | 1.087 | 4,970 | 13.1 |
| jemalloc | 0/80 | 0 | 0 | 0 | 63,658 | 1.076 | 5,017 | 6.6 |

CPU/req には定義が 2 つある。**どちらもハーネスの集計ではなく、サーバログから本書のために計算した値**（9 節のコード）:

| 腕 | プロセスの CPU/req（µs） | マシン全体の CPU/req（µs） | 固定コアの CPU/req（µs） | 最小コア busy（%） |
|---|---:|---:|---:|---:|
| glibc | 32.98 | 36.64 | 33.28 | 98.99 |
| glibcaa | 32.89 | 36.54 | 33.17 | 98.99 |
| mimalloc | 30.63 | 34.29 | 30.91 | 99.57 |
| jemalloc | 30.91 | 34.64 | 31.20 | 99.50 |

- プロセス = `BL-PROC`（1 秒ごとの utime + stime）の窓内の最初と最後の差 ÷（RPS x その間隔）。マシン全体・固定コア = `BL-CPU` から `baseline_2host.py` の `window_stats`（窓の両端 1 秒を除く）で求めた値。**#1313・#1320・#1140 の CPU/req と並べてよいのは「マシン全体」の列だけ**。
- RSS は窓内の `VmRSS` の最大（1 秒間隔）。プロセスは起動から十数秒なので、長く動かしたときの RSS ではない。
- 欠けた回・遅速を決められない回は 320 回中 0。非 2xx・接続エラー・`ListenOverflows`・steal・irq も全窓で 0。最小コア busy が 95% を下回った窓も 0。

### 2.1 遅い回と速い回

中央値（最小〜最大）。glibc 系 = glibc と glibcaa。

| 指標 | glibc 系 速い（139） | glibc 系 遅い（21） | mimalloc（80） | jemalloc（80） |
|---|---|---|---|---|
| RPS | 59,289（57,698〜60,065） | 56,258（53,906〜57,605） | 64,305（63,078〜65,282） | 63,658（62,379〜64,381） |
| ロック待ち（%） | 0.42（0.25〜1.07） | 1.28（0.80〜2.24） | 0.00（0.00〜0.00） | 0.00（0.00〜0.00） |
| `futex*`（%） | 0.89（0.66〜2.00） | 2.19（1.46〜3.60） | 0.30（0.20〜0.44） | 0.33（0.23〜0.44） |
| 自発的 ctxt/s | 3,439（3,042〜7,014） | 9,063（6,112〜13,946） | 1,095（1,026〜1,157） | 1,227（1,144〜1,311） |

- 速い回同士の比（glibc 系の速い回に対する RPS）は mimalloc 1.085・jemalloc 1.074。
- mimalloc・jemalloc の自発的 ctxt/s は 6,000 から遠く（最大でも 1,311）、閾値の近くで数え落とした形ではない（事前登録 3.3 節の注記）。
- ロック待ちの 0.00% は glibc の関数名で数えた値なので、mimalloc・jemalloc にロック待ちが無い証拠には**ならない**。判定には使っていない。
- **#1313 と違い、速い回と遅い回の範囲は重なる**。glibc のセッション 73 は速い回（中央値の 0.9755 倍。境目は 0.975 倍）だがシグネチャがある。速い回のロック待ちの中央値も 0.42% で、#1320 の既定の 0.14% より高い（ビルドが違う。理由は調べていない）。境目の数え方が変わっても k は判定の下限 8 から遠い。

## 3. 事前登録の基準との突き合わせ

| 基準（事前登録） | 値 | 結果 |
|---|---|---|
| 1.2 節: 欠けた回・遅速を決められない回が腕ごとに 5% 以下 | 4 腕とも 0/80 | 満たす |
| 3.2 節: 再現ゲート k ≥ 8 | 21/160 | 判定できる |
| 3.2 節（参考）: Bonferroni で両腕を同時に言うには k ≥ 9 | 21 | 満たす |
| 3.3 節: mimalloc の遅い回かつ ctxt/s > 6,000 が 0/80 | 0/80 | 「消えた」 |
| 3.3 節: jemalloc の遅い回かつ ctxt/s > 6,000 が 0/80 | 0/80 | 「消えた」 |
| 6 節: 試し測り（4 腕の行・`measured` 7 以上・終了コード 0） | 4 腕とも 8/8・0 | 合格。本計測へ進んだ |

- p = C(160, 21) / C(240, 21) = 0.00013（3.2 節の式）。率の上限は 1 - 0.05^(1/80) = 3.68%（95% の片側）。glibc 系の割合は 21/160 = 13.1%。
- 試し測り（8 回 x 4 腕）は判定に使っていない。記録: 遅い回は glibc 1/8、ほかは 0/8。

## 4. 観測（このデータで言えること）

1. glibc では遅い回が 21/160 回出て、21 回すべてにシグネチャがあった。#1313・#1320 と同じ向き。
2. mimalloc・jemalloc では、自分の中央値から 2.5% 以上下がった回が 80 回ずつで 1 回も無い。
3. mimalloc・jemalloc は速い回同士でも RPS が約 7〜9% 高く、マシン全体の CPU/req が約 5〜6% 低く、p99 が約 8〜9% 低い。
4. 自発的なスイッチは glibc の速い回の約 1/3。
5. 最大 RSS は glibc 比で mimalloc +133%、jemalloc +18%。

## 5. 推測（確かめていない）

- 遅い回が消えたのは、確保と解放の大半がスレッドごとの領域で済み、glibc のアリーナのような共有ロックに当たりにくいため、と読むのが自然。各アロケータの内部は見ていない。
- 速い回でも RPS が高い理由の候補は 2 つ。(a) glibc では速い回にもロック待ちが少しある（0.42%）。(b) 確保・解放そのものの命令数が少ない。ロック待ちの量だけでは 7〜9% に足りないように見えるので、(b) の寄与が大きそうだが、分けて測っていない。
- #1140 の mimalloc の RSS の増加（+33〜58%）より今回の +133% が大きいのは、起動直後の短いプロセスで、起動時に確保する分の比率が高いためかもしれない。セル・プロセスの寿命が違うので、直接は比べられない。

## 6. 結果の扱い（利用者向けの案内か、計測条件か）

**判断: 利用者向けの案内の材料として扱う。計測条件（`core-bench`・ADR-1）は変えない。本体へ `#[global_allocator]` は入れない。**

- 計測条件にしない理由: ADR-1 は既定の構成同士（fandhe も actix もシステムアロケータ）を比べる。fandhe の側だけ替えると、比較がアロケータの差を含む。遅い回は中央値で扱えており、既定の利用者が見る挙動を隠すべきでもない。
- 本体に入れない理由: アロケータの選択は利用側のバイナリの責務で、ライブラリが固定すると pay-for-what-you-use に反する（`issue1292-sweep-low-rps.md` 7 節・#1140 と同じ判断）。
- 案内に書ける範囲: 「約 3.5 KB の応答・毎回張り直し・2 ワーカの飽和負荷」で、RPS・p99 の揺れが減り中央値も上がったこと。代わりに、RSS（とくに mimalloc）と、次の増分（`issue1140-allocator.md` の値）を払うこと。

| 増分（#1140） | mimalloc | jemalloc |
|---|---:|---:|
| 依存の Rust の unsafe（箇所） | 35 | 133 |
| 同梱の C/C++（行） | 43,867 | 106,068 |
| バイナリサイズ | +16.5% | +54.8% |

- 1 組・1 日・1 セルの結果だけで**採用は勧めない**。本 PR では利用者向けの文書を変えない。案内を足すなら別の issue で扱う（提案だけ。起票しない）。

## 7. 受け入れ基準との対応

| 受け入れ基準 | 対応 |
|---|---|
| 各腕を独立セッション・プロファイル付きで測れる。テストあり | #1324（`alloc-compare.sh run --sessions`）・#1327（集計）で対応済み |
| 計測の前に見積もりを示して費用承認を得る | #1320〜#1322 の 3 件合計 9 USD を上限に、計測の前にユーザーの承認を得た |
| glibc・mimalloc・jemalloc を測り、結果をコミット | 2 節、`data/issue1321/` |
| 遅い回・ロック待ち・自発的 ctxt/s・RPS・CPU/req・RSS の表、観測と推測の分離 | 2 節・4 節・5 節 |
| glibc で再現したかの記録 | 3 節（再現した。k = 21/160） |
| 案内・計測条件のどちらで扱うかの判断 | 6 節（案内の材料。本体は変えない） |
| 後始末の記録 | 8 節 |

## 8. 計測条件・費用・後片付け

- VM 組・commit・負荷の条件・プロファイルの採り方は `issue1320-malloc-arena-max.md` 8 節と共通。窓は c=256・10 秒（warmup 2 秒）。
- 腕の順序: セッションごとに 4 腕を回転させ、4 セッションごとに向きを反転（`round_order`。8 セッションで 1 周、80 回で 10 周）。#1140 もラウンドごとに順を入れ替えたが、#1140 は 6 ラウンドで 1 プロセスを 3 セルに使い回した。本書は**毎回再起動**する。
- 実行ファイル（sha256 の先頭 12 桁）: glibc・glibcaa `76bc7c3b3aff`、mimalloc `ab889a6a936e`、jemalloc `2561375c4ca3`。
- 費用の見込みは、試し測り 0.42 USD（約 12 分）、本計測 2.65 USD（約 77 分）。請求額ではない。3 件の合計は 7.52 USD（上限 9 USD）で、段階ごとの表は #1320 の報告書 8 節。
- 後片付け: VM → NAT → Router の順に削除し、instances・disks・addresses・resource-policies・routers の 5 種とも rc=0・0 件・stderr 0 バイトだった（出力と確認の経緯は #1320 の報告書 8 節）。ネットワーク・サブネット・ファイアウォールは残した。

## 9. 再現

```bash
bash benches/alloc-compare.sh run <run-id> --out-dir <out> --sessions 80 --profile on
python3 -I benches/lib/lock_profile.py --input <out>/profile/large-rc.tar.gz --client-out <out>/sessions/client-1.out --label alloc80   # --format summary で腕ごとの数
bash benches/baseline-2host.sh profile-compare --profile-tar <out>/profile/large-rc.tar.gz --client-out <out>/sessions/client-1.out --slow-factor 0.975 --top 20
```

CPU/req・RSS（`sessions-cpu-rss.csv`）の計算。引数は `<out>/sessions/client-1.out <out>/sessions/server-1.log`、リポジトリのルートで実行する:

```python
import csv, sys
sys.path.insert(0, "benches/lib")
import baseline_2host as b
c, s = b.parse_log(sys.argv[1]), b.parse_log(sys.argv[2])
pin = ["cpu%d" % x for x in b.parse_cpus([m for m in s["META"] if m.get("kind") == "server"][0]["cpus"])]
w = csv.writer(sys.stdout, lineterminator="\n")
w.writerow("impl session rps proc_cpu_us machine_cpu_us pinned_cpu_us rss_max_kb p99_us min_core_pct lg_cpu_pct errors".split())
for p in sorted(c["POINT"], key=lambda p: (p["impl"], p["round"])):
    i, t0, t1, n = p["impl"], p["t0_ms"], p["t1_ms"], p["rps"]
    ws = b.window_stats(s["CPU"], s["PROC"], i, t0, t1, pin)
    q = [r for r in s["PROC"] if r[1] == i and t0 <= r[0] <= t1]  # (時刻 ms, 腕, utime, stime, RSS kB)
    us = lambda j, sec: "%.3f" % (j / b.CLK * 1e6 / (n * sec))
    w.writerow([i, p["round"], "%.1f" % n, us(sum(q[-1][2:4]) - sum(q[0][2:4]), (q[-1][0] - q[0][0]) / 1000),
                us(ws["busy_all_jiffies"], ws["dt_s"]), us(ws["pinned_busy_jiffies"], ws["dt_s"]), max(r[4] for r in q),
                "%.0f" % p["lat"]["p99_us"], "%.2f" % ws["min_core_pct"], "%.2f" % p["lg_cpu_pct"], p["non_2xx"] + p["conn_errors"]])
```

2 節の表（コミット済みの CSV から）:

```bash
python3 -I - benches/reports/data/issue1321/{sessions-lock,sessions-cpu-rss}.csv <<'EOF'
import csv, statistics as st, sys
lock, cpu = (list(csv.DictReader(open(f))) for f in sys.argv[1:])
for a in ("glibc", "glibcaa", "mimalloc", "jemalloc"):
    l, c = [r for r in lock if r["impl"] == a], [r for r in cpu if r["impl"] == a]
    m = lambda k: st.median(float(r[k]) for r in c)
    slow = [r for r in l if r["slow"] == "1"]
    print(a, len(l), "slow", len(slow), "slow+sig", sum(r["signature"] == "1" for r in slow), "rps %.0f proc %.2f machine %.2f pinned %.2f" %
          (m("rps"), m("proc_cpu_us"), m("machine_cpu_us"), m("pinned_cpu_us")), "rss %.1f p99 %.0f" % (m("rss_max_kb") / 1024, m("p99_us")))
EOF
```

## 10. 逸脱・限界

- **計測中に VM でコマンドを 1 回実行した**（ディスクの空きを見る `df`）。記録は「開始から約 135 分」だけで、正確な時刻は残っていない。135 分ちょうどなら重なるのは前後のセッション 43 の窓で、どれも遅い回ではない。
  ただし前後 1 分（134〜136 分）まで広げると、glibc のセッション 42（遅い回・シグネチャあり）が入る。この回を除いても k = 20 で、判定は変わらない。
- 事前登録の基準の変更は無い。2 節の CPU/req・RSS・p99 の表、2.1 節の速い回同士の比は記述の追加で、判定には使っていない。
- 1 組・1 日・1 セル（c=256）の観測。0/80 は、割合が約 3.7% までなら残っていてもおかしくない。
- `alloc-ref` は `core-bench` と同じソースを使うが、別の実行ファイル。#1320 の `fandhe` の値と絶対値は比べない。
- アロケータは既定の設定のまま。長時間動かしたときの RSS・断片化は測っていない。

## 11. 成果物と生データ

`benches/reports/data/issue1321/`（匿名化で書き換えたフィールドは無い。JSON は差分を小さくするため改行と字下げだけを詰めた。キーと値はツールの出力のまま）:

- `sessions-lock.csv`: 回ごとのロック待ち・ctxt/s・RPS（320 回。CPU/req の列は、この入力では空欄）
- `sessions-cpu-rss.csv`: 回ごとの CPU/req・RSS・p99・最小コア busy（320 回）
- `profile-summary.json`: 腕ごとの VM 指標（`session-profile/v1`）。`lock-callers.csv`: glibc 系のロック待ちの直接の呼び出し元（数え方は #1320 の報告書 11 節）
- 関数ごとの速い回と遅い回の比較（`profile-compare`）は、本書の表に使っていないので入れていない。9 節のコマンドで生の tar から作れる

生ログとプロファイルの tar は git に入れず、リポジトリの外に保管（sha256）:

| 対象 | sha256 |
|---|---|
| 本計測 client | `9e58b35849ae847596e213b1724c5289f9879be751f8fbc0f90d15866c626af9` |
| 本計測 server | `dd0549b187d128636858ccc44f848f76b296a3e0d4e973930b3513a53a6b88f0` |
| 本計測 プロファイル tar | `99cb3b91c913b36f140b3d83eb5b304f5e1a37ce091540f509389d08410f3197` |
| 試し測り client | `6be092f581ba8e89dbb45048633afe88f8dd7908a10034416936edb2b6782c2e` |
| 試し測り server | `b05f44d79f3a3d2bcf9973682e94dac9714fef1040088ef3c9ecca2797a9a8ab` |
| 試し測り プロファイル tar | `34914f9e1f3f6180af53fe4154b27c301fde96adaad570915c68e6734713173b` |
