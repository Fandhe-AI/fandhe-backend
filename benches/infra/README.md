# benches/infra: gcloud で計測用 2 台構成を作って消す

サーバ VM と負荷生成 VM を GCP に 1 回限りで作り、計測し、消します（イシュー #1077、
ホスト判定は #1076）。**手動実行専用**で、CI・schedule・GitHub Actions には配線しません。
Terraform は使わず、`gcloud` だけで動きます。
M1〜M5 を通しで再現する手順は [`../README.md`](../README.md) の「再現手順と公開物」節。

## 構成（#1076 で承認された範囲）

- c3 または c4 の固定 vCPU を 2 台。同一ゾーン、内部 IP で通信
- サーバは 8 vCPU 固定、クライアントは 8〜16 vCPU でサーバ以上（範囲外は exit 2 で拒否。上書き手段なし）
- 1 回 10 USD 以下、月 50 USD 以下。評価は同じ日・同じ VM での相対比較
- 作る資源は VM 2 台（と任意の近接配置ポリシー 1 つ）だけ。ファイアウォール・NAT・静的 IP は作らない

## 前提

- 手元の `bash` は 4.4 以上（`create`・`run`・`compare-gcp.sh` は、それより古い bash を資源の作成前に exit 2 で拒否する）。
  macOS 標準の `/bin/bash` は 3.2 なので `brew install bash` で入れる。`destroy`・`verify-clean` は 3.2 でも動く
- `gcloud` を導入し、利用者自身が `gcloud auth login`（または ADC）で認証済みであること。
  サービスアカウントの鍵ファイルは使いません。リポジトリに鍵・値は置きません
- 権限: Compute Instance Admin (v1)・Service Account User・IAP-secured Tunnel User・
  OS Login（`roles/compute.osAdminLogin`）。予算作成は請求先アカウントの Billing 権限
- ネットワーク（本スクリプトは作りません）: IAP からの SSH（`35.235.240.0/20` の tcp:22）と、
  VM 間の内部通信を許可するファイアウォール規則。外部 IP なしにするなら Cloud NAT
  （`BENCH_GCP_EXTERNAL_IP=none`）
- 計測対象の commit は **push 済み**であること（VM が clone する）

## 環境変数

必須（既定値なし。推測で値を埋めない）: `BENCH_GCP_PROJECT`、`BENCH_GCP_ZONE`。

| 変数 | 既定 | 内容 |
|---|---|---|
| `BENCH_GCP_SERVER_MACHINE` / `BENCH_GCP_CLIENT_MACHINE` | `c3-standard-8` | `c3\|c4-(standard\|highcpu\|highmem)-N` のみ |
| `BENCH_GCP_BOOT_DISK_TYPE` | c3: `pd-balanced`、c4: `hyperdisk-balanced` | c4 の既定は gcloud の help では確認できないため要実機確認 |
| `BENCH_GCP_BOOT_DISK_SIZE` | `50GB` | 10GB〜100GB のみ。種別は `pd-balanced` / `hyperdisk-balanced` のみ許可 |
| `BENCH_GCP_IMAGE_FAMILY` / `BENCH_GCP_IMAGE_PROJECT` | `ubuntu-2404-lts-amd64` / `ubuntu-os-cloud` | |
| `BENCH_GCP_NETWORK` / `BENCH_GCP_SUBNET` | `default` | |
| `BENCH_GCP_EXTERNAL_IP` | `ephemeral` | `none` で `--no-address` |
| `BENCH_GCP_SINGLE_VM` | `0` | `1` で `create` がサーバ VM だけを作る（クライアント不要の用途。近接配置とは併用不可。費用見積もりもサーバ分のみ） |
| `BENCH_GCP_COMPACT_PLACEMENT` | `0` | `1` で近接配置ポリシー（下記） |
| `BENCH_GCP_MAX_RUN_DURATION` | `4h` | VM 自身の上限（`^[0-9]+[hm]$`） |
| `BENCH_RUN_TIMEOUT` | `210m` | 手元の計測期限。上の値より短く |
| `BENCH_IAP_WAIT_SEC` / `BENCH_IAP_POLL_SEC` | `600` / `15` | 作成直後の VM へ IAP で入れるまで待つ上限・間隔（秒）。非負整数のみ、それぞれ 3600・600 以下。不正値は VM の作成前に拒否 |
| `BENCH_GCP_RUN_BUDGET_USD` | `10` | 1 回の上限。10 超は拒否 |
| `BENCH_GCP_USD_PER_VCPU_HOUR` | `0.08` | 見積もり用の安全側単価。0.08 未満は拒否（費用上限の検査を弱められない） |
| `BENCH_RUN_ID` | 自動生成 | ラベル・VM 名に使う |
| `BENCH_GIT_REF` | `git rev-parse HEAD` | 40 桁 SHA |
| `BENCH_INFRA_OUT_BASE` | `benches/out/infra` | 回収先の親ディレクトリ（`..` を含まない絶対パスのみ）。セルフテストが一時ディレクトリを指定し、実際の計測の成果物に触れないために使う。measure は開始時に `<親>/<run-id>/` の前回の client.out・server.log を消す |
| `BENCH_SERVER_CMD` | なし | サーバ VM で背景起動するコマンド（待たずにクライアントへ進む） |
| `BENCH_SERVER_PORT` | なし | 指定時、クライアントからサーバの内部 IP のこのポートへ到達できるまで最大 300 秒待つ（届かなければ失敗）。未指定ならクライアントのコマンド側でサーバの起動を待つこと。1〜65535 のみ許可 |
| `BENCH_GCP_SERVER_PMU` / `BENCH_GCP_CLIENT_PMU` | なし | perf の HW カウンタ用に `--performance-monitoring-unit` を付ける。`architectural` / `standard` のみ、その役割のマシン種が `c4-*` のときだけ（C3 は非対応、`enhanced` は 144/288 vCPU 型等に限られ 8〜16 vCPU では使えない）。未指定ならフラグを付けない |
| `BENCH_SERVER_CPUS` / `BENCH_CLIENT_CPUS` | なし | `measure` / `run` でサーバ・クライアントのコマンドを `taskset -c <一覧>` で包む（例 `0-3,6`。その VM の vCPU 範囲外・逆順は拒否）。未指定なら従来どおり |
| `BENCH_GCP_BILLING_ACCOUNT` | なし | `budget-alert` と予算有無の警告にのみ使用 |

## 使い方

```bash
export BENCH_GCP_PROJECT=<project> BENCH_GCP_ZONE=<zone>

# 実行内容の確認だけ（gcloud を呼ばない）
bash benches/infra/run.sh --dry-run run -- ./benches/bench-open-loop.sh

# 一括（作成 -> 計測 -> 削除 -> 残存 0 件確認。trap で必ず後始末）
bash benches/infra/run.sh run -- <クライアントで実行するコマンド>
```

クライアントでは `BENCH_SERVER_IP`（サーバの内部 IP）が渡されます。結果は
`benches/out/infra/<run-id>/`（client.out・server.log・env-manifest-*.json）へ回収されます。
個別実行: `create` -> `measure <run-id> -- <cmd>` -> `destroy <run-id>` -> `verify-clean`。
環境マニフェストは clone した木に `benches/lib/env-manifest.sh`（#1078）があれば実行し、
無ければ「未導入」を明示した JSON を残します。

### 負荷生成機の天井の較正（#1089）

```bash
BENCH_SERVER_CMD='bash benches/loadgen-ceiling.sh server' \
  bash benches/infra/run.sh run -- bash benches/loadgen-ceiling.sh client --install-oha
```

続けて `loadgen-ceiling.sh assemble` と `render`（`benches/README.md` 参照）。計測する commit は push 済みであること。

### 数時間の計測を切り離して走らせる（#1196）

`run` / `measure` はクライアントのコマンドを 1 本の ssh で同期実行するため、数時間の計測には向かない（認証切れ・切断で計測ごと失われうる）。
サーバ VM 1 台で数時間走らせる用途向けに、次のサブコマンドを持つ。いずれも `create` 済みの run-id を渡す（`BENCH_GIT_REF` は `prepare` で使う）。

| サブコマンド | 内容 |
|---|---|
| `prepare <run-id>` | サーバ VM に clone して導入する（`measure` の準備部分のみ） |
| `detach <run-id> <名前> -- <コマンド>` | 切り離して起動し、起動確認（pid ファイル）だけして戻る。背景化は `nohup` だけで、`cd ... && nohup ... &` とは書かない（`&&` のリスト全体が背景化されて ssh が出力を握り、計測の終了まで戻らない）。期限は `BENCH_RUN_TIMEOUT` と VM の残り寿命（回収の余裕 900 秒を引く）の小さい方 |
| `status <run-id> <名前>` | 短い ssh で状態（`none` / `running` / `exited`+`rc` / `lost`）を表示。exit 0=終了（rc 0）、3=実行中、1=rc 非 0・異常終了・ジョブ無し |
| `exec <run-id> -- <コマンド>` | 短いコマンドを同期実行して標準出力を返す（作業ディレクトリは `~/fandhe-backend`） |
| `put <run-id> <手元のファイル> <VM 上のパス>` / `get <run-id> <VM 上のパス> <手元のファイル>` | `~` 直下の相対パスで送受信する。`get` は既存の手元ファイルを上書きしない |
| `collect-profile <run-id> <VM 上の OUT_DIR> [server\|client]` | `profile-l1.sh` の `raw/`（と `summary.json` / `summary.md`）を VM 上で tar に梱包し、件数と sha256 を照合して `<OUT_BASE>/<run-id>/profile-l1/` へ回収する。tar は通常ファイルのみ・名前の許可パターンを展開前に検査する。回収先が既にあれば拒否（上書きしない）。失敗時は何も残さず再実行できる |

状態は VM の `~/detached/<名前>/`（`pid`・`started`・`out.log`・終了後に `rc`・`finished`）に残り、同じ名前のジョブが残っていれば `detach` は拒否する。
S3 での使い方は `benches/spikes/zero-tax/s3/README.md`「本番を 3 回の VM 実行に分ける」。オフラインのセルフテスト（偽の gcloud で ssh が出力を握らないことまで検査）は
`scripts/tests/run-bench-s3-handoff-tests.sh`。IAP 越しの `get` は実機で 11〜12 MB の tar を含む回収が約 10 秒だった（`benches/reports/issue1107-s3-resmoke.md`）。**実機では未確認**: 自己削除（`--max-run-duration`）との競合。

## 確実な停止（多段）

1. **trap**: `run` は INT/TERM/HUP/EXIT で `destroy` -> `verify-clean` を必ず実行。
   単独の `create` も、途中（2 台目の作成失敗・中断）で失敗した場合は作成済みの資源をラベルで削除します
   （成功時のみ残す）。run-id は作成前に標準出力へ出します。後始末は実行ごとの所有ラベル
   （`bench-owner`）と、作成に成功した近接配置ポリシーに限定し、同じ run-id の同時実行でも他の実行の資源を消しません
   （利用者が明示する `destroy <run-id>` だけが run-id 全体を対象にします）
2. **VM 自身の上限**: `--max-run-duration` + `--instance-termination-action=DELETE`。手元の機械やスクリプトが落ちても自動削除
3. **期限**: 手元は watchdog（`BENCH_RUN_TIMEOUT`）、VM 上は `timeout`（手元の watchdog の残り時間と、
   VM の作成時刻 + VM に設定された実際の `max-run-duration`（describe の値。取得できなければ計測しない）から求めた残り寿命の小さい方から算出）。
   `measure` は残り寿命が 150 秒未満なら計測を始めず失敗します（`create` から時間が経った run-id への
   単独 `measure` は新しい run-id で作り直してください）。`BENCH_WATCHDOG_SECONDS` はセルフテスト専用の
   上書きで通常は設定しません（1 以上のみ許可）
4. **残存 0 件の確認**: `verify-clean`（ラベルと名前の接頭辞で instances・disks・addresses・resource-policies を確認）。
   過去ランの消し忘れは `verify-clean --all` で検出

GitHub Actions から起動する場合は、本スクリプトは手動実行前提なので、導入するなら
`workflow_dispatch` 限定とし、`if: always()` の後始末ジョブで `destroy <run-id>` と
`verify-clean <run-id>` を呼んでください（現状は未導入）。

## 2 台構成の A/A（#1090）

`bash benches/infra/run.sh run -- ...` のサーバコマンドに `aa-mde.sh serve`、クライアントに `aa-mde.sh drive` を指定する。
回収した client.out・server.log は `aa-mde.sh assemble` で run-dir にする。手順と判定規則は `benches/reports/issue1090-aa-mde-2host.md`。

## 層 3 の退行判定を手元から回す（#1130）

専有機 2 台で M1 の退行を同じ run 内の比で判定し、結果を履歴に残す。手動専用で、定期実行・GitHub Actions には配線しない。
設計・判定規則・BLOCKED の理由コードは `docs/design/bench-regression-detection.md` 12 章。

```bash
export BENCH_GCP_PROJECT=... BENCH_GCP_ZONE=...   # 必須。cur の commit は push 済みであること
bash benches/regress-dedicated.sh run --dry-run --base-sha <40 桁 SHA>             # 実行計画と見積もりだけ（gcloud を呼ばない）
bash benches/regress-dedicated.sh run --base-sha <基準 SHA> --phase-base           # 初回: 基準を作る（PASS のときだけ Phase 基準になる）
bash benches/regress-dedicated.sh run [--alarm]                                    # 以後: 履歴の基準・直前の PASS と比べる。--alarm で警報を実際に起票
bash benches/regress-dedicated.sh history                                          # 基準・直前・連続 BLOCKED 数
bash benches/regress-dedicated.sh changepoint [--alarm]                            # 履歴だけから変化点を検知（GCP に触れない。run の後段でも走る）。点が足りなければ BLOCKED
```

- 履歴は `benches/reports/data/regress-dedicated/`（コミットは手動）、未加工の回収物は `~/.local/share/fandhe-regress-dedicated/`（リポジトリ外のみ）。
- `--alarm` の警報（`scripts/bench-alarm-issue.sh`）は、起票した issue の番号を `~/.local/state/fandhe-bench-alarm/issues.json`（リポジトリ外。`BENCH_ALARM_STATE` で変更）に記録し、
  直後の再実行でも同じ issue へ追記する。壊れていると警報を出さず止まるので、中身を確かめてから消す（#1291、設計 12.5）。
- 評価用など本番と分けたい履歴は、`REGRESS_HISTORY_DIR=<別ディレクトリ>` を指定する（履歴の読み書き・Phase 基準の参照はすべてこの変数に従う）。
  比べる基準の履歴エントリ（Phase 基準と、環境マニフェストの照合に使う `env-manifest.json`）を、先にそのディレクトリへコピーしておく。
- 層 3 の飽和は、固定コアのうち busy の高い上位 N（N = ワーカ数）の最小値が 92% 以上で判定する（#1261）。サーバ VM が `taskset` 下の CPU ごとに記録する。
- 専有機が使えない・ビルド失敗などは計測せず BLOCKED を履歴に残す（PASS にしない）。VM の後始末は `run.sh` の多段停止に任せる。
- 見積もりは既定（24 件 x 3〜4 系統 x 1 点）で約 1.1 時間分。上限寿命 4h に収まらない設定は作成前に拒否する。
- 層 4（全比較対象のスイープ）はリリース前と各 Phase の終わりに `benches/baseline-2host.sh` を `run.sh` 経由で回す。退行の判定はしない。
- 実機で回した結果は `benches/reports/issue1130-regression-detection-eval.md` 3.2 節。計測点の既定は `1x256`
  （`2x256` は未飽和で BLOCKED になった）。サーバ CPU の固定は `BENCH_SERVER_CPUS=1,2`、生成機は c4-standard-16 を使った。
- **run の実行中は `benches/` 配下のスクリプト（`run.sh`・`regress-dedicated.sh`・`aa-mde.sh`）を編集しない。** bash はスクリプトを逐次読むので、
  書き換えると計測後の後処理が構文エラーで落ちる（実際に起きた）。編集は run の終了後に行う。
- 作成直後の VM は IAP が引けず、最初の ssh・scp が `Failed to lookup instance` で落ちることがある。`run.sh` は最初の転送の前に
  疎通を待つ（`BENCH_IAP_WAIT_SEC` 既定 600 秒・最大 3600、`BENCH_IAP_POLL_SEC` 既定 15 秒・最大 600。非負整数のみ許可し、不正値は VM の作成前に拒否）。

## HW カウンタ付きの L1 内訳（#1214）

1. `BENCH_GCP_SERVER_MACHINE=c4-standard-8 BENCH_GCP_SERVER_PMU=standard bash benches/infra/run.sh create`、60〜90 秒待って `prepare <run-id>`
2. `exec` で perf を導入し（例 `sudo apt-get install -y linux-tools-$(uname -r)`）、`perf_event_paranoid` を調整してビルドする（手順は `benches/spikes/probe-null/README.md`）
3. `detach <run-id> l1 -- bash -lc 'OUT_DIR=$HOME/profile-l1 PROFILE_COMMIT=<sha> bash benches/spikes/probe-null/profile-l1.sh'`（引数は `printf %q` で保護されるため、`$HOME` は VM 側の `bash -lc` に展開させる）、`status` で終了を確認
4. `collect-profile <run-id> profile-l1`、`destroy` → `verify-clean`
5. 採用前に回収した `raw/environment.json` の `perf_event` が `cycles:u` であること、`infra-config.json` の `pmu.server.observed` を確かめる

`measure` は PMU を指定したのに VM の実測が違うとき、計測せず失敗する。回収先には設定ダンプ `infra-config.json`（マシン種と PMU は VM の実測値、`collect-profile` ではディスク種別・配置・稼働上限・イメージ・PMU の要求は VM から取れないため null。プロジェクト ID・IP は含めない）も書く。

## A/A の CPU 固定（#1214）

`BENCH_SERVER_CPUS` / `BENCH_CLIENT_CPUS` は `measure` / `run` のサーバ起動・クライアント実行・環境マニフェスト生成を `taskset` で包む
（子プロセスの oha・サーバにも継承される。`detach` / `exec` は対象外で、必要ならコマンド側に `taskset` を書く）。

- `exec -- lscpu -e` で SMT の兄弟スレッドを確かめてから集合を選ぶ
- `BENCH_SERVER_CMD` 内のビルドも固定した CPU で走り遅くなる。固定なしの smoke でビルドし、同じ VM 組での本計測の `measure` だけ固定する
- 制御エージェント（serve / drive）も同じ集合に載る（計測窓の間はほぼ待機のみ）。NIC の IRQ は固定しない（env-manifest の `nic_irq_affinity` に記録）
- ワーカ 2 の A/A では、固定しないとワーカが論理 CPU 0 に載るかで rps が約 10% の 2 群に分かれた（c3-standard-8、#1090 の 8 節）。CPU 0 を含まない別コアの 2 CPU（例 `1,2`）に固定すると 1 群になり T = 2.5% だった
- gve の NIC は IRQ 名に NIC 名を含まない（`gve-ntfy-blk<N>@pci:<PCI アドレス>`）。env-manifest の `nic_irq_affinity` は NIC 名で見つからないとき NIC の PCI アドレスで照合する（#1090 で修正。以前は「IRQ が interrupts にない」になっていた）

## bench-compare を GCP で 1 回回して履歴を残す（#1171）

`benches/bench-compare.sh`（axum・fandhe-backend・actix-web・rocket・hyper・ntex・xitca の横並び）を、使い捨て VM で 1 回だけ実行し、
結果の履歴を残す。**手元の端末から手動で実行する**（GitHub Actions・定期実行には配線しない。2026-12-12 の決定）。

```bash
export BENCH_GCP_PROJECT=<project> BENCH_GCP_ZONE=<zone> BENCH_GCP_EXTERNAL_IP=none \
  BENCH_GCP_NETWORK=<network> BENCH_GCP_SUBNET=<subnet>
bash benches/infra/compare-gcp.sh --dry-run   # 実行内容だけ表示（gcloud を呼ばない）
bash benches/infra/compare-gcp.sh --smoke     # 2 対象・RUNS=3・DURATION=5s で短く通す（履歴は置かない）
bash benches/infra/compare-gcp.sh             # 本番（既定の RUNS=5・DURATION=15s・CONNECTIONS=128）
```

計測する commit は **push 済み**であること（VM が GitHub から clone する。未 push は拒否）。流れは `create` -> 90 秒待ち -> `prepare`
-> `detach`（`remote/compare-job.sh`）-> `status` を 120 秒ごと -> `get` -> `destroy` -> 残存 0 件の確認。
`remote/compare-job.sh` が VM 上で oha 1.15.0 を導入し、`build-compare.sh` で全対象を同一プロファイルでビルドし、
`bench-compare.sh` に `NAME=BIN` を `build-profile.json` から導出して渡す（直書きしない）。

### 同じ条件で動かしている根拠

- 全対象を **同一 VM・同一 oha・同一パラメータ（RUNS / DURATION / CONNECTIONS）で逐次**計測する（同時起動しない。対象の切替間に `SETTLE_SECS`）
- 全バイナリを `bench-compare` プロファイル（LTO fat・codegen-units=1・panic=unwind）でビルドし、`build-profile.json` の sha256 と照合する
  （不一致は計測しない。`benches/build-compare.sh` / `BUILD_PROFILE_JSON`）
- 先頭の対象（axum）を基準（=1.00）に相対値を出す。判定（PASS/FAIL）は持たない
- **制約**: server と oha が同じ VM（c3-standard-8）に同居するため、絶対値は 2 台構成（#1091）より低く、対象間の相対比較としてだけ読む。
  VM は 1 回・1 日の単発で、VM 組が変わると絶対値は動く。順位の僅差は断定しない

### 保存先（履歴）

- **未加工の回収物**（実行ログ含む）: リポジトリの外。既定 `~/.local/share/fandhe-bench-compare/<UTC 日付>-<SHA 12 桁>/`
  （`BENCH_COMPARE_RAW_DIR` で変更。リポジトリ内は拒否）。VM 上のホームのパスなどを含みうるため公開しない
- **匿名化した履歴**: `benches/reports/data/compare-gcp/<UTC 日付>-<SHA 12 桁>/`（`compare.md`・`results/*.json`・`env-manifest.json`・
  `build-profile.json`・`job-config.json`・`run-config.json`）。許可リストのファイルだけを置き、`/home/`・プロジェクト ID・VM 名・run-id・
  内部 IP・メールらしき文字列が 1 つでもあれば **置かずに失敗する**（未加工側は残る）。コミットは手動
- GCS は使わない（バケット名が識別子になり、後始末の対象も増えるため）。公開リーダーボードと他者からの提出の受け付けは対象外

### 確実な停止

1. 作成より前に trap を張り、成功・失敗・Ctrl-C・期限切れのすべてで（失敗時は VM 上のログを回収してから）VM -> NAT -> Router の順に削除する
2. VM 自身の上限（`BENCH_GCP_MAX_RUN_DURATION`、既定 3h。`instance-termination-action=DELETE`）
3. 手元の期限（`BENCH_COMPARE_DEADLINE_MIN`、既定 170 分）と VM 上の timeout（`BENCH_RUN_TIMEOUT`、既定 165m）
4. 終了時と開始前に、プロジェクト内の VM・ディスク・外部 IP（NAT の自動割当を除く）・近接配置ポリシー・ルータが 0 件であることを確認する。
   `list` の失敗は「残っている」として扱い、非 0 で終了する。開始前に残りがあれば他の資源に触れず止まる
5. 月 50 USD の予算アラートは `budget-alert` サブコマンド（上記。請求先アカウントの権限が要る）

`compare-gcp.sh` は `BENCH_GCP_SINGLE_VM=1` で create するため、クライアント VM は作らない（server と oha を同一 VM で動かす用途のため）。
NAT・Router は `BENCH_GCP_EXTERNAL_IP=none` のとき既定で今回の実行用に作って消す（`BENCH_COMPARE_NAT=0` で作らない）。
オフラインのセルフテスト（偽の gcloud・偽の run.sh で上の 4 経路と確認失敗・匿名化検査を確認）: `bash scripts/tests/run-bench-compare-gcp-tests.sh`。

## 費用の見方

- 見積もり = (サーバ vCPU + クライアント vCPU) x 単価 x `max-run-duration`。既定は
  16 x 0.08 x 4h + ブートディスク 2 本（0.30 USD/GB-月で按分）= 約 5.28 USD。見積もりが上限（10 USD）を超えると作成前に拒否します。
  VM が `max-run-duration` で自己削除するため、見積もりが 1 回の費用上限の根拠になります
  （転送量は単価の安全側の上振れに含める想定）。同じ run-id の資源が既にある場合は、他の実行の資源を消さないよう作成を拒否します
- 実費は請求コンソールのレポートを、ラベル `purpose=fandhe-bench` で絞って確認
- 月 50 USD の予算アラート: 請求先アカウントの権限を持つ人が 1 回だけ設定します

```bash
BENCH_GCP_BILLING_ACCOUNT=XXXXXX-XXXXXX-XXXXXX bash benches/infra/run.sh budget-alert          # 表示のみ
BENCH_GCP_BILLING_ACCOUNT=XXXXXX-XXXXXX-XXXXXX bash benches/infra/run.sh budget-alert --apply  # 実行
```

## 近接配置（compact placement）

`BENCH_GCP_COMPACT_PLACEMENT=1` で `group-placement`（collocated）ポリシーを作り両 VM へ付けます。
c3/c4 と `max-run-duration` を同時に使えるかは手元の help だけでは確認できなかったため、
**既定は無効**です（同一ゾーン・同一サブネットは常に守ります）。有効化する前に小さく試してください。

## 検証状況

- gcloud 595.0.0 の `--help` でフラグを確認（`--max-run-duration`・`--instance-termination-action`・
  `--labels`・`--resource-policies`・`--boot-disk-*`）。ブートディスクへのラベル付与は使わず、
  名前の接頭辞（`fandhe-bench-<run-id>-`）で確認・削除します
- オフラインのセルフテスト: `bash scripts/tests/run-bench-infra-tests.sh`・`bash scripts/tests/run-bench-infra-profile-collect-tests.sh`（gcloud はスタブ）
- **実機で確認した**（c3-standard-8 を 2 台、同一ゾーン、IAP 経由 SSH、`BENCH_GCP_EXTERNAL_IP=none`）:
  作成・IAP 経由 SSH・計測・回収・削除・`verify-clean`。以下は実機で分かった注意点
  - 組織ポリシー（`constraints/compute.vmExternalIpAccess`）で外部 IP を付けられないプロジェクトがある。
    その場合は `BENCH_GCP_EXTERNAL_IP=none` とし、VM 側の外向き通信（apt・GitHub・rustup）に Cloud NAT が要る
  - ネットワーク（VPC・サブネット・ファイアウォール）と Cloud NAT は本スクリプトの対象外。
    使う場合は `BENCH_GCP_NETWORK` / `BENCH_GCP_SUBNET` で指定する。ファイアウォールはサブネット内の通信と
    IAP の tcp:22 だけを許可すればよい
  - `create` 直後は VM が SSH を受け付けず `ssh` が 255 で失敗する。`create` と `measure` を分け、間に 60〜90 秒置くこと
    （`run` を使う場合は `measure` 側の失敗を再試行する運用が要る。本スクリプトは待たない）
  - `creationTimestamp.date("%s")` は小数秒付きで返るため、整数秒へ切り詰めて判定する
- **未検証（#1214 の追加分）**: PMU 有効 VM と `--max-run-duration`・近接配置の併用、C4 の PMU 対応ゾーン、IAP 越しの `collect-profile` の所要時間、CPU 固定での A/A（公式文書は C4 の architectural / standard を対応とするのみ）
- **未検証**: 自己削除（`--max-run-duration` の到達）・c4 のディスク種別・近接配置との併用
