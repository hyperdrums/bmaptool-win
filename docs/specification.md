# bmaptool-win 開発仕様案

- Version: 0.1-draft
- Date: 2026-12-02
- Status: 提案仕様（未実装・Windows実機未検証）

## 1. 目的

Yocto/Wic が生成する RAW ディスクイメージと `.bmap` を利用し、Windows から SD カードや USB ストレージに必要なブロックのみを書き込むネイティブツールを開発する。WSL、Linux VM、外部ランタイムを不要とする。初期評価対象は Microchip PolarFire SoC Icicle Kit。将来的に Zynq、STM32MP、i.MX 等にも適用する。

## 2. 基本方針・対象範囲

- Rust、Windows 11 x64、単体 EXE を初期ターゲットとする。Windows 10 / ARM64 は後続評価。
- CLI を先行実装し、GUI は共通 Core の上に追加する。
- upstream bmaptool の `copy` と bmap v2.0 / SHA-256 に互換性を持たせる。完全互換は初期目標としない。
- MVP はローカルの非圧縮 RAW イメージ（`.wic`, `.img`, `.raw`）。拡張子ではなく内容と bmap に基づいて処理する。
- ファイルへの書き込みバックエンドを先に実装し、物理ディスクの操作は安全機構の実装後に追加する。
- 外部通信・テレメトリは不要。入力ファイルを変更しない。

## 3. CLI インターフェース

```powershell
bmaptool-win list
bmaptool-win copy image.wic '\\.\PhysicalDrive2'
bmaptool-win copy --bmap image.wic.bmap image.wic '\\.\PhysicalDrive2'
bmaptool-win copy --dry-run image.wic '\\.\PhysicalDrive2'
bmaptool-win copy --verify image.wic '\\.\PhysicalDrive2'
bmaptool-win copy --nobmap image.wic '\\.\PhysicalDrive2'
# Phase 4
bmaptool-win copy image.wic.gz '\\.\PhysicalDrive2'
```

| オプション | 仕様 |
|---|---|
| list | ディスク番号、モデル、容量、BusType、セクタサイズ、ボリューム、保護状態を列挙 |
| --bmap PATH | bmap の明示指定 |
| --dry-run | 入力・対象・書き込み範囲を確認。ロック、アンマウント、書き込みを実行しない |
| --verify | Flush 後、書き込み済み範囲を Readback 検証。既定では有効 |
| --no-readback | Readback のみ省略。入力チェックサム検証は維持 |
| --nobmap | bmap を使わず全イメージを書き込む明示モード |
| --yes | 非対話モード。事前取得した対象識別子を --device-id で指定すること。保護判定は解除しない |
| --device-id ID | 対象デバイス識別子との一致を要求 |
| --json | list / dry-run / 最終結果の機械可読出力（後続） |

`list`, `--dry-run`, `--verify`, `--no-readback`, `--device-id` は独自拡張。既定で bmap を自動探索し、見つからなければ停止する。圧縮拡張子を除いた名前と完全な入力名に `.bmap` を付けた候補を探索し、複数候補が存在する場合は明示指定を要求する。upstream の正確な探索順は互換試験で確認する。

## 4. bmap フォーマット

XML v2.0 を対象とする。主要フィールドは ImageSize、BlockSize、BlocksCount、MappedBlocksCount、ChecksumType、BmapFileChecksum、BlockMap/Range（chksum 属性）。Range は単一番号または inclusive の開始-終了番号。

```xml
<!-- 構造例。チェックサムは説明用であり実際には無効 -->
<bmap version="2.0">
  <ImageSize>1073741824</ImageSize>
  <BlockSize>4096</BlockSize>
  <BlocksCount>262144</BlocksCount>
  <MappedBlocksCount>8192</MappedBlocksCount>
  <ChecksumType>sha256</ChecksumType>
  <BmapFileChecksum>...</BmapFileChecksum>
  <BlockMap>
    <Range chksum="...">8192-16383</Range>
  </BlockMap>
</bmap>
```

### 4.1 検証規則

- XML 外部エンティティ・DTD を拒否し、入力サイズ、要素数、数値演算に上限を設ける。
- 必須フィールド、重複要素、バージョン、ハッシュ形式を検査する。MVP は SHA-256 のみ。
- `BlocksCount == ceil(ImageSize / BlockSize)`、Range の総ブロック数と MappedBlocksCount の一致を確認。
- 範囲は昇順・非重複・範囲内とし、逆転、オーバーフローを拒否する。
- bmap 自体のチェックサムは元ファイルのバイト列上でチェックサム値を同じ長さの ASCII 0 に置換して計算する。XML の再シリアライズは禁止。正確な処理は upstream fixtures と照合する。
- 各 Range のチェックサムは対象の非圧縮イメージデータを用いて照合する。
- イメージサイズ不一致、破損、未対応形式は書き込み前に拒否する。署名付き入力は署名検証を未実装の間は拒否し、真正性を保証しない。

### 4.2 アドレス計算

```text
offset = start * BlockSize
end_exclusive = min((end + 1) * BlockSize, ImageSize)
length = end_exclusive - offset
```

u64 の checked arithmetic を使用する。BlockSize と物理ディスクの論理セクタサイズは別概念。RAW I/O のアライメントが満たせないイメージは MVP では拒否し、暗黙のパディングは行わない。

### 4.3 Sparse Copy の意味

Mapped range は内容が全ゼロでも必ず書き込む。Unmapped range は物理ディスク上で変更しない。したがって既存のデータが残ることがあり、全イメージのバイト一致やデータ消去は保証しない。完全な RAW コピーが必要なら --nobmap を使用する（イメージ外は消去しない）。

## 5. アーキテクチャ

```mermaid
flowchart TD
    CLI[CLI] --> CORE[bmap-core]
    GUI[GUI / Phase 5] --> CORE
    CORE --> PARSER[XML parser / Validation]
    CORE --> READER[Image reader / Decompressor]
    CORE --> WRITER[Copy engine / Checksum / Progress]
    WRITER --> FILE[File backend / Tests]
    WRITER --> WIN[Windows device backend]
    WIN --> DEV[SD / USB storage]
```

```text
bmaptool-win/
  Cargo.toml
  crates/
    bmap-core/      # parser, checksum, image, copy, traits
    bmap-windows/   # enumeration, identity, volume, raw_io, safety
    bmap-cli/       # clap, confirmation, progress, exit codes
    bmap-gui/       # 後続
  tests/fixtures/
  docs/specification.md
  README.md
```

候補 crate: windows、quick-xml、sha2、clap、indicatif、thiserror、flate2、zstd、xz2、egui。バージョンとライセンスは採用時に確認し Cargo.lock で固定する。Core から Win32 API を直接呼ばない。unsafe は Windows backend に局所化する。

## 6. Windows Device Backend

| API / 機能 | 用途 |
|---|---|
| SetupAPI / Storage property query | デバイス列挙・識別情報 |
| CreateFileW | PhysicalDrive およびボリュームの直接アクセス |
| IOCTL_STORAGE_QUERY_PROPERTY | BusType、デバイス属性、アライメント |
| IOCTL_DISK_GET_LENGTH_INFO | ディスク容量 |
| IOCTL_DISK_GET_DRIVE_LAYOUT_EX | パーティション情報 |
| FindFirstVolumeW / FindNextVolumeW | ドライブ文字のないものを含むボリューム列挙 |
| IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS | ボリュームと物理ディスクの対応 |
| FSCTL_LOCK_VOLUME / FSCTL_DISMOUNT_VOLUME | 全関連ボリュームの排他制御 |
| SetFilePointerEx / WriteFile / ReadFile | RAW I/O |
| FlushFileBuffers | 書き込みのフラッシュ |
| IOCTL_DISK_UPDATE_PROPERTIES | ディスクレイアウト再認識の候補 |

管理者権限を必要とする操作は明示し、list は可能な限り非昇格で実行する。アクセス権、共有モード、セクタ境界、バッファアライメントは Microsoft 仕様に従う。デバイス固有の制約は実機評価で確認する。

## 7. 安全要件（必須・Fail Closed）

1. システム、ブート、EFI、ページファイル、実行中の OS が依存するディスクを保護する。判定不能なら拒否する。
2. MVP の物理書き込みは識別可能な SD / USB 接続ストレージに限定する。BusType や Removable 属性単独で安全判定しない。内部 SATA/NVMe は対象外。
3. 全ボリュームとディスクの対応を確認し、入力イメージや bmap、実行ファイルが対象上にある場合は拒否する。複数ディスクにまたがるボリュームも拒否する。
4. 容量、モデル、識別子、対象ボリューム、書き込み量、上書き警告を表示し、明示確認を要求する。
5. 確認前後と RAW ハンドル取得後に対象の同一性を再検証する。ディスク番号の再割り当て、抜き差し、識別不一致は停止条件。
6. 関連ボリュームをすべてロックしてからアンマウントし、書き込み完了までロックハンドルを保持する。失敗時は書き込み開始せず、取得済みハンドルを解放する。新規マウントや競合の扱いも実機で検証する。
7. エラー、キャンセル、切断時は新規書き込みを停止し、可能な範囲で Flush とハンドル解放を実施する。部分書き込みされたメディアは不完全と明示する。ロールバックは保証しない。
8. 保護機構を無効化する --force は設けない。RAII によるリソース管理を徹底する。

## 8. コピー処理フロー

1. 引数解析、入力ファイルを固定ハンドルで開く。
2. bmap を探索・解析・整合性検証する。
3. 入力サイズ、各 Range の SHA-256 を事前検証する（MVP の既定方針。書き込み時にも再検証）。
4. 対象ディスクの識別・容量・保護状態を確認し、予定書き込み範囲を表示する。
5. dry-run はここで終了する。
6. ユーザー確認後に対象の同一性を再確認し、全ボリュームをロック・アンマウントする。
7. 昇順 Range を処理する。ファイルは seek し、固定長バッファ（初期値 4 MiB、アライメントに応じ調整）で分割して RAW 書き込みする。short read/write は処理または明示エラーとする。
8. 入力 Range のチェックサムを再検証する。不一致は失敗とし以後の書き込みを停止する。
9. FlushFileBuffers を実行し、既定で各 mapped range を Readback して SHA-256 を比較する。--nobmap では全範囲を検証する。
10. ハンドルを解放し、必要に応じディスク再認識を行い、結果と統計を出力する。

事前検証で入力破損による部分書き込みリスクを低減するが、書き込み途中の I/O 障害は回避できない。Readback は OS から読み戻せたデータの検証であり、電源断後の永続性や媒体内部の健全性を完全には保証しない。

## 9. 圧縮イメージ対応（Phase 4）

`.wic.gz`, `.wic.xz`, `.wic.zst` を対象とする。bmap のオフセットは展開後のイメージ基準。初期実装は一時ファイルへの展開・検証後に通常コピーし、必要空き容量と展開上限を確認する。後続でストリーミング展開を実装し、unmapped range は展開・読み捨てして物理ディスクに書き込まない。事前検証を維持する場合は二回展開または検証済み一時ファイルを使用する。展開サイズ不一致、途中切断、不正な圧縮データは拒否する。

## 10. 出力・エラー仕様

進捗は mapped bytes を分母として表示し、全イメージサイズ、mapped bytes、skip bytes、書き込み速度、検証速度、経過時間を区別する。ログに入力内容そのものは記録しない。機密性のあるデバイス識別情報の外部送信は行わない。

| Exit code（独自案） | 意味 |
|---|---|
| 0 | 成功 / dry-run 完了 |
| 2 | 引数・入力形式不正 |
| 3 | bmap / 入力チェックサム不一致 |
| 4 | 対象保護・権限・ロック失敗 |
| 5 | 読み書き・Flush 失敗 |
| 6 | Readback 不一致 |
| 130 | ユーザーキャンセル |

## 11. テストと受入基準

### Unit / Integration

- 正常 bmap v2.0、単一 Range、複数 Range、全ゼロ mapped block、最終部分ブロック、4 GiB 超オフセット。
- 不正 XML、範囲重複、逆順、負数、オーバーフロー、チェックサム不一致、イメージ長不一致。
- ファイル backend を使い既知の非ゼロデータを配置し、mapped range の完全一致と unmapped range の不変を確認する。
- short I/O、書き込み失敗、Flush 失敗、キャンセルを mock で注入する。
- Windows で VHD 等を利用した隔離試験を行う。テスト用 backend と製品の物理ディスク安全制約を混同しない。

### 互換・実機試験

- Linux upstream bmaptool が生成した fixtures を利用し、両実装の mapped range と hash を比較する。
- Windows 11 x64 で USB SD リーダー、USB メモリを評価する。512B / 4KiB セクタの差を確認する。
- システムディスク、対象ロック不能、容量不足、対象差し替え、権限不足を拒否すること。実システムディスクへの破壊的試験は行わない。
- PolarFire SoC Yocto 公式イメージを専用 SD カードに書き込み、Linux 起動・rootfs マウントを確認する。HSS 等の起動条件は別途整備する。
- 同一媒体・同一イメージで全量コピーと比較し、実書き込みバイト数、処理時間、検証時間を記録する。速度目標は実測後に設定し、事前に倍率を保証しない。

## 12. 実装ロードマップ

| Phase | 内容 | 完了条件 |
|---|---|---|
| 1 | Core、bmap parser、ファイルコピー | upstream fixtures と unit test 合格 |
| 2 | Windows backend、安全機構 | 隔離試験と保護試験合格 |
| 3 | CLI、Readback、進捗、Icicle Kit | 専用 SD で Linux 起動確認 |
| 4 | 圧縮対応、性能改善 | gzip/xz/zstd の結果一致・メモリ上限確認 |
| 5 | GUI、配布、CI | 共通 Core 使用、署名・配布方式検討、Windows CI 合格 |
| 6 | 互換性拡張 | create、旧形式、署名検証、その他 OS を個別評価 |

GUI はイメージ選択、bmap 自動認識、対象選択、書き込み量表示、確認、進捗、結果表示を提供し、CLI と同一の安全ポリシーを適用する。GUI 専用の RAW 書き込み処理は作らない。

## 13. 非対象・未決事項

- MVP: upstream の create、bmap v1.x、OpenPGP 署名検証、URL/SSH 入力、eMMC boot partition、ネットワーク書き込み、内部ディスクへの書き込みは対象外。
- bmap 自体のチェックサム処理、探索順、最終ブロック処理は upstream の実装・fixtures に対する互換試験が必要。
- Windows の全ボリューム排他と再マウント抑止、デバイス識別子の安定性、各リーダーの RAW I/O、Flush / Readback は未実機検証。安全に保証できない構成は拒否する。
- 製品名 `bmaptool-win` は仮称。ライセンスは独立実装を前提に MIT または Apache-2.0 を候補とする。upstream のコードを流用する場合は別途ライセンス整合性を確認する。
- 本仕様は実装エージェント向けの初期案であり、コード生成、リポジトリ作成、実ディスクへの書き込みは未実施。

## 14. 一次資料

- Yocto Project bmaptool: https://github.com/yoctoproject/bmaptool
- bmaptool README: https://github.com/yoctoproject/bmaptool/blob/main/README.md
- bmaptool CHANGELOG: https://github.com/yoctoproject/bmaptool/blob/main/CHANGELOG.md
- Microsoft CreateFileW: https://learn.microsoft.com/ja-jp/windows/win32/api/fileapi/nf-fileapi-createfilew
- Microsoft FSCTL_LOCK_VOLUME: https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_lock_volume
- Microchip Yocto BSP: https://github.com/linux4microchip/meta-mchp

README / CHANGELOG と CreateFileW / FSCTL_LOCK_VOLUME の公開資料を確認した。その他の Win32 API の詳細契約と BSP の現行イメージ名は実装時に確認すること。
