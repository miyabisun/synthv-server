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
  - macOS の AppleScript / Accessibility API で Synthesizer V Studio 2 Pro の書き出し（`Export to Files`）を実行し、出力 WAV の RIFF/WAVE ヘッダ・非空・再生時間を検証します。

## セットアップ（Mac Studio）

1. ビルドと配置:

```bash
cargo build --release
mkdir -p ~/.local/bin
cp target/release/synthv-server ~/.local/bin/synthv-server
```

2. Lua ブリッジスクリプトを Synthesizer V Studio 2 のスクリプトフォルダへ配置:

```bash
cp scripts/SynthVServerBridge.lua scripts/StopSynthVServerBridge.lua \
  "$HOME/Library/Application Support/Dreamtonics/Synthesizer V Studio 2/scripts/"
```

3. Synthesizer V Studio 2 Pro で **スクリプト → スクリプトを再読み込み** → **SynthV Server → Start Bridge** を実行します。

4. `LaunchAgent` で常駐させる場合（GUI セッション `Aqua` 上で稼働）:

```bash
cp deploy/local.synthv-server.plist ~/Library/LaunchAgents/
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/local.synthv-server.plist
```

5. WAV 自動書き出しを使う場合は、macOS の **システム設定 → プライバシーとセキュリティ → アクセシビリティ** で `~/.local/bin/synthv-server`（または `osascript` を起動するホスト）を許可してください。SynthV 2 側で `Export to Files` にショートカットを割り当てた場合は、環境変数 `SYNTHV_EXPORT_SHORTCUT`（例: `cmd+shift+e`）を設定できます。

## 主な MCP ツール

| カテゴリ | ツール |
|---|---|
| 状態・プロジェクト | `synthv_status`, `synthv_get_project`, `synthv_set_tempo`, `synthv_remove_tempo`, `synthv_set_meter`, `synthv_remove_meter` |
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
