# bmaptool-win

Windows x64 向けの bmap v2.0 / SHA-256 対応ライター。ローカル非圧縮 RAW を新規ファイルか USB/SD ディスクへ書き込む。

## ダウンロード

[Releases](https://github.com/hyperdrums/bmaptool-win/releases) から zip を取得して展開する。インストール不要。

- `bmaptool-win-gui.exe`: GUI
- `bmaptool-win.exe`: CLI

## GUI

`bmaptool-win-gui.exe` を起動（ソースからは `target\release\bmaptool-win-gui.exe`）。物理ディスクへの書き込みには管理者権限が必要（画面の「管理者として再起動」で昇格）。

1. イメージを選択（ドラッグ＆ドロップ・起動引数も可。同名 `.bmap` があれば自動で使用、なければ全量書き込み）
2. 書き込み先を選択（USB/SD・書き込み可能・識別子ありのディスクのみ選択可。システム/ブート/NVMe/SATA/VHD は対象外）
3. イメージマップで書き込み内容を確認: パーティション帯（GPT/MBR を自動解析）、データ密度バー（マウスオーバーでオフセット・パーティション・データ率）、パーティションごとの書き込み量表、範囲一覧。書き込み中は現在位置をライムの線で表示
4. 書き込み後のディスク（プレビュー）: 選択ディスクの現在のパーティションと書き込み後の配置をディスク容量スケールで比較。消えるパーティション、残り容量（未割り当て・旧データ残存）、末尾ゼロクリア、GPT バックアップの位置を注記
5. 「検証のみ」で dry-run（wic と bmap の全範囲を SHA-256 照合。不一致はすべてマップに赤で表示し、オフセットとパーティションを列挙）、「書き込み」で消去確認ダイアログの後に書き込み。キャンセル可

## CLI

~~~powershell
cargo build --locked --release
.\target\release\bmaptool-win.exe list
.\target\release\bmaptool-win.exe copy --dry-run image.wic \\.\PhysicalDrive3
.\target\release\bmaptool-win.exe copy --erase-disk image.wic \\.\PhysicalDrive3
.\target\release\bmaptool-win.exe copy image.wic output.wic
cargo test --locked
~~~

## 書き込み手順（物理ディスク）

1. ディスク一覧を再取得し、選択時の番号・UniqueId・容量と一致するか照合（差し替え検出）、保護判定・容量・セクタ境界を確認
2. イメージの SHA-256 を事前検証
3. ディスク上の全ボリュームをロック・アンマウントし、書き込み終了までハンドルを保持
4. ロック後に再照合し、`\\.\PhysicalDriveN` へ write-through でセクタ整列書き込み（末尾の端数セクタはゼロ埋め）
5. イメージより後ろの末尾 1 MiB をゼロクリア（旧バックアップ GPT 対策）、フラッシュ
6. 書き込んだ範囲を読み戻して SHA-256 照合（`--no-readback` / GUI のチェックで省略可）
7. ロック解除後にパーティション情報を再読込

未マップ領域は書き換えない（bmaptool と同じ）。チェックサムは完全性確認用で、入力の真正性を保証しない。失敗・キャンセル時はディスク内容が不完全になる。圧縮入力は未対応。

テスト用の疎な GPT イメージと bmap は `python -I tools\make_test_image.py OUT_DIR [SIZE_MIB]` で生成できる。


## wic と bmap の整合性チェック

- 選択時: bmap の構造・bmap 自体のチェックサム・ImageSize とイメージサイズの一致（別ビルド/未展開の検出）
- dry-run: マップされた全範囲の SHA-256 をイメージと照合し、不一致範囲をすべて報告（終了コード 3）
- 書き込み時: 事前照合に加え、書き込み中の再ハッシュと読み戻し照合
- 未マップ領域は書き込みも照合もしない

## ライセンス

MIT License（[LICENSE](LICENSE)）

