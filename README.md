# synthv-server

Mac Studio 上の **Synthesizer V Studio 2 Pro**（既定歌声 DB: 宮舞モカ AI 2）を、Streamable HTTP MCP（`/mcp`）経由で操作・WAV 書き出しするためのサーバー兼 Lua ブリッジです。

## 構成

- **`synthv-server`**（Rust / `axum` + `rmcp`）:
  - `POST /mcp`: Streamable HTTP MCP エンドポイント（ステートレス）
  - `GET /healthz`: SynthV プロセス稼働・Lua ブリッジ接続・メモリ RSS ステータス
  - `GET /exports/{filename}`: 書き出し済み WAV ファイルの取得
- **`scripts/SynthVServerBridge.lua` / `StopSynthVServerBridge.lua`**:
  - Synthesizer V Studio 2 Pro の公式 Scripting API（Lua 5.4 + `SV:setTimeout`）で常駐し、アトミックファイル IPC（`/tmp/synthv-server`）でコマンドを処理します。
- **WAV 書き出し**:
  - macOS のネイティブ Accessibility API（`AXUIElement` / `CoreGraphics`）で Synthesizer V Studio 2 Pro の Render Panel から `Export to Files` を実行し、出力 WAV の RIFF/WAVE ヘッダ・非空・再生時間を検証します（REAPER 経由のオフラインプラグイン書き出しは SynthV 2 側の無音・ハング既知問題があるため不採用）。

## セットアップ（Mac Studio）

1. ビルド・署名・LaunchAgent 配備（GUI セッション `Aqua`、`:5019`）:

```bash
bash deploy/install-macos.sh
```

`deploy/install-macos.sh` は `target/release/synthv-server` を `~/Applications/SynthVServer.app` にバンドルし、ローカルの永続コード署名証明書で署名して `LaunchAgent`（`local.synthv-server`）へ登録します。また Lua ブリッジスクリプトを `~/Library/Application Support/Dreamtonics/Synthesizer V Studio 2/scripts/` へコピーします。

2. macOS の **システム設定 → プライバシーとセキュリティ → アクセシビリティ** で `SynthVServer` を初回のみ許可してください。永続署名により再ビルド後も権限が維持されます。許可後は `synthv-server` が Lua ブリッジの未接続を検知して自動で `Scripts > SynthV Server > Start Bridge` を開始します。
3. WAV 書き出しおよび `.svp` の GUI オープンには macOS の GUI セッションがアンロックされている必要があります（画面ロック中は `CGSSessionScreenIsLocked` を検知して即座にエラーを返します）。カスタムショートカットを使う場合は環境変数 `SYNTHV_EXPORT_SHORTCUT`（例: `cmd+shift+e`）も設定できます。

## リソース共存（Mac Studio 実測）

- ローカル LLM（`llama-server`、RSS 約 42 GiB / 96 GiB 機）と同居する前提での実測値:
  - `synthv-studio`: 待機時 RSS 約 389 MiB、アクティブ編集時 約 1.1 GiB、宮舞モカ AI 2 合成・WAV 書き出し時 約 1.27 GiB
  - `synthv-server`: RSS 約 13 MiB
- レンダリングスレッド数は `~/Library/Application Support/Dreamtonics/Synthesizer V Studio 2/settings/settings.xml` の `<LiveRender>` 設定で制御されます（既定値で 36 コア / 96 GiB 環境の `llama-server` と競合せず動作）。

## 主な MCP ツール

| カテゴリ | ツール |
|---|---|
| 状態・プロジェクト | `synthv_status`, `synthv_ensure_ready`, `synthv_get_project`, `synthv_set_tempo`, `synthv_remove_tempo`, `synthv_set_meter`, `synthv_remove_meter` |
| トラック | `synthv_list_tracks`, `synthv_add_track`, `synthv_update_track`, `synthv_remove_track` |
| ノート・歌詞 | `synthv_get_notes`, `synthv_add_notes`, `synthv_update_notes`, `synthv_remove_notes` |
| 調声パラメータ | `synthv_get_parameter`, `synthv_set_parameter_points`, `synthv_remove_parameter_points` |
| `.svp` / WAV 書き出し | `synthv_generate_svp`, `synthv_export_wav` |

## 検証コマンド

```bash
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
TMPDIR_LUA=$(mktemp -d) && SYNTHV_BRIDGE_DIR="$TMPDIR_LUA" lua5.4 tests/lua_bridge_test.lua && rm -rf "$TMPDIR_LUA"
```
