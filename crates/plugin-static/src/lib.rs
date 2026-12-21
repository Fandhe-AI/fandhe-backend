//! `fandhe-backend-plugin-static`: 静的ファイル配信プラグイン。
//!
//! 拡張点対応: パスインターセプト型（try_intercept）
//! （3 拡張点 trait には非該当。固定シグネチャシームへの閉包根拠は
//! `docs/design/extension-closure-verification.md`、機械可読宣言の規約は
//! `docs/design/dependency-graph-contract.md` 3 節）
//!
//! # 背景・境界設計
//!
//! `Router` ハンドラは同期シグネチャで、ブロッキング I/O を `spawn_blocking` へ逃がせない
//! （`.claude/rules/coding-rust.md`）。そのため `graphql`・`openapi` と同じ「設定登録型」とし、
//! `Server::static_files(config)` に登録した場合のみ `crate::plugin::try_intercept` 経由で
//! [`try_handle_static`] を呼ぶ。未登録時は `static` feature 有効でもフォールスルーする。
//! 本クレートは `fandhe-backend-core` に依存しない（コアが `optional = true` で依存するため
//! 逆向きは循環。`docs/design/plugin-boundary.md` 6.1 節）。workspace 全体の依存方向は一方向を
//! 維持する（依存方向: server → routes → http::*）。
//!
//! # フェイルクローズ設計（OWASP A01/A03/A04/A05、`.claude/rules/security.md`）
//!
//! - **二層防御**: (1) I/O 前の字句検証。末尾パスをセグメント分割し、空・`.`・`..`・NUL・`\`・`:`
//!   と先頭が `.` のセグメント（`.env` 等の機密ドットファイルの意図しない配信）を拒否する。
//!   パーセントデコードはせず `Router` と同じ「正規化しない」方針。(2) `canonicalize` 後の実パスが
//!   正規化済み root 配下（`starts_with`）であること（シンボリックリンク脱出の拒否）に加え、
//!   実パスの残余コンポーネントへ (1) 相当を再確認する `resolved_path_is_safe`（NTFS 8.3 短縮名等）。
//! - 未検出・検証失敗・権限エラー・サイズ超過は**一律 404**（存在オラクル・列挙を作らない）。
//!   [`StaticFilesConfigBuilder::fallthrough_on_miss`]（既定 `false`）有効時のみ、これを一律 `None`
//!   （既定 `Handler` へ委譲）に置き換える。失敗クラスを区別しないため新たな存在オラクルにならない
//!   （`docs/design/plugin-boundary.md` 5.11.3 節）。
//! - ディレクトリリスティングは実装しない（A05、恒久方針）。ファイル I/O は単一の
//!   `spawn_blocking` クロージャ内に閉じる。
//! - 末尾スラッシュ 1 個は「ディレクトリ要求」として `index.html` を解決する。連続スラッシュ（`//`）は
//!   空セグメントとして一律拒否し、通常ファイルに解決された場合も 404。301 正規化はスコープ外（イシュー #420）。
//!
//! # Windows での動作
//!
//! 本番コードに `cfg(unix)` 分岐は無く、二層防御は OS 非依存。`\` は request-target のパーサが拒否
//! しないため `is_safe_segment` の拒否が唯一の防波堤。予約デバイス名は特別扱いせず、実ファイルが
//! 無ければ一律 404。大小文字非区別 FS（NTFS・APFS）では `/static/App.js` が `app.js` を返しうるが、
//! トラバーサル防御とは無関係な既知の OS 差異。
//!
//! # 既知の限界
//!
//! `canonicalize` と読み込みの間に対象がシンボリックリンクへ差し替わる TOCTOU の残余リスクがある
//! （同一 `spawn_blocking` 内の連続実行で窓を最小化するが排除できない。`O_NOFOLLOW` 系は未対応）。

mod mime;

use std::path::{Path, PathBuf};

use fandhe_backend_http::request::RequestHead;
use fandhe_backend_http::response::Response;

/// [`StaticFilesConfigBuilder::max_file_bytes`] の既定値（8 MiB）。
///
/// SPA フロントエンドの典型的なアセット（HTML/CSS/JS バンドル・画像）は
/// この範囲に収まる想定。応答は `spawn_blocking` 内で `Vec<u8>` へ丸ごと
/// 読み込むため、プラグインが 1 リクエストで持つ本文はこの上限の 1 つ分
/// （ヘッダ追加で複製しない）。ただし送信時にコアが本文を送信バッファへ
/// コピーするため、`GET` のピークは約 2 倍になる（レスポンスストリーミング
/// 連携は別イシューのスコープ、モジュール冒頭 doc を参照）。
pub const DEFAULT_MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

/// [`StaticFilesConfig::builder`] の `build()` が返す構築失敗理由。
///
/// `fandhe_backend_plugin_cors::CorsConfigError`（`crates/plugin-cors`）相当の
/// フェイルクローズ設計。`root` の不在・非ディレクトリは起動前（構築時）に
/// 検出し、実行時に初めて失敗する経路を作らない。
#[derive(Debug)]
pub enum StaticConfigError {
    /// `mount` が空、先頭が `/` でない、末尾が `/`（`"/"` 単体を除く）、
    /// `//` を含む、または制御文字・`?`・`#` を含む。
    InvalidMount(String),
    /// `root` の [`std::fs::canonicalize`] が失敗した（不在・アクセス不可等）。
    RootNotAccessible(std::io::Error),
    /// `root` は存在するがディレクトリではない。
    RootNotADirectory,
    /// [`StaticFilesConfigBuilder::mime`] で登録した拡張子・`Content-Type` の
    /// いずれかが不正（イシュー #423）。理由は `String` に格納する。
    ///
    /// 拒否対象: 拡張子が空・`.`/`/`/`\`/NUL/制御文字を含む、または
    /// `Content-Type` が空・CR/LF・その他制御文字を含む場合（ヘッダ
    /// インジェクション対策、`.claude/rules/security.md` A03）。
    InvalidMimeMapping(String),
}

impl std::fmt::Display for StaticConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidMount(reason) => write!(f, "mount が不正: {reason}"),
            Self::RootNotAccessible(err) => write!(f, "root にアクセスできない: {err}"),
            Self::RootNotADirectory => f.write_str("root がディレクトリではない"),
            Self::InvalidMimeMapping(reason) => write!(f, "mime マッピングが不正: {reason}"),
        }
    }
}

impl std::error::Error for StaticConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::RootNotAccessible(err) => Some(err),
            _ => None,
        }
    }
}

/// 検証済み静的ファイル配信設定（[`StaticFilesConfig::builder`] 経由でのみ構築できる）。
///
/// [`try_handle_static`] が本設定を参照して配信対象パスを判定・解決する。
#[derive(Debug, Clone)]
pub struct StaticFilesConfig {
    /// マウントプレフィックス（例 `"/static"`）。正規化済み（末尾 `/` なし、
    /// `"/"` 単体を除く）。
    mount: String,
    /// 配信対象ディレクトリ（構築時に [`std::fs::canonicalize`] 済み）。
    root: PathBuf,
    /// 配信を許可する 1 ファイルあたりの最大バイト数（既定
    /// [`DEFAULT_MAX_FILE_BYTES`]）。
    max_file_bytes: u64,
    /// 拡張子（正規化済み: 先頭 `.` 剥離・小文字化・重複は後勝ちで統合済み）
    /// → `Content-Type` の追加マッピング（[`StaticFilesConfigBuilder::mime`]、
    /// イシュー #423）。内蔵 [`mime::content_type_for_extension`] のテーブルより
    /// 優先して解決される。`&'static str` 限定はリクエスト由来の動的文字列が
    /// レスポンスヘッダへ流入する経路を型レベルで排除するための既存設計方針
    /// （`fandhe_backend_http::response::Response::with_content_type` と同じ制約）。
    mime_overrides: Vec<(String, &'static str)>,
    /// 配信対象を確定できなかった場合に 404 で確定させず既定 `Handler` へ
    /// フォールスルーするか（既定 `false`、[`StaticFilesConfigBuilder::fallthrough_on_miss`]
    /// を参照）。
    fallthrough_on_miss: bool,
}

impl StaticFilesConfig {
    /// [`StaticFilesConfigBuilder`] を返す。
    ///
    /// `mount` はリクエストパスの照合に使うプレフィックス（例 `"/static"`）、
    /// `root` は配信対象ディレクトリ。`root` の実在確認は `build()` 呼び出し
    /// 時に行う（本メソッド自体は失敗しない）。
    #[must_use]
    pub fn builder(mount: impl Into<String>, root: impl Into<PathBuf>) -> StaticFilesConfigBuilder {
        StaticFilesConfigBuilder {
            mount: mount.into(),
            root: root.into(),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            mime_overrides: Vec::new(),
            fallthrough_on_miss: false,
        }
    }
}

/// [`StaticFilesConfig`] のビルダー。既定値は「1 ファイル [`DEFAULT_MAX_FILE_BYTES`]
/// まで」「未ヒット時は 404 で確定（フェイルクローズ）」。
#[derive(Debug, Clone)]
pub struct StaticFilesConfigBuilder {
    mount: String,
    root: PathBuf,
    max_file_bytes: u64,
    /// [`StaticFilesConfigBuilder::mime`] で登録された生の（未検証の）
    /// 拡張子・`Content-Type` の対。検証・正規化（先頭 `.` 剥離・小文字化・
    /// 後勝ち重複解決）は `build()` に集約する（イシュー #423）。
    mime_overrides: Vec<(String, &'static str)>,
    fallthrough_on_miss: bool,
}

impl StaticFilesConfigBuilder {
    /// 配信を許可する 1 ファイルあたりの最大バイト数を設定する（既定
    /// [`DEFAULT_MAX_FILE_BYTES`]）。超過ファイルは 404 として拒否される
    /// （[`try_handle_static`] の doc を参照）。
    #[must_use]
    pub fn max_file_bytes(mut self, max: u64) -> Self {
        self.max_file_bytes = max;
        self
    }

    /// 拡張子 → `Content-Type` の追加マッピングを登録する（内蔵テーブル
    /// より優先、イシュー #423）。
    ///
    /// `ext` は先頭に `.` を付けても付けなくてもよい（`"webmanifest"` /
    /// `".webmanifest"` は同義に正規化される）。大文字小文字は無視する。
    /// 同一拡張子を複数回登録した場合は最後の登録が勝つ。`content_type` を
    /// `&'static str` に限定しているのは、レスポンスヘッダへリクエスト由来の
    /// 動的文字列が流入する経路を型レベルで排除するため（`Response::
    /// with_content_type` と同じ既存方針）。
    ///
    /// 本メソッド自体は失敗しない。拡張子・`Content-Type` の形式検証は
    /// `build()` に集約する（[`StaticConfigError::InvalidMimeMapping`]）。
    ///
    /// ```
    /// use fandhe_backend_plugin_static::StaticFilesConfig;
    ///
    /// let config = StaticFilesConfig::builder("/static", std::env::temp_dir())
    ///     .mime("custom", "application/x-custom")
    ///     .build()
    ///     .unwrap();
    /// let _ = config;
    /// ```
    #[must_use]
    pub fn mime(mut self, ext: impl Into<String>, content_type: &'static str) -> Self {
        self.mime_overrides.push((ext.into(), content_type));
        self
    }

    /// `GET` かつ `mount` に一致したが配信対象を確定できなかった場合の挙動を切り替える（既定 `false`）。
    ///
    /// - `false`（既定）: [`try_handle_static`] が `Some(404)` を返して処理を確定させる。
    /// - `true`: 確定できなかったあらゆる結果（未検出・ディレクトリで `index.html` なし・サイズ超過・
    ///   root 脱出・字句検証での拒否・`spawn_blocking` 失敗）で `None` を返し、`try_intercept`
    ///   （`crates/core`）経由で既定 `Handler` へ委譲する。mount `/` で静的サイトと動的エンド
    ///   ポイント（例 `GET /healthz`）を共存させる構成向け。
    ///
    /// 有効時は**最終的な 404 の応答責務が下流 `Handler` に移る**。失敗クラスを区別せず一律 `None`
    /// のため、静的層の応答は「200 配信」か「委譲」の 2 値のみで新たな存在オラクルにならない
    /// （`docs/design/plugin-boundary.md` 5.11.3 節）。二層防御自体は本フラグの影響を受けない。
    ///
    /// ```
    /// use fandhe_backend_plugin_static::StaticFilesConfig;
    ///
    /// let config = StaticFilesConfig::builder("/", std::env::temp_dir())
    ///     .fallthrough_on_miss(true)
    ///     .build()
    ///     .unwrap();
    /// let _ = config;
    /// ```
    #[must_use]
    pub fn fallthrough_on_miss(mut self, enabled: bool) -> Self {
        self.fallthrough_on_miss = enabled;
        self
    }

    /// 検証付きで [`StaticFilesConfig`] を構築する（フェイルクローズ）。
    ///
    /// - `mount` の形式検証（本モジュール冒頭 doc・[`StaticConfigError::InvalidMount`]）
    /// - `root` の [`std::fs::canonicalize`]（不在・アクセス不可は
    ///   [`StaticConfigError::RootNotAccessible`]）
    /// - `root` がディレクトリであることの確認（[`StaticConfigError::RootNotADirectory`]）
    /// - [`StaticFilesConfigBuilder::mime`] で登録した各マッピングの形式検証
    ///   （[`StaticConfigError::InvalidMimeMapping`]、イシュー #423）
    ///
    /// ```
    /// use fandhe_backend_plugin_static::StaticFilesConfig;
    ///
    /// // std::env::temp_dir() は必ず存在するディレクトリのため構築に成功する。
    /// let config = StaticFilesConfig::builder("/static", std::env::temp_dir())
    ///     .build()
    ///     .unwrap();
    /// let _ = config;
    /// ```
    pub fn build(self) -> Result<StaticFilesConfig, StaticConfigError> {
        let mount = validate_mount(&self.mount)?;
        let root =
            std::fs::canonicalize(&self.root).map_err(StaticConfigError::RootNotAccessible)?;
        if !root.is_dir() {
            return Err(StaticConfigError::RootNotADirectory);
        }
        let mime_overrides = validate_mime_overrides(self.mime_overrides)?;
        Ok(StaticFilesConfig {
            mount,
            root,
            max_file_bytes: self.max_file_bytes,
            mime_overrides,
            fallthrough_on_miss: self.fallthrough_on_miss,
        })
    }
}

/// [`StaticFilesConfigBuilder::mime`] で登録されたマッピングを検証・正規化する
/// （イシュー #423、フェイルクローズ）。
///
/// - 拡張子: 先頭の `.` を高々 1 個剥がしたのち非空・`.`/`/`/`\`/NUL・制御
///   文字を含まないことを検証し、小文字化して保持する
/// - `Content-Type`: 非空・CR/LF・その他制御文字（`< 0x20` または `0x7f`）を
///   含まないことを検証する。`Response::with_content_type` の CRLF 検査は
///   `debug_assert!` のみでリリースビルドでは無効化されるため、本関数が
///   ヘッダインジェクション（OWASP A03）を遮断する唯一の確実な防御線になる
/// - 同一拡張子の重複登録は後勝ちで正規化する（先に登録された方を除去する）
fn validate_mime_overrides(
    raw: Vec<(String, &'static str)>,
) -> Result<Vec<(String, &'static str)>, StaticConfigError> {
    let mut normalized: Vec<(String, &'static str)> = Vec::with_capacity(raw.len());
    for (ext, content_type) in raw {
        let ext = ext.strip_prefix('.').unwrap_or(&ext);
        if ext.is_empty()
            || ext.contains('.')
            || ext.contains('/')
            || ext.contains('\\')
            || ext.contains('\0')
            || ext.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err(StaticConfigError::InvalidMimeMapping(format!(
                "拡張子 {ext:?} が不正（非空・'.'/'/'/'\\'/NUL・制御文字を含められない）"
            )));
        }
        if content_type.is_empty() || content_type.bytes().any(|b| b < 0x20 || b == 0x7f) {
            return Err(StaticConfigError::InvalidMimeMapping(format!(
                "拡張子 {ext:?} の Content-Type が不正（非空・CR/LF・制御文字を含められない）"
            )));
        }
        let ext_lower = ext.to_ascii_lowercase();
        // 後勝ち: 既存の同一拡張子エントリを除去してから追加する。
        normalized.retain(|(existing, _)| *existing != ext_lower);
        normalized.push((ext_lower, content_type));
    }
    Ok(normalized)
}

/// `mount` の形式を検証し、正規化済み文字列を返す（[`StaticConfigError::InvalidMount`]、
/// フェイルクローズ）。
///
/// 許容形式: 先頭が `/`、末尾が `/` でない（`"/"` 単体は例外）、`//` を
/// 含まない、制御文字・`?`・`#` を含まない。
fn validate_mount(mount: &str) -> Result<String, StaticConfigError> {
    if mount.is_empty() || !mount.starts_with('/') {
        return Err(StaticConfigError::InvalidMount(
            "先頭が '/' の非空文字列である必要がある".to_string(),
        ));
    }
    if mount != "/" && mount.ends_with('/') {
        return Err(StaticConfigError::InvalidMount(
            "'/' 単体を除き末尾に '/' を含められない".to_string(),
        ));
    }
    if mount.contains("//") {
        return Err(StaticConfigError::InvalidMount(
            "連続する '/' を含められない".to_string(),
        ));
    }
    if mount.contains('?') || mount.contains('#') {
        return Err(StaticConfigError::InvalidMount(
            "'?' / '#' を含められない（クエリ・フラグメントとの混同防止）".to_string(),
        ));
    }
    if mount.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(StaticConfigError::InvalidMount(
            "制御文字を含められない".to_string(),
        ));
    }
    Ok(mount.to_string())
}

/// リクエストパスからマウントプレフィックスを除いた「末尾パス」を返す。
///
/// `path` が `mount` に一致しない（プレフィックスでない）場合は `None`
/// （呼び出し元はこれを「対象外パス、既定 `Handler` へフォールスルー」と
/// 解釈する）。`mount` が `"/"` の場合は先頭の `/` のみを取り除く。
/// パーセントデコードは行わない（本モジュール冒頭 doc の「正規化しない」
/// 方針を参照）。
fn strip_mount<'a>(path: &'a str, mount: &str) -> Option<&'a str> {
    if mount == "/" {
        return path.strip_prefix('/');
    }
    if path == mount {
        return Some("");
    }
    path.strip_prefix(mount)?.strip_prefix('/')
}

/// 末尾パスの 1 セグメントが安全（パス走査対策を通過する）かどうかを判定する。
///
/// `crates/routes/src/pattern.rs` の `is_safe_segment_value` と同一方針
/// （非空・`.`/`..` 不一致）に加え、本クレートはファイルシステムパスへ
/// 直接連結するため NUL・`\`（Windows パス区切り誤用対策）も拒否する
/// （計画書 5 節の拒否テスト一覧に対応）。さらに先頭が `.` のセグメント
/// （ドットファイル・ドットディレクトリ）も一律拒否する。`.` と `..` は
/// この条件に包含されるが可読性のため明示判定も残す。公開 root 配下に
/// `.env`・`.git/config`・`.htpasswd` 等の機密ファイルが置かれた場合の
/// 意図しない配信（OWASP A01/A05）を防ぐフェイルクローズ判断
/// （`docs/design/plugin-boundary.md` 5.10 節）。
///
/// `:` も拒否する（イシュー #680）。Windows では `PathBuf::push` が
/// 「prefix はあるが root がない」コンポーネント（`C:` のようなドライブ
/// レター）を受け取ると `self` を丸ごと置き換える契約があり、
/// `resolve_and_read` の `root.to_path_buf()` を起点にした逐次 `push` が
/// 1 セグメント目で `root` ごと消えてドライブ相対パスへ迂回されうる
/// （`root` 配下拘束という設計契約自体が壊れる）。unix では実害はないが、
/// 副次的に NTFS Alternate Data Stream 構文（`file.txt:hidden:$DATA`）の
/// 悪用も同時に防げるため OS を問わず一律拒否する。
fn is_safe_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment.starts_with('.')
        && !segment.contains('\0')
        && !segment.contains('\\')
        && !segment.contains(':')
}

/// canonicalize 後の実パス（`root` 相対の残余コンポーネント）が
/// [`is_safe_segment`] 相当の安全性を満たすかを再検証する（イシュー #680）。
///
/// [`is_safe_segment`] は字句検証（URL セグメント）層の防御であり、実体が
/// 字句検証をすり抜けて拒否対象へ解決されるケースを防げない。代表例は
/// Windows の NTFS が生成しうる 8.3 短縮ファイル名（`ENV~1` のような
/// エイリアスは先頭ドットでないため字句検証を通過するが、`canonicalize`
/// はそれを実体（`.env`）へ解決してしまう）。8.3 短縮名生成は既定で
/// 無効化されている Windows 環境も多く決定的な再現を保証できないため、
/// 実ファイルシステムに触れない本関数を `canonicalize` 直後に常時
/// （OS を問わず）適用し、字句検証をすり抜けた拒否対象をフェイルクローズ
/// する（cheap・決定的・追加依存なし、pay-for-what-you-use 違反なし）。
///
/// `root` は既に canonicalize 済みの前提。`resolved` は `root` 配下で
/// あることを `starts_with` 確認済みの前提（呼び出し元が保証）。`root`
/// 自身（`strip_prefix` の残余が空）は常に安全。残余コンポーネントに
/// `Normal`（通常のファイル名/ディレクトリ名）以外（プレフィックス・
/// ルート・カレント・親参照）が含まれる、または UTF-8 として読めない
/// 場合は一律不安全（フェイルクローズ）として扱う。
fn resolved_path_is_safe(root: &Path, resolved: &Path) -> bool {
    let Ok(remainder) = resolved.strip_prefix(root) else {
        return false;
    };
    remainder.components().all(|component| match component {
        std::path::Component::Normal(name) => name.to_str().is_some_and(is_safe_segment_relaxed),
        _ => false,
    })
}

/// [`resolved_path_is_safe`] の各コンポーネント判定。[`is_safe_segment`] と
/// 異なり、canonicalize 後の実パスコンポーネントは OS のパス区切り文字
/// （`\`・`/`）や NUL を構造的に含み得ない（`Component::Normal` は単一
/// コンポーネントとして分解済みのため）。ただし `:` は unix では通常の
/// ファイル名文字として実ファイルシステム上に存在しうる（Windows の
/// ドライブプレフィックス構文とは異なり、パスコンポーネント境界の制約を
/// 受けない）ため、`Component::Normal` への分解後も構造的排除の対象では
/// ない。シンボリックリンク自体は [`is_safe_segment`] を満たす安全な名前
/// でも、リンク先の実ファイル名に `:` を含められる（イシュー #680 P2
/// 指摘）。[`is_safe_segment`] が字句検証層で `:` を一律拒否している
/// 契約（NTFS Alternate Data Stream 構文対策）を実体層でも後退させない
/// よう、ここでも明示的に拒否する。ここではそれに加え、字句検証をすり
/// 抜けた実体（8.3 短縮名エイリアス等）が拒否対象（ドットファイル・
/// ドットディレクトリ）でないことも再確認する。
fn is_safe_segment_relaxed(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment.starts_with('.')
        && !segment.contains(':')
}

/// `try_handle_static` の `spawn_blocking` クロージャ内で完結するファイル
/// 解決本体（同期・sans-async、ユニットテストからも直接呼べる）。
///
/// `root` は構築時に canonicalize 済みの前提（[`StaticFilesConfigBuilder::build`]）。
/// `segments` は [`is_safe_segment`] を通過済みの前提（呼び出し元が保証）。
/// これは字句（URL セグメント）層の防御であり、[`resolved_path_is_safe`]
/// が canonicalize 後の実パス（エンティティ）層で第二の再検証を行う
/// （イシュー #680、8.3 短縮名等の字句検証すり抜け対策）。
/// `dir_request` は URL が末尾スラッシュ付き（「ディレクトリ要求」、イシュー
/// #418）だったかを表す。`true` の場合、解決先が通常ファイルであれば配信
/// しない（一般的な静的サーバーと同挙動、フェイルクローズ）。
/// 戻り値 `Some((bytes, content_type))` は配信対象を確定できたことを意味し、
/// `None` はあらゆる失敗（未検出・root 外・ディレクトリで index.html なし・
/// サイズ超過・I/O エラー）を一律に表す（呼び出し元が 404 へ変換する、
/// モジュール冒頭 doc の「一律 404」方針）。
fn resolve_and_read(
    root: &Path,
    segments: &[&str],
    dir_request: bool,
    max_file_bytes: u64,
    mime_overrides: &[(String, &'static str)],
) -> Option<(Vec<u8>, &'static str)> {
    let mut candidate = root.to_path_buf();
    for segment in segments {
        candidate.push(segment);
    }

    let canonical = std::fs::canonicalize(&candidate).ok()?;
    // シンボリックリンク経由の root 脱出を拒否する（モジュール冒頭 doc の
    // 「二層防御」(2)）。`root` 自身は既に canonicalize 済みのため、
    // `starts_with` は正規化済み同士の比較になる。
    if !canonical.starts_with(root) {
        return None;
    }
    // 字句検証をすり抜けた拒否対象（8.3 短縮名エイリアス等、イシュー #680）
    // への第二層再検証。
    if !resolved_path_is_safe(root, &canonical) {
        return None;
    }

    let metadata = std::fs::metadata(&canonical).ok()?;
    // 末尾スラッシュ付き要求（ディレクトリ要求）が通常ファイルへ解決された
    // 場合は配信しない（イシュー #418、一般的な静的サーバーと同挙動の
    // フェイルクローズ）。
    if dir_request && !metadata.is_dir() {
        return None;
    }
    let final_path = if metadata.is_dir() {
        // ディレクトリ解決時は index.html を試す（SPA ユースケース向けの
        // 最小既定。ディレクトリリスティングは実装しない、モジュール冒頭 doc）。
        let index = canonical.join("index.html");
        let index_canonical = std::fs::canonicalize(&index).ok()?;
        if !index_canonical.starts_with(root) {
            return None;
        }
        if !resolved_path_is_safe(root, &index_canonical) {
            return None;
        }
        index_canonical
    } else if metadata.is_file() {
        canonical
    } else {
        // ソケット・デバイスファイル等の特殊ファイルは配信対象外。
        return None;
    };

    let final_metadata = std::fs::metadata(&final_path).ok()?;
    if !final_metadata.is_file() || final_metadata.len() > max_file_bytes {
        return None;
    }

    let bytes = std::fs::read(&final_path).ok()?;
    // TOCTOU 残余リスク（モジュール冒頭 doc の「既知の限界」）への追加防御:
    // metadata 確認後の読み込みでサイズが上限を超えていないか再確認する。
    if bytes.len() as u64 > max_file_bytes {
        return None;
    }

    let file_name = final_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    let content_type = mime::content_type_for_extension(file_name, mime_overrides);
    Some((bytes, content_type))
}

/// `Response::with_header` の `Err` を「当該ヘッダを付与しない」側へ倒す
/// ヘルパ（`crates/plugin-cors/src/lib.rs` の `try_add_header` と同一原則）。
/// `with_header` は失敗時に `self` を返さない契約のため、呼び出し前に
/// `Response` を複製し、失敗時はその複製（変更前の状態）を返す。
/// body は複製の前に取り出し、コピーしない。
fn try_add_header(mut response: Response, name: &str, value: &str) -> Response {
    let body = std::mem::take(&mut response.body);
    let fallback = response.clone();
    let mut response = response.with_header(name, value).unwrap_or(fallback);
    response.body = body;
    response
}

/// `crate::plugin::try_intercept`（`crates/core`）から呼ばれる静的ファイル配信のエントリポイント。
///
/// `GET` かつ `config` の `mount` に一致するパスだけを処理する（`HEAD` は
/// [`try_handle_static_head`]）。それ以外は `None` を返し、
/// 呼び出し元が既定 `Handler`（未登録時 404）へフォールスルーする（モジュール冒頭 doc を参照）。
///
/// - 戻り値: `mount` に一致し [`StaticFilesConfigBuilder::fallthrough_on_miss`] が既定 `false`
///   なら必ず `Some`。未検出・パス走査試行・サイズ超過等のあらゆる失敗は一律 404
///   （モジュール冒頭 doc のフェイルクローズ方針）。`fallthrough_on_miss` 有効時は、配信対象を
///   確定できなければ `Some(404)` の代わりに `None` を返して既定 `Handler` への委譲を促す。
/// - 末尾スラッシュ 1 個（`<mount>/dir/`）は「ディレクトリ要求」として `dir/index.html` を解決する。
/// - I/O: `canonicalize`・`metadata`・`read` はすべて `spawn_blocking` 内（非公開関数
///   `resolve_and_read`）に閉じる（`.claude/rules/coding-rust.md`）。`spawn_blocking` 自体が
///   失敗（内部 panic）した場合もフェイルクローズで 404 を返す。
///
/// # Examples
///
/// ```
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_plugin_static::{StaticFilesConfig, try_handle_static};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// // 一意な一時ディレクトリへ index.html を書き込み、配信されることを確認する。
/// let mut dir = std::env::temp_dir();
/// dir.push(format!("fandhe-plugin-static-doctest-{}", std::process::id()));
/// std::fs::create_dir_all(&dir).unwrap();
/// std::fs::write(dir.join("index.html"), b"<h1>hi</h1>").unwrap();
///
/// let config = StaticFilesConfig::builder("/static", &dir).build().unwrap();
///
/// let buf = b"GET /static/index.html HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let response = try_handle_static(&head, &config).await.unwrap();
/// assert_eq!(response.status, 200);
/// assert_eq!(response.body, b"<h1>hi</h1>");
///
/// // 末尾スラッシュ付きディレクトリ URL も index.html を解決する（イシュー #418）。
/// let buf = b"GET /static/ HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let response = try_handle_static(&head, &config).await.unwrap();
/// assert_eq!(response.status, 200);
/// assert_eq!(response.body, b"<h1>hi</h1>");
///
/// // 対象外パス（mount 不一致）は None（フォールスルー）。
/// let buf = b"GET /api/todos HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// assert!(try_handle_static(&head, &config).await.is_none());
///
/// // パストラバーサル試行は 404（一律フェイルクローズ）。
/// let buf = b"GET /static/../secret HTTP/1.1\r\nHost: h\r\n\r\n";
/// let ParseOutcome::Complete { head, .. } = parse_request_head(buf).unwrap() else {
///     unreachable!()
/// };
/// let response = try_handle_static(&head, &config).await.unwrap();
/// assert_eq!(response.status, 404);
///
/// std::fs::remove_dir_all(&dir).unwrap();
/// # }
/// ```
pub async fn try_handle_static(head: &RequestHead, config: &StaticFilesConfig) -> Option<Response> {
    // メソッドは大文字小文字を区別する（`Router` と同じ。RFC 9110 9.1）。
    if head.method() != "GET" {
        return None;
    }
    serve(head, config).await
}

/// `HEAD` 要求に、同じパスへの `GET` と同じ応答を返す（RFC 9110 9.3.2）。
///
/// `HEAD`（大文字小文字を区別する完全一致）だけを処理し、他のメソッドは `None`。パスの検証・
/// サイズ上限・[`StaticFilesConfigBuilder::fallthrough_on_miss`] を含め、解決の経路は
/// [`try_handle_static`] と同一で、ファイルも実際に読む（`GET` と食い違わないようにするため）。
///
/// # 本文の扱い
///
/// 返す [`Response`] は **`GET` と同じ本文を持つ**。`Content-Length` と圧縮の有無は後段の処理が
/// 本文から決めるため、ここでは消さない。**呼び出し元は、ヘッダを確定した後に本文を送らないこと**
/// （コアの接続ループがこれを行う）。
///
/// ```
/// use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
/// use fandhe_backend_plugin_static::{StaticFilesConfig, try_handle_static_head};
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() {
/// let dir = std::env::temp_dir().join(format!("fandhe-static-head-doctest-{}", std::process::id()));
/// std::fs::create_dir_all(&dir).unwrap();
/// std::fs::write(dir.join("a.txt"), b"hello").unwrap();
/// let config = StaticFilesConfig::builder("/static", &dir).build().unwrap();
///
/// let ParseOutcome::Complete { head, .. } =
///     parse_request_head(b"HEAD /static/a.txt HTTP/1.1\r\nHost: h\r\n\r\n").unwrap() else { unreachable!() };
/// let response = try_handle_static_head(&head, &config).await.unwrap();
/// assert_eq!(response.status, 200);
/// assert_eq!(response.body.len(), 5); // `Content-Length: 5` の元になる
/// # std::fs::remove_dir_all(&dir).unwrap();
/// # }
/// ```
pub async fn try_handle_static_head(
    head: &RequestHead,
    config: &StaticFilesConfig,
) -> Option<Response> {
    if head.method() != "HEAD" {
        return None;
    }
    serve(head, config).await
}

/// `GET` / `HEAD` 共通の解決と応答の組み立て。メソッドは呼び出し元が確認済み。
async fn serve(head: &RequestHead, config: &StaticFilesConfig) -> Option<Response> {
    let path = head.path();
    let tail = strip_mount(path, &config.mount)?;

    // 配信対象を確定できなかった場合の応答を一箇所に集約する。
    // `fallthrough_on_miss` 有効時は失敗クラスを問わず一律 `None`
    // （既定 `Handler` へ委譲）にし、無効時は従来どおり一律 404 で確定させる
    // （モジュール冒頭 doc・`StaticFilesConfigBuilder::fallthrough_on_miss` の doc
    // に記載した「失敗クラス間で応答を区別しない」オラクル回避方針）。
    let miss = |config: &StaticFilesConfig| -> Option<Response> {
        if config.fallthrough_on_miss {
            None
        } else {
            Some(Response::empty(404))
        }
    };

    // 末尾スラッシュ 1 個は「ディレクトリ要求」（SSG が生成する `/posts/hello/`
    // 形式の URL 互換、イシュー #418）として受理し、`index.html` 解決を試みる。
    // 除去は 1 個のみに限定し、連続スラッシュ由来の空セグメント拒否（下記
    // `is_safe_segment` 検証・「正規化しない」方針）は後退させない。
    let (tail, dir_request) = match tail.strip_suffix('/') {
        Some(stripped) => (stripped, true),
        None => (tail, false),
    };
    // `/static//`（mount 直後が連続スラッシュ）は除去後も tail が空のまま
    // 残る。mount 直下の `/static/`（既存挙動、tail が最初から空）とは区別し、
    // 一律 404（フォールスルー有効時は一律 None）で連続スラッシュ拒否方針を維持する。
    if dir_request && tail.is_empty() {
        return miss(config);
    }

    let segments: Vec<&str> = if tail.is_empty() {
        Vec::new()
    } else {
        tail.split('/').collect()
    };
    if !segments.iter().all(|segment| is_safe_segment(segment)) {
        return miss(config);
    }

    let root = config.root.clone();
    let max_file_bytes = config.max_file_bytes;
    // `(String, &'static str)` の値部分は 'static のため、`Vec` ごと
    // そのまま move できる（[`StaticFilesConfig::mime_overrides`] の doc）。
    let mime_overrides = config.mime_overrides.clone();
    // `Vec<&str>` は 'static ではないため、所有権を持つ `String` へ変換して
    // spawn_blocking クロージャへ move する。
    let owned_segments: Vec<String> = segments.iter().map(|s| (*s).to_string()).collect();

    let outcome = tokio::task::spawn_blocking(move || {
        let refs: Vec<&str> = owned_segments.iter().map(String::as_str).collect();
        resolve_and_read(&root, &refs, dir_request, max_file_bytes, &mime_overrides)
    })
    .await;

    match outcome {
        // `spawn_blocking` 自体の失敗（内部 panic 等）もフェイルクローズで 404
        // （`fallthrough_on_miss` 有効時は同じく `None`）。
        Err(_) => miss(config),
        Ok(None) => miss(config),
        Ok(Some((bytes, content_type))) => {
            let response = Response::new(200, bytes).with_content_type(content_type);
            // MIME スニッフィング対策（`.claude/rules/security.md` A05、
            // `crates/plugin-static/src/mime.rs` の doc と対）。
            Some(try_add_header(
                response,
                "X-Content-Type-Options",
                "nosniff",
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fandhe_backend_http::request::{ParseOutcome, parse_request_head};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn head_from(buf: &[u8]) -> RequestHead {
        match parse_request_head(buf).unwrap() {
            ParseOutcome::Complete { head, .. } => head,
            other => panic!("unexpected parse outcome: {other:?}"),
        }
    }

    /// ファイルを指すシンボリックリンクを OS 中立に作成する（イシュー #680）。
    ///
    /// 本番コード（`resolve_and_read`・`is_safe_segment`）に `cfg(unix)`
    /// 分岐は存在しない（二層防御は最初から OS 非依存に書かれている）ため、
    /// テスト側のリンク作成 API のみをここで吸収し、シンボリックリンク経由の
    /// root 脱出拒否テストを 3 OS（ubuntu/macos/windows、イシュー #679 の
    /// test matrix）すべてで常時実行できるようにする。
    #[cfg(unix)]
    fn test_symlink_file(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }
    #[cfg(windows)]
    fn test_symlink_file(target: &Path, link: &Path) {
        std::os::windows::fs::symlink_file(target, link).unwrap();
    }
    #[cfg(not(any(unix, windows)))]
    fn test_symlink_file(_target: &Path, _link: &Path) {
        // 未対応 OS で黙って無検証にならないよう明示的にビルドを落とす
        // （フェイルクローズ、`.claude/rules/security.md`）。
        compile_error!("test_symlink_file: unsupported OS (neither unix nor windows)");
    }

    /// ディレクトリを指すシンボリックリンクを OS 中立に作成する
    /// （[`test_symlink_file`] のディレクトリ版、イシュー #680）。
    #[cfg(unix)]
    fn test_symlink_dir(target: &Path, link: &Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }
    #[cfg(windows)]
    fn test_symlink_dir(target: &Path, link: &Path) {
        std::os::windows::fs::symlink_dir(target, link).unwrap();
    }
    #[cfg(not(any(unix, windows)))]
    fn test_symlink_dir(_target: &Path, _link: &Path) {
        compile_error!("test_symlink_dir: unsupported OS (neither unix nor windows)");
    }

    /// テスト専用の一意な一時ディレクトリ（`Drop` で自動削除、std のみで実装）。
    struct TempDir(PathBuf);

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    impl TempDir {
        fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let mut path = std::env::temp_dir();
            path.push(format!(
                "fandhe-plugin-static-test-{}-{n}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn write(&self, rel: &str, contents: &[u8]) -> PathBuf {
            let target = self.0.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&target, contents).unwrap();
            target
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn config_for(dir: &TempDir) -> StaticFilesConfig {
        StaticFilesConfig::builder("/static", dir.path())
            .build()
            .unwrap()
    }

    // --- StaticFilesConfig::builder / build ---

    #[test]
    fn build_rejects_missing_leading_slash_mount() {
        let dir = TempDir::new();
        let err = StaticFilesConfig::builder("static", dir.path())
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::InvalidMount(_)));
    }

    #[test]
    fn build_rejects_trailing_slash_mount() {
        let dir = TempDir::new();
        let err = StaticFilesConfig::builder("/static/", dir.path())
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::InvalidMount(_)));
    }

    #[test]
    fn build_accepts_root_mount() {
        let dir = TempDir::new();
        let config = StaticFilesConfig::builder("/", dir.path()).build().unwrap();
        assert_eq!(config.mount, "/");
    }

    #[test]
    fn build_rejects_nonexistent_root() {
        let mut missing = std::env::temp_dir();
        missing.push("fandhe-plugin-static-does-not-exist");
        let err = StaticFilesConfig::builder("/static", missing)
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::RootNotAccessible(_)));
    }

    #[test]
    fn build_rejects_root_that_is_a_file() {
        let dir = TempDir::new();
        let file = dir.write("not-a-dir.txt", b"x");
        let err = StaticFilesConfig::builder("/static", file)
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::RootNotADirectory));
    }

    // --- フォールスルー（対象外パス・非 GET） ---

    #[tokio::test]
    async fn falls_through_when_prefix_does_not_match() {
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /api/todos HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
    }

    #[tokio::test]
    async fn falls_through_for_non_get_method() {
        let dir = TempDir::new();
        dir.write("index.html", b"hi");
        let config = config_for(&dir);
        let head = head_from(b"POST /static/index.html HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
    }

    // --- HEAD ---

    #[tokio::test]
    async fn head_resolves_exactly_like_get() {
        let dir = TempDir::new();
        dir.write("app.js", b"0123456789");
        dir.write("docs/index.html", b"<h1>docs</h1>");
        dir.write("big.bin", &[0u8; 64]);
        dir.write(".env", b"secret");
        for fallthrough in [false, true] {
            let config = StaticFilesConfig::builder("/static", dir.path())
                .max_file_bytes(32)
                .fallthrough_on_miss(fallthrough)
                .build()
                .unwrap();
            for path in [
                "/static/app.js",
                "/static/app.js?v=1",
                "/static/docs/",
                "/static/docs",
                "/static/app.js/",
                "/static/missing",
                "/static/big.bin",
                "/static/.env",
                "/static/../secret",
                "/static//app.js",
                "/api",
            ] {
                let get = head_from(format!("GET {path} HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes());
                let head = head_from(format!("HEAD {path} HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes());
                let want = try_handle_static(&get, &config).await;
                let got = try_handle_static_head(&head, &config).await;
                assert_eq!(
                    got.map(|r| r.serialize(true)),
                    want.map(|r| r.serialize(true)),
                    "{path} fallthrough={fallthrough}"
                );
            }
        }
    }

    #[tokio::test]
    async fn each_entry_point_handles_only_its_method() {
        let dir = TempDir::new();
        dir.write("a.txt", b"hi");
        let config = config_for(&dir);
        let head = head_from(b"HEAD /static/a.txt HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
        for method in ["get", "Get", "head", "Head"] {
            let h =
                head_from(format!("{method} /static/a.txt HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes());
            assert!(try_handle_static(&h, &config).await.is_none(), "{method}");
        }
        for method in ["GET", "POST", "head", "Head"] {
            let h =
                head_from(format!("{method} /static/a.txt HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes());
            assert!(
                try_handle_static_head(&h, &config).await.is_none(),
                "{method}"
            );
        }
    }

    // --- 許可系 ---

    #[tokio::test]
    async fn serves_regular_file_with_content_type_and_nosniff() {
        let dir = TempDir::new();
        dir.write("app.js", b"console.log('hi')");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/app.js HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"console.log('hi')");
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.contains("Content-Type: text/javascript; charset=utf-8\r\n"));
        assert!(text.contains("X-Content-Type-Options: nosniff\r\n"));
    }

    #[tokio::test]
    async fn serves_directory_index_html() {
        let dir = TempDir::new();
        dir.write("index.html", b"<h1>root</h1>");
        let config = config_for(&dir);
        let head = head_from(b"GET /static HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"<h1>root</h1>");
    }

    #[tokio::test]
    async fn serves_subdirectory_index_html() {
        let dir = TempDir::new();
        dir.write("docs/index.html", b"<h1>docs</h1>");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/docs HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"<h1>docs</h1>");
    }

    // --- 末尾スラッシュ（ディレクトリ要求、イシュー #418） ---

    #[tokio::test]
    async fn serves_subdirectory_index_html_with_trailing_slash() {
        let dir = TempDir::new();
        dir.write("docs/index.html", b"<h1>docs</h1>");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/docs/ HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"<h1>docs</h1>");
    }

    #[tokio::test]
    async fn serves_root_index_html_with_trailing_slash() {
        let dir = TempDir::new();
        dir.write("index.html", b"<h1>root</h1>");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/ HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"<h1>root</h1>");
    }

    #[tokio::test]
    async fn serves_directory_index_with_trailing_slash_on_root_mount() {
        let dir = TempDir::new();
        dir.write("docs/index.html", b"<h1>docs</h1>");
        let config = StaticFilesConfig::builder("/", dir.path()).build().unwrap();
        let head = head_from(b"GET /docs/ HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"<h1>docs</h1>");
    }

    #[tokio::test]
    async fn trailing_slash_on_regular_file_returns_404() {
        let dir = TempDir::new();
        dir.write("app.js", b"console.log('hi')");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/app.js/ HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn double_trailing_slash_returns_404() {
        let dir = TempDir::new();
        dir.write("docs/index.html", b"<h1>docs</h1>");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/docs// HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn trailing_slash_only_after_mount_double_slash_returns_404() {
        let dir = TempDir::new();
        dir.write("index.html", b"<h1>root</h1>");
        let config = config_for(&dir);
        let head = head_from(b"GET /static// HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn directory_without_index_html_with_trailing_slash_returns_404() {
        let dir = TempDir::new();
        std::fs::create_dir_all(dir.path().join("empty")).unwrap();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/empty/ HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn symlink_directory_escaping_root_with_trailing_slash_is_rejected() {
        let outside = TempDir::new();
        outside.write("index.html", b"<h1>secret</h1>");
        let dir = TempDir::new();
        let link = dir.path().join("escape");
        test_symlink_dir(outside.path(), &link);
        // リンクが実際に機能していることを事前確認する。壊れたリンク
        // （canonicalize が失敗し早期に None を返す）でも結果的に 404 に
        // なるため、事前 assert なしでは「防御ロジックを検証していないのに
        // テストが通る」偽陽性グリーンが起こりうる（イシュー #680）。
        assert_eq!(
            std::fs::canonicalize(&link).unwrap(),
            std::fs::canonicalize(outside.path()).unwrap()
        );
        let config = config_for(&dir);
        let head = head_from(b"GET /static/escape/ HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn unknown_extension_falls_back_to_octet_stream() {
        let dir = TempDir::new();
        dir.write("data.unknownext", b"binary");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/data.unknownext HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.contains("Content-Type: application/octet-stream\r\n"));
    }

    #[tokio::test]
    async fn file_exactly_at_max_bytes_is_served() {
        let dir = TempDir::new();
        dir.write("exact.bin", &[0u8; 16]);
        let config = StaticFilesConfig::builder("/static", dir.path())
            .max_file_bytes(16)
            .build()
            .unwrap();
        let head = head_from(b"GET /static/exact.bin HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
    }

    // --- 拒否系（一律 404） ---

    #[tokio::test]
    async fn rejects_literal_dotdot_segment() {
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/../secret HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn rejects_dotdot_in_middle_segment() {
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/a/../../b HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn percent_encoded_traversal_is_treated_as_literal_and_not_found() {
        // パーセントデコードしない方針のため `%2e%2e` はリテラルなファイル名
        // として扱われ、そのような名前のファイルは存在しないため 404 になる
        // （バイパスではなく通常の未検出、モジュール冒頭 doc の「正規化しない」方針）。
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/%2e%2e/secret HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn rejects_empty_segment_from_consecutive_slashes() {
        let dir = TempDir::new();
        dir.write("a/b.txt", b"x");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/a//b.txt HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[test]
    fn is_safe_segment_rejects_backslash_and_nul() {
        assert!(!is_safe_segment("a\\b"));
        assert!(!is_safe_segment("a\0b"));
        assert!(is_safe_segment("normal-file.txt"));
    }

    #[test]
    fn is_safe_segment_rejects_leading_dot() {
        assert!(!is_safe_segment(".env"));
        assert!(!is_safe_segment(".git"));
        assert!(!is_safe_segment(".htpasswd"));
    }

    #[tokio::test]
    async fn rejects_dotfile_at_root() {
        // 公開 root 直下に `.env` が置かれた設定ミスがあっても配信しない
        // （OWASP A01/A05）。
        let dir = TempDir::new();
        dir.write(".env", b"SECRET=leak");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/.env HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn rejects_dotdir_nested_file() {
        // `.git/config` のようにドットディレクトリ配下のファイルも同様に
        // 一律 404 とする（先頭セグメントで拒否するため到達しない）。
        let dir = TempDir::new();
        dir.write(".git/config", b"[core]\n");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/.git/config HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn missing_file_returns_404() {
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/does-not-exist.txt HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn directory_without_index_html_returns_404() {
        let dir = TempDir::new();
        std::fs::create_dir_all(dir.path().join("empty")).unwrap();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/empty HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn file_over_max_bytes_returns_404() {
        let dir = TempDir::new();
        dir.write("big.bin", &[0u8; 32]);
        let config = StaticFilesConfig::builder("/static", dir.path())
            .max_file_bytes(16)
            .build()
            .unwrap();
        let head = head_from(b"GET /static/big.bin HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn symlink_within_root_is_served() {
        let dir = TempDir::new();
        let target = dir.write("real.txt", b"hello");
        test_symlink_file(&target, &dir.path().join("link.txt"));
        let config = config_for(&dir);
        let head = head_from(b"GET /static/link.txt HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
    }

    #[tokio::test]
    async fn symlink_escaping_root_is_rejected() {
        let dir = TempDir::new();
        let outside = TempDir::new();
        outside.write("secret.txt", b"top-secret");
        let target = outside.path().join("secret.txt");
        let link = dir.path().join("escape.txt");
        test_symlink_file(&target, &link);
        // リンクが機能していることの事前確認（偽陽性グリーン対策、イシュー #680）。
        assert_eq!(
            std::fs::canonicalize(&link).unwrap(),
            std::fs::canonicalize(&target).unwrap()
        );
        let config = config_for(&dir);
        let head = head_from(b"GET /static/escape.txt HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    // --- mime オーバーライド API（イシュー #423） ---

    #[tokio::test]
    async fn webmanifest_is_served_with_manifest_content_type_via_builtin_table() {
        // オーバーライド未登録でも内蔵テーブルだけで解決される（受け入れ基準本丸）。
        let dir = TempDir::new();
        dir.write("manifest.webmanifest", b"{}");
        let config = config_for(&dir);
        let head = head_from(b"GET /static/manifest.webmanifest HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.contains("Content-Type: application/manifest+json\r\n"));
        assert!(text.contains("X-Content-Type-Options: nosniff\r\n"));
    }

    #[tokio::test]
    async fn custom_mime_mapping_is_served_with_registered_content_type() {
        let dir = TempDir::new();
        dir.write("file.custom", b"payload");
        let config = StaticFilesConfig::builder("/static", dir.path())
            .mime("custom", "application/x-custom")
            .build()
            .unwrap();
        let head = head_from(b"GET /static/file.custom HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.contains("Content-Type: application/x-custom\r\n"));
    }

    #[tokio::test]
    async fn mime_mapping_overrides_builtin_table_entry() {
        let dir = TempDir::new();
        dir.write("geo.json", b"{}");
        let config = StaticFilesConfig::builder("/static", dir.path())
            .mime("json", "application/geo+json")
            .build()
            .unwrap();
        let head = head_from(b"GET /static/geo.json HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.contains("Content-Type: application/geo+json\r\n"));
    }

    #[tokio::test]
    async fn mime_mapping_matches_case_insensitively() {
        let dir = TempDir::new();
        dir.write("FILE.CUSTOM", b"payload");
        let config = StaticFilesConfig::builder("/static", dir.path())
            .mime("custom", "application/x-custom")
            .build()
            .unwrap();
        let head = head_from(b"GET /static/FILE.CUSTOM HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.contains("Content-Type: application/x-custom\r\n"));
    }

    #[test]
    fn mime_leading_dot_is_normalized_to_bare_extension() {
        let dir = TempDir::new();
        let config = StaticFilesConfig::builder("/static", dir.path())
            .mime(".custom", "application/x-custom")
            .build()
            .unwrap();
        assert_eq!(
            config.mime_overrides,
            vec![("custom".to_string(), "application/x-custom")]
        );
    }

    #[test]
    fn mime_last_registration_for_same_extension_wins() {
        let dir = TempDir::new();
        let config = StaticFilesConfig::builder("/static", dir.path())
            .mime("custom", "application/first")
            .mime("custom", "application/second")
            .build()
            .unwrap();
        assert_eq!(
            config.mime_overrides,
            vec![("custom".to_string(), "application/second")]
        );
    }

    #[test]
    fn build_rejects_empty_mime_extension() {
        let dir = TempDir::new();
        let err = StaticFilesConfig::builder("/static", dir.path())
            .mime("", "application/x-custom")
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::InvalidMimeMapping(_)));
    }

    #[test]
    fn build_rejects_mime_extension_with_embedded_dot() {
        let dir = TempDir::new();
        let err = StaticFilesConfig::builder("/static", dir.path())
            .mime("a.b", "application/x-custom")
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::InvalidMimeMapping(_)));
    }

    #[test]
    fn build_rejects_mime_extension_with_path_separator() {
        let dir = TempDir::new();
        let err = StaticFilesConfig::builder("/static", dir.path())
            .mime("a/b", "application/x-custom")
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::InvalidMimeMapping(_)));
    }

    #[test]
    fn build_rejects_mime_content_type_with_crlf() {
        // ヘッダインジェクション対策（OWASP A03）: 構築時に確実に拒否する。
        let dir = TempDir::new();
        let err = StaticFilesConfig::builder("/static", dir.path())
            .mime("custom", "text/plain\r\nX-Injected: 1")
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::InvalidMimeMapping(_)));
    }

    #[test]
    fn build_rejects_empty_mime_content_type() {
        let dir = TempDir::new();
        let err = StaticFilesConfig::builder("/static", dir.path())
            .mime("custom", "")
            .build()
            .unwrap_err();
        assert!(matches!(err, StaticConfigError::InvalidMimeMapping(_)));
    }

    #[tokio::test]
    async fn symlink_directory_escaping_root_is_rejected() {
        let dir = TempDir::new();
        let outside = TempDir::new();
        outside.write("index.html", b"outside-index");
        let link = dir.path().join("escape-dir");
        test_symlink_dir(outside.path(), &link);
        // リンクが機能していることの事前確認（偽陽性グリーン対策、イシュー #680）。
        assert_eq!(
            std::fs::canonicalize(&link).unwrap(),
            std::fs::canonicalize(outside.path()).unwrap()
        );
        let config = config_for(&dir);
        let head = head_from(b"GET /static/escape-dir HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[test]
    fn is_safe_segment_rejects_colon() {
        // Windows のドライブプレフィックス（`C:`）が `PathBuf::push` で
        // `root` を丸ごと置き換えてしまう契約への対策、および NTFS
        // Alternate Data Stream 構文の防止（イシュー #680）。
        assert!(!is_safe_segment("C:"));
        assert!(!is_safe_segment("file.txt:hidden:$DATA"));
    }

    #[tokio::test]
    async fn rejects_drive_letter_like_segment_via_full_request_path() {
        // セグメント単体のユニットテストに加え、HTTP request-target の
        // パーサ自体は `:` を拒否しない（RFC 3986 pchar は `:` を許容）ため、
        // `is_safe_segment` の拒否が実際に `try_handle_static` 経由の
        // フルパスへも反映されることを回帰保証する（イシュー #680）。
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/C:/anything HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
        // ステータス行・ヘッダ・ボディの網羅的検証（AGENTS.md「アサーション
        // 網羅性」節）。`Response::empty(404)` は `Content-Type` を持たず
        // ボディも空であることをワイヤ直列化結果で確認する。
        assert!(response.body.is_empty());
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
        assert!(!text.contains("Content-Type:"));
    }

    #[tokio::test]
    async fn rejects_backslash_segment_via_full_request_path() {
        // バックスラッシュも `is_safe_segment` が拒否するが（Windows パス
        // 区切り誤用対策として既存 doc に記載済み）、フルパス経由での
        // 回帰保証を追加する（イシュー #680）。
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/..\\..\\secret HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
        // ステータス行・ヘッダ・ボディの網羅的検証（AGENTS.md「アサーション
        // 網羅性」節）。
        assert!(response.body.is_empty());
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
        assert!(!text.contains("Content-Type:"));
    }

    #[test]
    fn resolved_path_is_safe_rejects_colon_component() {
        // `is_safe_segment_relaxed` も `is_safe_segment` と同様に `:` を拒否することを回帰保証する。
        // unix では通常のファイル名文字として `:` を含むパスが実在しうる
        // （NTFS ADS 構文対策とは別に、字句検証層の契約を実体層でも
        // 後退させない）。
        let root = Path::new("/tmp/root");
        assert!(!resolved_path_is_safe(
            root,
            &root.join("file.txt:hidden:$DATA")
        ));
        assert!(!resolved_path_is_safe(
            root,
            &root.join("subdir").join("a:b")
        ));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_to_colon_named_file_is_rejected() {
        // `is_safe_segment` を通過する安全な名前
        // （`safe-link`）のシンボリックリンクが、`:` を含む実ファイル名
        // （unix では正当なファイル名文字）を指す場合でも配信されないこと
        // を実接続で確認する。`:` は Windows では実ファイル名に使えない
        // ため本テストは unix 限定（`resolved_path_is_safe_rejects_colon_component`
        // が OS 非依存の決定的カバレッジを担う）。
        let dir = TempDir::new();
        let target = dir.write("file.txt:hidden:$DATA", b"secret-via-colon-alias");
        let link = dir.path().join("safe-link");
        test_symlink_file(&target, &link);
        assert!(std::fs::canonicalize(&link).is_ok());

        let config = config_for(&dir);
        let head = head_from(b"GET /static/safe-link HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
        // ステータス行・ヘッダ・ボディの網羅的検証（AGENTS.md「アサーション
        // 網羅性」節）。`Response::empty(404)` は
        // `Content-Type` を持たずボディも空であることをワイヤ直列化結果で
        // 確認する（他の拒否系テストと同一パターン）。
        assert!(response.body.is_empty());
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
        assert!(!text.contains("Content-Type:"));
    }

    #[test]
    fn resolved_path_is_safe_rejects_leading_dot_component() {
        // 実ファイルシステムに触れない決定的テスト（8.3 短縮名生成の
        // 実環境依存性を排除する、イシュー #680）。字句検証をすり抜けた
        // 「短縮名っぽい」相対パスであっても、実体側の先頭ドット
        // コンポーネントを含む場合は拒否する。
        let root = Path::new("/tmp/root");
        assert!(!resolved_path_is_safe(
            root,
            &root.join("subdir").join(".env")
        ));
        assert!(resolved_path_is_safe(
            root,
            &root.join("subdir").join("app.js")
        ));
        // root 自身（残余コンポーネントなし）は常に安全。
        assert!(resolved_path_is_safe(root, root));
    }

    #[tokio::test]
    async fn reserved_device_name_like_segment_returns_404() {
        // Windows の予約デバイス名（CON/NUL/PRN/AUX/COM1-9/LPT1-9）は
        // 特別扱いせず、そのような実ファイルが存在しない限り一律 404 という
        // 既存の未検出方針にそのまま含まれることを確認する回帰テスト
        // （イシュー #680）。
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/CON HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
        // ステータス行・ヘッダ・ボディの網羅的検証（AGENTS.md「アサーション
        // 網羅性」節）。
        assert!(response.body.is_empty());
        let text = String::from_utf8(response.serialize(false)).unwrap();
        assert!(text.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
        assert!(!text.contains("Content-Type:"));
    }

    // --- fallthrough_on_miss（イシュー #419） ---

    #[tokio::test]
    async fn default_is_fail_closed_404() {
        // フラグ未指定（既定 false）なら未検出は従来どおり 404 で確定する
        // （後方互換の回帰ガード）。
        let dir = TempDir::new();
        let config = config_for(&dir);
        let head = head_from(b"GET /static/does-not-exist.txt HTTP/1.1\r\nHost: h\r\n\r\n");
        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 404);
    }

    #[tokio::test]
    async fn fallthrough_returns_none_for_missing_file() {
        let dir = TempDir::new();
        let config = StaticFilesConfig::builder("/static", dir.path())
            .fallthrough_on_miss(true)
            .build()
            .unwrap();
        let head = head_from(b"GET /static/does-not-exist.txt HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
    }

    #[tokio::test]
    async fn fallthrough_root_mount_returns_none_for_missing_file() {
        // イシュー #419 の再現構成: mount "/" + フォールスルー有効。
        let dir = TempDir::new();
        let config = StaticFilesConfig::builder("/", dir.path())
            .fallthrough_on_miss(true)
            .build()
            .unwrap();
        let head = head_from(b"GET /healthz HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
    }

    #[tokio::test]
    async fn fallthrough_still_serves_existing_file() {
        // フォールスルー有効でもヒット時は通常どおり配信する。
        let dir = TempDir::new();
        dir.write("app.js", b"console.log('hi')");
        let config = StaticFilesConfig::builder("/static", dir.path())
            .fallthrough_on_miss(true)
            .build()
            .unwrap();
        let head = head_from(b"GET /static/app.js HTTP/1.1\r\nHost: h\r\n\r\n");

        let response = try_handle_static(&head, &config).await.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"console.log('hi')");
    }

    #[tokio::test]
    async fn fallthrough_returns_none_for_traversal_attempt() {
        // パストラバーサル試行も一律 None（失敗クラスを区別しないオラクル回避方針）。
        let dir = TempDir::new();
        let config = StaticFilesConfig::builder("/static", dir.path())
            .fallthrough_on_miss(true)
            .build()
            .unwrap();
        let head = head_from(b"GET /static/../secret HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
    }

    #[tokio::test]
    async fn fallthrough_returns_none_for_dotfile_and_never_serves_it() {
        // 実在する .env であっても配信されず None（下流へ委譲）になる。
        let dir = TempDir::new();
        dir.write(".env", b"SECRET=leak");
        let config = StaticFilesConfig::builder("/static", dir.path())
            .fallthrough_on_miss(true)
            .build()
            .unwrap();
        let head = head_from(b"GET /static/.env HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
    }

    #[tokio::test]
    async fn fallthrough_returns_none_for_oversized_file() {
        let dir = TempDir::new();
        dir.write("big.bin", &[0u8; 32]);
        let config = StaticFilesConfig::builder("/static", dir.path())
            .max_file_bytes(16)
            .fallthrough_on_miss(true)
            .build()
            .unwrap();
        let head = head_from(b"GET /static/big.bin HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
    }

    #[tokio::test]
    async fn fallthrough_falls_through_for_non_get_method() {
        // 非 GET は fallthrough_on_miss の値によらず従来どおり None。
        let dir = TempDir::new();
        dir.write("index.html", b"hi");
        let config = StaticFilesConfig::builder("/static", dir.path())
            .fallthrough_on_miss(true)
            .build()
            .unwrap();
        let head = head_from(b"POST /static/index.html HTTP/1.1\r\nHost: h\r\n\r\n");
        assert!(try_handle_static(&head, &config).await.is_none());
    }

    // ヘッダ追加で本文を複製せず、同じ確保のまま戻すこと（イシュー #1433）。
    #[test]
    fn try_add_header_keeps_body_allocation() {
        let res = Response::new(200, vec![7u8; 64 * 1024]);
        let (ptr, len) = (res.body.as_ptr(), res.body.len());
        let out = try_add_header(res, "X-Content-Type-Options", "nosniff");
        assert_eq!(out.body.as_ptr(), ptr);
        assert_eq!(out.body.len(), len);
        assert_eq!(out.header("x-content-type-options"), Some("nosniff"));
    }

    // 追加に失敗したら元の応答（状態・本文・既存ヘッダ）をそのまま返すこと。
    #[test]
    fn try_add_header_failure_returns_original() {
        let res = Response::new(200, vec![7u8; 64 * 1024])
            .with_header("X-Pre", "1")
            .unwrap();
        let expected = res.clone();
        let ptr = res.body.as_ptr();
        let out = try_add_header(res, "X-Bad", "v\r\nX-Evil: 1");
        assert_eq!(out, expected);
        assert_eq!(out.body.as_ptr(), ptr);
    }
}
