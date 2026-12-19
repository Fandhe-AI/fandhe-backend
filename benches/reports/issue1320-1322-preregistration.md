# #1320〜#1322: 計測の前に固定する判定基準（事前登録）

#1320（`MALLOC_ARENA_MAX`）・#1321（mimalloc・jemalloc）・#1322（スイープの再起動・採取）の GCP 計測について、**計測を始める前に**判定基準・閾値・手順・費用の上限を固定した文書です。
計測の後に基準を変えるときは、この文書を書き換えず、報告書に「事後の変更」として理由とともに書きます。**手動専用**（CI には配線しない）。

- 閾値はすべて**暫定**です。#1313 の 1 組・1 日・240 回の観測（`issue1313-large-rc-profile.md` 3.3 節）から決めた値で、VM 組や日が変われば揺れます。
- 判定は「支持・不支持・保留（判定できない）」のどれかで記録します。断定はしません。
- 報告書では**観測と推論を分けて書きます**。観測はデータから直接言えること（回数・割合・中央値）、推論は機序についての解釈です。推論には「推測」と明記します。

## 1. 共通の定義

本書の基準には、計画として受け取ったものと、本書で足したものがあります。本書で足したものは、計測の前にユーザーの確認を受けます。

- 本書で足した基準: 1.2 節の「欠けた回が 5% を超えたら判定できない」、2.3 節の支持・不支持の閾値（75%・25%）、2.4 節の 5 条件、4.3 節の候補 A の「3 窓のうち 2 窓」と不支持の条件、6 節の試し測りの合格条件（`measured` が 7 以上）
- 計画として受け取った基準: 遅い回の定義（#1320・#1321）、シグネチャの閾値、#1321 の再現ゲートの帯と「消えた」の定義、#1322 の低いスイープの定義、見積もり（5.2 節の計画の値）・上限・削る順序

### 1.1 回ごとの指標（`benches/lib/lock_profile.py`）

`profile-pack` の tar（または展開したディレクトリ）を 1 つ読み、窓（`profile_tag`）ごとに次の値を CSV にします。定義は #1313 の `data/issue1313/sessions-lock.csv` と同じです。

| 列 | 定義 |
|---|---|
| `samples` | 窓の全サンプル数（`stacks.folded.gz` の全クラス。idle・kthread・other を含む） |
| `lll_lock_wait_pct` | スタックのどこかに `__lll_lock_wait_private` の枠を含むサンプルの割合（%、包含） |
| `futex_pct` | 名前が `futex` で始まる枠（`futex_wait`・`futex_wake` など）を含むサンプルの割合（%、包含）。`__x64_sys_futex`・`do_futex`・`…::futex::Mutex>::lock_contended` は数えない |
| `server_vol_ctxt_per_s` | サーバのプロセスの自発的なコンテキストスイッチ（`profile.json` の `vm.task_ctxt.voluntary`）÷ 窓の長さ（`vm.window_s`） |
| `server_nonvol_ctxt_per_s` | 同じく非自発的なスイッチ（`vm.task_ctxt.nonvoluntary`） |
| `slow` | RPS < 中央値 x 0.975（中央値は 2〜4 節の各 issue の定義に従う） |
| `signature` | `lll_lock_wait_pct` > 0.5 かつ `server_vol_ctxt_per_s` > 6,000 |

- この定義で #1313 の生の tar（リポジトリ外、sha256 `0204fb76…`）を読み直すと、`sessions-lock.csv` を**バイト単位で再現できた**（`--format issue1313`。240 行）。
- シグネチャの閾値（0.5%・6,000/s）は、#1313 の速い回 149 回の最大値（ロック待ち 0.25%、自発的 ctxt/s 4,189）と遅い回 11 回の最小値（0.81%、7,349）の間に置きました。
- `__lll_lock_wait_private` は glibc の内部の関数です。mimalloc・jemalloc の腕では、ロック待ちがあってもこの名前では出ない可能性があります。そのため #1321 の「消えた」の判定には、自発的 ctxt/s だけを使います（3.3 節）。

### 1.2 欠けた回の扱い（フェイルクローズ）

- perf が採れない・畳み込みが部分的・壊れているといった回は、`state` に理由が入り、値は空欄になります（0 としては数えません）。
- 「欠けた回」は、シグネチャを決められない回です。perf・畳み込みの欠けに加え、`state` が `ok` でも自発的 ctxt/s（`task_ctxt`）が読めない回を含みます。
  - `--format summary` では、決められた回を `measured`、欠けた回を `unavailable` に数えます（`sessions` = `measured` + `unavailable`）。ctxt/s だけの欠けは `ctxt_unavailable` にも出ます。
- 再現ゲートの回数（`k`）には、欠けた回を**数えません**。数が減る向き、つまり保守側に倒れます。
- 「消えた」は、遅い回でシグネチャを決められない回（`slow_unavailable`）が 1 回でもあれば宣言しません。その腕は保留にします。
  - `slow_unavailable` は、ロック待ちか自発的 ctxt/s のどちらかが欠けた遅い回を数えます。「消えた」に要るのは ctxt/s だけなので、必要より広く（保守側に）数えています。
- RPS（`BL-POINT` や `adr1-judge.json` の行）か基準の中央値が無く、遅い回かどうかを決められない回は、`slow_undetermined` に数えます。
  - 再現ゲートの `k` には数えません（保守側）。
  - 「消えた」は、その腕に `slow_undetermined` が 1 回でもあれば宣言しません。その腕は保留にします。
- 系統または腕ごとに、欠けた回（`unavailable`）か遅速を決められない回（`slow_undetermined`）のどちらかが 5% を超えたら（80 回なら 5 回以上）、その段は計測の不備として「判定できない」とします。

### 1.3 ブロックが完了したかの確かめ方

`adr1-judge.sh run` は、採取あり・`MALLOC_ARENA_MAX` ありの回では、設計どおり BLOCKED の**終了コード 2** で終わります。一方、引数や前提の誤り（`die_usage`）でも同じ終了コード 2 になります。そのため、終了コードだけでは完了を判断しません。次の 3 つがすべてそろったときに、完了とみなします。

1. `<out>/adr1-judge.json` がある
2. `<out>/profile/large-rc.tar.gz` がある
3. 標準エラーに `エラー:` で始まる行が無い

`alloc-compare.sh run` は、正常に終わると終了コード 0 で `run 完了:` を出します。加えて、`<out>/profile/large-rc.tar.gz` と `<out>/sessions/client-1.out` がそろっていることを確かめます。

## 2. #1320: `MALLOC_ARENA_MAX` を変えて遅い回とロック待ちを比べる

### 2.1 計測

- **構成**: ABCBA の 5 ブロック。設定は `MALLOC_ARENA_MAX` = 1 → 2 → 既定 → 2 → 1、セッション数は 10 / 10 / 20 / 10 / 10。
- **コマンド**: `ADR1_SESSIONS=<n> adr1-judge.sh run <run-id> --out-dir <dir> --cells large-rc --profile on [--malloc-arena-max N] [--resume]`
  - `run` に `--sessions` は無く、セッション数は環境変数 `ADR1_SESSIONS` で渡します（未指定は 40）。ブロックごとに 10 / 10 / 20 / 10 / 10 を必ず指定します。
- **out-dir**: ブロックごとに新しい `--out-dir` を使います。
- **2 ブロック目以降**: b1 の `sweep/client-1.out`・`sweep/server-1.log`・`build-ref.json` を新しい out-dir へ写し、`--resume` で続けます。こうすると事前のスイープを省けます。
  - この経路は、本書と同じ PR でオフラインで試験しました。偽の `infra/run.sh` を使い、#1313 の実ログでも確かめています（8 節）。
- **ブロックの回数**: 設定ごとに、fandhe 系（fandhe + 番兵）は既定が 40 回、1 と 2 がそれぞれ 40 回（2 ブロック x 10 セッション x 2 系統）です。actix は 1 と 2 がそれぞれ 20 回、既定が 20 回です。
- `MALLOC_ARENA_MAX` は actix の子プロセスにも渡ります。そのため、actix の値は設定ごとに読み、環境の基準には既定のブロック（C）の actix だけを使います。
- セッション数 10 は 3 系統の回転・反転の 1 周期（6 回）の倍数ではありません。そのため、測定位置にわずかな偏りが残ります。偏り方は 5 ブロックとも同じです（観測には影響しうる、と記録だけします）。

### 2.2 遅い回の定義

- 遅い回 = その回の RPS < **同じ日の既定設定（C ブロック）の系統別の RPS 中央値 x 0.975**。
- 中央値は C ブロックの `adr1-judge.json` から取ります（`lock_profile.py --ref-judge-json <C>/adr1-judge.json`）。C ブロック自身の回も、同じ中央値で数えます。

### 2.3 判定（主な比較は `MALLOC_ARENA_MAX=1` 対 既定、fandhe 系 40 回ずつ）

機序の仮説 H は「2 本の tokio ワーカが同じアリーナを共有した回でロック競合が起きる」です。`MALLOC_ARENA_MAX=1` では全スレッドが 1 つのアリーナを共有するので、H が正しければ、ほぼ毎回シグネチャが出るはずです。

| 判定 | 条件（すべて fandhe 系） |
|---|---|
| H を**支持** | 1 のシグネチャ率 ≥ 75%（≥ 30/40）、**かつ** C のシグネチャ率 ≤ 25%（≤ 10/40）、**かつ** 1 の RPS 中央値 < C の中央値 x 0.975 |
| H を**不支持** | 1 のシグネチャ率 ≤ C のシグネチャ率（1 にしてもロック待ちが増えない） |
| **保留** | 上のどちらでもない。たとえばロック待ちは増えたが RPS が下がらない場合は、「競合は起きるが遅さの主因とは言えない」として保留し、値を記録する |

- `MALLOC_ARENA_MAX=2` は探索的な比較です。アリーナ 2 つに主スレッドと 2 本のワーカがどう割り当たるかを予測できないため、遅い回の割合・シグネチャ率・RPS・CPU/req を記録するだけにし、支持・不支持には使いません。
- 遅い回の割合（`slow`）も設定ごとに記録します。ただし、遅い回の数は少ないので（#1313 で約 7%）、40 回同士の頻度の差は検出しにくいです。例として、既定で 3 回、1 で 0 回でも、片側 Fisher の p は約 0.12 です。そのため頻度の差だけでは判定しません。

### 2.4 同じ日の既定設定と比べて「判定できない」とする条件

次のいずれかに当たれば、#1320 全体を「判定できない」と記録し、2.3 節の判定はしません。

1. C ブロックが完了していない（1.3 節）、または欠けた回が 5% を超える（1.2 節）
2. C の fandhe 系のシグネチャ率が 50% を超える。基準の側が #1313 と違う状態で、対比できないため
3. C の fandhe 系の遅い回が 25% を超える。基準の中央値そのものが遅い回に引きずられているため
4. C の actix の遅い回が 3/20 以上。#1294 のような環境側の揺れの可能性があるため
5. 同じ設定の 2 ブロック（b1 と b5、b2 と b4）で、fandhe 系のシグネチャ率が 50 ポイント以上違う。時間で変わる揺れの可能性があるため

## 3. #1321: mimalloc・jemalloc（alloc-ref）で large-rc のセッションを測る

### 3.1 計測

- `alloc-compare.sh run --sessions 80 --profile on` で 4 腕（glibc・番兵 glibcaa・mimalloc・jemalloc）を測ります。腕ごとに 80 回、毎回再起動し、順序は回転・反転させます。
- 本計測の前に、試し測りを 1 回行います（6 節）。

### 3.2 遅い回とゲート

- 遅い回 = その回の RPS < **自分の腕の RPS 中央値 x 0.975**（`lock_profile.py --client-out <out>/sessions/client-1.out`）。
- **glibc の再現ゲート**: glibc と番兵の 160 回のうち、遅い回**かつ**シグネチャあり（ロック待ち > 0.5% かつ自発的 ctxt/s > 6,000）の回数を `k` とします。

| `k`（/160） | 扱い |
|---|---|
| 3 未満 | **保留**。glibc の腕で遅い回が再現していないので、比較の結論を出さない |
| 3〜7 | **再現したが「消えた」とは言えない**。mimalloc・jemalloc が 0/80 でも、p ≥ 0.056 |
| 8 以上 | **判定できる**（下の 3.3 節） |

片側 Fisher の p です。シグネチャの回が glibc 系 160 回に `k` 回あり、比べる腕の 80 回に 0 回のとき、全 240 回のうち `k` 回がすべて glibc 系に入る確率で、超幾何分布から p = C(160, k) / C(240, k) と計算します。

| `k` | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| p（0/80 のとき） | 0.294 | 0.195 | 0.129 | 0.085 | 0.056 | 0.037 | 0.024 | 0.016 | 0.010 | 0.007 |

- `k` = 8 で初めて p < 0.05 になります。
- mimalloc と jemalloc は腕ごとに別々に判定し、多重比較の補正はしません。参考として、Bonferroni（0.025）で両方の腕を同時に言うには、`k` ≥ 9 が要ります。

### 3.3 「消えた」の定義

- mimalloc・jemalloc の腕で、**遅い回かつ自発的 ctxt/s > 6,000 の回が 0/80** のとき、その腕では遅い回が「消えた」とします。ロック待ち（`__lll_lock_wait_private`）は glibc 固有の名前なので、ここでは使いません。
- 条件:
  - `k` ≥ 8（3.2 節）
  - その腕の遅い回で、自発的 ctxt/s が欠けた回が 0（1.2 節）
  - その腕で、遅い回かどうかを決められない回（`slow_undetermined`）が 0（1.2 節）
- 注記（判定は変えない）: その腕の速い回の自発的 ctxt/s の中央値も記録します。アロケータが変わると平常時のスイッチの水準も変わりうるため、中央値が 6,000 に近い・超える腕では、「消えた」の読みにその旨を添えます。
- 1 回以上あれば「消えていない（x/80）」と記録します。そのうえで、遅い回の割合を glibc 系と並べます。
- RSS・CPU/req・p99 は腕ごとに記録します。ただし、速さだけで推奨はしません（#1140 の RSS 増を参照）。

## 4. #1322: スイープの再起動と採取

### 4.1 計測

- (a) 再利用スイープ: `adr1-judge.sh run --sweep-only --sweep-profile on`
- (b) 再起動スイープ: 同じコマンドに `--sweep-restart cell` を付ける
- どちらも新しい `--out-dir` で測ります。
- 計画は a1・b1 の 1 回ずつです。追加の a2 は、削る順序の最初の対象です（5.3 節）。

### 4.2 低いスイープの定義

- 低いスイープ = そのスイープの **fandhe の large-rc・c=256 の RPS（3 窓の中央値）< 0.95 x 同じ回の actix の large-rc・c=256**。
- 値は `<out>/sweep-preflight.json` の `rps_by_conns` から読みます。

### 4.3 判定

- **候補 A（同じ機序の深い版）**: 低いスイープがあった回で判定します。fandhe の large-rc・c=256 の 3 窓を、`lock_profile.py --input <out>/profile/sweep.tar.gz --client-out <out>/sweep/client-1.out` の `conns` 列で選びます。
  - 3 窓のうち 2 窓以上でシグネチャあり: A を**支持**
  - 3 窓とも `lll_lock_wait_pct` ≤ 0.25%（#1313 の速い回の範囲）: A を**不支持**
  - それ以外: **保留**
- **候補 B（プロセスの履歴）**: a1・b1 が 1 回ずつでは頻度の差を言えないので、**この予算では判定しない**（「判定できない（回数不足）」と記録する）と事前に決めておきます。a1 だけが低い、といった観測は記録だけにします。
- 低いスイープが 1 回も出なければ、A も「判定できない」と記録します（#1313 の VM 組では低値が出なかった）。
- 採取ありのスイープは、設計どおり診断用です（preflight は終了コード 2、判定は BLOCKED）。値は採取なしのスイープと直接は比べません。

## 5. 実行順序・見積もり・上限

### 5.1 順序と構成

- 1 つの VM 組で、#1320 → #1321 → #1322 の順に測ります。
  - サーバ VM: c3-standard-8、CPU 1,2 固定
  - 負荷生成 VM: c4-standard-16
- 上限は次のとおりです。
  - VM の上限寿命: `BENCH_GCP_MAX_RUN_DURATION=250m`
  - 予算の上限: `BENCH_GCP_RUN_BUDGET_USD=9`

### 5.2 見積もり（計画時の値）

| ステージ | 費用（USD） | VM 稼働（分） |
|---|---:|---:|
| #1320（ABCBA の 5 ブロック） | 2.90 | 84 |
| #1321（80/腕） | 2.80 | 81 |
| #1322（a1 + b1） | 1.42 | 41 |
| 後片付け | 0.10 | - |
| **計画の合計** | **7.22** | **206** |
| （別枠）#1321 の試し測り（6 節。a2 を削って充てる） | 約 0.35（本書の見積もり） | 約 10 |

- 試し測りの費用は計画の値ではなく、本書で #1320 の単価（2.90 USD / 84 分 ≒ 0.035 USD/分）から 10 分ぶんを見積もった値です。
- 追加のスイープ a2 は計画の合計 7.22 USD に含まれていません。a2 は行わず、その分を試し測りに充てます。
- 試し測りを足すと約 7.57 USD・約 216 分です。上限 9 USD・250 分に対して、余裕はそれぞれ約 1.4 USD・約 34 分です。

### 5.3 削る順序

1. #1322 の追加スイープ a2 を最初に削ります（上の見積もりでは削り済み）。
2. それでも足りなければ、#1322 の a1・b1 を減らす前に**止めて、ユーザーに再承認をもらいます**。
3. #1320・#1321 を先に縮めることはしません。
   - 例外は VM の寿命だけです。残りの寿命が次のステージの見積もりに足りないときは、そのステージを縮めるか止めます。その場合は報告書に記録します。

## 6. #1321 の試し測り（本計測の前、約 10 分）

1. `alloc-compare.sh run <run-id> --out-dir <新しい out-dir> --sessions 8 --profile on` を実行します。
2. 回収した `<out>/profile/large-rc.tar.gz` を手元で読みます。

   ```bash
   python3 -I benches/lib/lock_profile.py --input <out>/profile/large-rc.tar.gz \
     --client-out <out>/sessions/client-1.out --format summary --label trial
   ```

3. 次の 3 つがそろえば、本計測（`--sessions 80`）へ進みます。
   - 4 腕（glibc・glibcaa・mimalloc・jemalloc）の行がある
   - 各腕の `sessions` が 8、`measured` が 7 以上
   - ツールの終了コードが 0
4. そろわなければ、本計測へ進みません。#1322 へ進むか止めるかは、ユーザーに確かめます。
5. 試し測りの回は判定に使いません（記録だけ）。

## 7. 集計のコマンド（計測の後）

```bash
# #1320: ブロックごと（C の中央値を基準にする）。source 列にブロック名を入れて連結する
python3 -I benches/lib/lock_profile.py --input <bN>/profile/large-rc.tar.gz --judge-json <bN>/adr1-judge.json \
  --ref-judge-json <C>/adr1-judge.json --label bN [--no-header] >> <手元の CSV>
# #1321: 腕ごとの数（slow_signature が k の材料、slow_vol_ctxt が「消えた」の数）
python3 -I benches/lib/lock_profile.py --input <out>/profile/large-rc.tar.gz --client-out <out>/sessions/client-1.out --format summary
# #1322: 窓ごと（conns 列で c=256 を選ぶ）
python3 -I benches/lib/lock_profile.py --input <out>/profile/sweep.tar.gz --client-out <out>/sweep/client-1.out --label a1
```

- ツールの出力は匿名化の検査（IPv4・ホームのパス）を通ったものだけです。生の tar とログはリポジトリに入れず、sha256 だけを報告書に残します。
- `profile-compare`（速い回と遅い回の差）は、従来どおり `baseline-2host.sh profile-compare` で求めます。

## 8. 計測の前にオフラインで確かめたこと（本書と同じ PR）

- **`--resume` でスイープを写す経路**（`scripts/tests/test_bench_adr1_resume.py`）: 偽の `infra/run.sh` を置いた作業用の benches で `run` を実際に回しました。
  - 新しい out-dir（スイープと `build-ref.json` だけを写したもの）に対して `--resume` を `--malloc-arena-max 2` あり・なしで実行すると、次のようになりました。
    - スイープの measure は呼ばれない。ビルドも省かれる
    - `sweep-check` と `build-ref.json` の照合が通る
    - MALLOC_ARENA_MAX の記録が無いスイープのままでも拒否されない
    - セッションの serve にだけ `--malloc-arena-max 2` が渡る
    - 判定は BLOCKED（`profiled_sessions`、`malloc_arena_max_set`）で、`adr1-judge.json` とプロファイルの tar ができる
  - 拒否されることも確かめました。
    - 完了済みの out-dir への別の設定での `--resume`
    - `build-ref.json` の不一致
    - 再起動ありのスイープを写した場合
  - #1313 の実ログ（スイープ・セッション・`build-ref.json`）でも、同じ経路が通りました（手元だけで実行し、コミットしていない）。不具合は見つかっていません。
- **alloc-compare の成果物の形式**: `alloc-compare.sh serve` は `--profile` を `baseline_2host.py serve` へそのまま渡します。また `drive-sessions` は `baseline-2host.sh drive --sessions` を使います。そのため、タグ（`s%04d-large-rc`）・`profile.json` のキー・tar の構成（`<タグ>/<腕>/profile.json`・`stacks.folded.gz`・`vm.json`）は adr1-judge と同じです。4 腕の名前で `session_profile.pack` を通したフィクスチャを、`lock_profile.py` が読めることをテストで確かめました（`scripts/tests/test_bench_lock_profile.py`）。
