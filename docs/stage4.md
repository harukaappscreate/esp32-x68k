# 段階 4: グラフィック・スプライト・FM 音源・ADPCM・USB オーディオとデモ再生（`ver 0.1.0`）

状態: **完了（`ver 0.1.0`、2026-12-21）**。ESP32-S3-WROOM-1 N16R8 + ILI9341（SPI 40 MHz）+ ネイティブ USB 複合デバイス（CDC シリアル＋UAC 1.0 32 kHz ステレオ音声）で、フリーソフト『超連射68k ver1.10』（よっしん氏作、`CH68_110.xdf`、作者の公式ページで無料公開。リポジトリには同梱しない。[../NOTICE.md](../NOTICE.md) 参照）のデモ再生を絵と音つきで達成。

- **通常アクション（`bench3`）**: **10,001 kHz（実機 10 MHz の 100%、余裕 `wait=6.54%`）**、`c1=55 ms`
- **ボス戦（`bench4`、ラスター 6 分割 + ADPCM 63.7 KB）**: **9,099 kHz（実機 10 MHz の 90%）**、`c1=60 ms`
- **音声安定度（USB UAC 1.0 / 32 kHz）**: 47.1 秒間のデモで ISO パケット到達率 **99.99%**（`47,108 / 47,114 ms`）、ゲーム中の音切れ（`underruns` 増加 / `skips` / `iso_resets`）**0**

> **権利とライセンス**: エミュレーター本体は Rust（`no_std`、MIT、`haruka_apps`）で書き起こしたもの。第三者のコードは修正版 `xtensa-lx-rt`（`MIT OR Apache-2.0`）とテンプレート由来の `build.rs` だけで、GPL コードは含みません。`IPLROM.DAT` は逆アセンブル・解析・改変を行わず、無改変で実行するのみです。ROM・OS・デモ／ゲームイメージはリポジトリや配布物に含めません（[../NOTICE.md](../NOTICE.md) 参照）。

## 実装した機能

### 1. 10 MHz 実機ペース合わせ
- [main.rs](../firmware/esp32s3/src/main.rs) に実機と同じ **10 MHz（10 cycles/µs）** のペース制御を追加（既定 ON、再アンカー閾値 30 ms）。
- シリアル端末の `Ctrl+] p` で「10 MHz 上限」と「全速力（MAX）」を切り替え可能。
- Human68k `A>` での実機確認: **`10,000 kHz (100% of 10 MHz)`**、`pace=10MHz`、`wait=17.21%`。

### 2. グラフィック・スプライト・ラスター分割
- [render.rs](../crates/x68k-core/src/render.rs):
  - テキスト・16 / 256 / 65536 色グラフィック（2 ページ合成、256 色 2 ページ合成は 32-bit `read_volatile` ループで高速化）。
  - 最大 128 個の 16×16 スプライト（左右／上下反転、パレット、プライオリティ）と **16 ストリップ Y バケット化**（`strip_counts` / `strip_idx`）。
  - ビデオコントローラ `VC R1` に従うテキスト・スプライト・グラフィックのレイヤー優先度合成。
- [crtc.rs](../crates/x68k-core/src/crtc.rs) & [bus.rs](../crates/x68k-core/src/bus.rs):
  - `256×256` 解像度・ライン倍増（`is_line_doubled` / `visible_line`）に対応。
  - **CRTC `R09` ラスター割り込みチェイン修正**: `R06/R07/R09` 書き込み時に `cirq_active = self.cur_line == self.raster_line()` を即時再評価し、`MFP GPIP6` と同期。1 フレーム内に複数回（ボス戦では最大 6 段）発生する `R09` ラスター分割を取りこぼさないようにした。
  - **フレーム途中スプライト分割キャプチャ**: `MAX_SPRITE_SPLITS = 12`（`Box<[SpriteSplit]>` を `vec![...].into_boxed_slice()` で確保し、Xtensa のスタック一時配列を回避）。

### 3. FM 音源（YM2151 / OPM）＋ ADPCM（MSM6258）＋ ミキサー
- [opm.rs](../crates/x68k-core/src/opm.rs): 8 ch × 4 オペレータ純整数 FM シンセ（`no_std`）。`LOG_SIN_TABLE`・`EXP_TABLE`・`EG_INC`・`EG_RATE_SELECT`・`EG_RATE_SHIFT` を内部 SRAM（`.data`）へ配置。
- [adpcm.rs](../crates/x68k-core/src/adpcm.rs): OKI MSM6258 4-bit ADPCM デコーダと DMAC チャネル 3 のイベント駆動転送（OPM `CT1` と PPI Port C によるサンプリング周波数計算に対応）。
- [audio.rs](../crates/x68k-core/src/audio.rs): タイムスタンプ付き OPM レジスタ書き込みと ADPCM PCM イベントをステレオ 16-bit PCM に統合する `AudioMixer`（PC 版 `x68k-pc --wav` での 48 kHz WAV 書き出しでも確認済み）。

### 4. ネイティブ USB 複合デバイス（CDC-ACM + UAC 1.0）
- [usb_composite.rs](../firmware/esp32s3/src/usb_composite.rs): ESP32-S3 内蔵 USB-OTG FS（`GPIO20` D+ / `GPIO19` D-）と `embassy-usb-driver` による純 Rust 複合デバイス。
  - `VID 0x303A` / `PID 0x4002`、製造元 `haruka_apps`、製品名 `X68000 ESP32-S3`、シリアル `X68K0001`、音声入力 `X68000 Audio`。
  - **CDC-ACM シリアル**（`/dev/cu.usbmodemX68K00011`）: キーボード入力、起動／ベンチログ、`Ctrl+] b` または 1200 baud DTR ドロップによる ROM ダウンロードモード移行（`0x303a:0x1001` へ自動復帰）。
  - **UAC 1.0 Audio Streaming IN**: 32 kHz / 16-bit / ステレオ（128 B/ms ISO IN）。macOS の QuickTime Player 等でリアルタイム再生可能。`Ctrl+] a` で 500 Hz テストトーンと実音声を切り替え。

### 5. デュアルコア分担と最適化
- **Core 0**: 68000 CPU・バス・周辺機器・10 MHz ペース制御・フレームごとのイベント受け渡し。
- **Core 1**: [display.rs](../firmware/esp32s3/src/display.rs) の ILI9341 描画（SPI **40 MHz**、2 ライン GDMA ダブルバッファ、リフレッシュ約 61 Hz `0xB1=[0x00, 0x1F]`、更新間隔 **25 ms**、事前バイトスワップ `pal565`、帯ごとの `TickHook`）＋ OPM/ADPCM **32 フレーム**合成 ＋ USB ポーリング。モード切り替え時の画面クリア（`fill_with_hook`）やフレーム準備後にも `hook.on_tick()` を呼び、USB 音声途切れを防止。
- **メモリ配置（内部 SRAM 活用）**: 64 KB reclaimed 内部ヒープ上に `Machine`・`pcg`・`regs`・`pal`・`nz`・音声イベントキューを配置し、大容量の `ram`・`tvram`・`gvram`・`sram` を 8 MB Octal PSRAM（40 MHz）へ配置。
- **CPU / I/O / I-Cache 最適化**:
  - `Cpu::ctrl_word()` で `irq_dirty` / `trace_pending` / `stopped` / `halted` を 4 バイト境界に並べ、`l32i.n` 一発で判定（`empty(4c)` が 66 MHz → **100.7 MHz**、`empty(14c)` が 244 MHz → **312.3 MHz**）。
  - `$E88001`（MFP GPIP / H-SYNC ポーリング）の `Mfp::update_hsync_and_read_gpip` 化、`slice_frame_off` キャッシュ、IPL-ROM 読み出しの早期判定。
  - 割り込み・ADPCM・CRTC・DMAC のホット関数を `.rwtext`（IRAM）へ配置し、`ibus miss` を大きく削減。

## 実機計測の推移

| 段階 | 対象区間 | 速さ（実機比） | Core 1 描画 | 音声 / USB 状態 |
|---|---|---:|---:|---|
| 10 MHz ペース導入 | `A>` (`900-1500`) | 10,000 kHz (100%) | 82 ms | 音声なし、`wait=17.21%` |
| `CH68_110` 描画のみ（LCD 20 MHz） | `900-1500` | 8,277 kHz (82%) | 182 ms | 音声なし |
| 音声 Core 0 合成（LCD 20 MHz） | `900-1500` | 7,433 kHz (74%) | 163 ms | `audio=9.66%` |
| 音声＋USB 複合を Core 1 へ（初期、LCD 20 MHz） | `bench2` (`3600-4200`) | 7,960 kHz (79%) | 137 ms | `underruns=6,261` |
| LCD 40 MHz＋GDMA 帯ポーリング＋UAC 修正 | `bench2` (`3600-4200`) | 7,970 kHz (79%) | 74 ms | `underruns=3`, `iso_resets=0` |
| 256×256 最適化・SRAM 配置・`ctrl_word()`・`$E88001`・32 フレーム合成 | `bench2` / `bench3` | 9,064 / 10,001 kHz | 30 / 64 ms | `underruns=2 / 4`, `skips=0`, `iso_resets=0` |
| **最終 `ver 0.1.0`（ラスター 6 分割＋Y バケット＋32-bit GVRAM＋61 Hz LCD＋`.rwtext` 拡張）** | **`bench2` / `bench3` / `bench4`** | **9,061 / 10,001 / 9,099 kHz** | **27 / 55 / 60 ms** | **`underruns=2 / 2 / 2`, `skips=0`, `iso_resets=0`** |

### 最終 `ver 0.1.0` 実機ログ（そのまま）

```text
[ 38665ms INFO] bench: frames 900-1500, 108190200 cycles in 14355 ms => 7536 kHz (75% of 10 MHz), pace=10MHz, LCD 40 MHz, audio 32000 Hz, last text line "    C1    CU    CA    S1    SU    VOID  NWL   INS   N&CU  EOF"
[ 38666ms INFO] prof: total=132.6 ns/c (7536 kHz) | run=131.0 ns/c (98.79%) | audio=0.0 ns/c (0.02%) | handoff=0.1 ns/c (0.09%, 118x) | c1=118x/121ms | wait=1.1 ns/c (0.89%) | other=0.2 ns/c (0.19%)
[ 39140ms INFO] prof: w=29352 (3685 c/w) | empty(4c)=100748 kHz (9.9 ns/c) exec=121.1 (91.32%) | empty(14c)=312269 kHz (3.2 ns/c) exec=127.8 (96.38%)
[ 39140ms INFO] prof: cache ICACHE_CTRL=0x0000000f DCACHE_CTRL=0x0000000d MISC=0x00000007
[ 39140ms INFO] prof: ibus miss=38426/1521634664 (0.00%) | dbus spiram miss=1058498/116662586 (0.90%) | dbus flash miss=0
[ 39141ms INFO] ptrs: machine=0x3fca2fd8(SRAM) pcg=0x3fcdffe0(SRAM) regs=0x3fcdf7e0(SRAM) pal=0x3fce7fe0(SRAM) nz=0x3fce83e0(SRAM) sram=0x3c510000(PSRAM) ram=0x3c210000(PSRAM)
[ 93587ms INFO] bench2: frames 3600-4200, 82318804 cycles in 9084 ms => 9061 kHz (90% of 10 MHz), 256x256, pace=10MHz, audio 32000 Hz, peak=8006, keyons=65, adpcm=0 B, samples=290678, iso_pkts=84539, underruns=2, iso_resets=0, skips=0
[ 93588ms INFO] prof2: total=110.3 ns/c (9061 kHz) | run=98.4 ns/c (89.23%) | audio=0.0 ns/c (0.08%) | handoff=0.3 ns/c (0.31%, 317x) | c1=321x/27ms | wait=11.0 ns/c (10.05%) | other=0.3 ns/c (0.31%) | w=12244 (6723 c/w)
[ 93588ms INFO] prof2: ibus miss=37304/0 (0.00%) | dbus spiram miss=177436/33372772 (0.53%) | dbus flash miss=0
[110488ms INFO] bench3: frames 4800-5400, 82318804 cycles in 8231 ms => 10001 kHz (100% of 10 MHz), 256x256, pace=10MHz, audio 32000 Hz, peak=9706, keyons=583, adpcm=62355 B, samples=263424, iso_pkts=101438, underruns=2, iso_resets=0, skips=0
[110489ms INFO] prof3: total=100.0 ns/c (10001 kHz) | run=92.1 ns/c (92.16%) | audio=0.6 ns/c (0.68%) | handoff=0.1 ns/c (0.17%, 148x) | c1=148x/55ms | wait=6.5 ns/c (6.54%) | other=0.4 ns/c (0.42%) | w=13801 (5964 c/w)
[110489ms INFO] prof3: ibus miss=44652/0 (0.00%) | dbus spiram miss=687195/44204370 (1.55%) | dbus flash miss=0
[140701ms INFO] bench4: frames 6900-7500, 82318806 cycles in 9047 ms => 9099 kHz (90% of 10 MHz), 256x256, pace=10MHz, audio 32000 Hz, peak=14225, keyons=252, adpcm=63747 B, samples=289308, iso_pkts=131647, underruns=2, iso_resets=0, skips=0
[140702ms INFO] prof4: total=109.9 ns/c (9099 kHz) | run=107.8 ns/c (98.13%) | audio=0.8 ns/c (0.75%) | handoff=0.4 ns/c (0.41%, 146x) | c1=146x/60ms | wait=0.2 ns/c (0.25%) | other=0.4 ns/c (0.44%) | w=30568 (2692 c/w)
[140702ms INFO] prof4: ibus miss=42388/0 (0.00%) | dbus spiram miss=949881/48967371 (1.93%) | dbus flash miss=0
```

- `bench2 → bench4`（47,114 ms）の `Δiso_pkts` = `131,647 - 84,539 = 47,108`（到達率 **99.987%**）。`underruns` は `2` のまま増えず、`iso_resets=0`・`skips=0`。
- 段階 3 末尾と比べ、`ibus miss` は `bench` で 211K → 38K、`bench3` で 118K → 44K に減少。

## 成果物と検証（`ver 0.1.0`）

| 項目 | 値 |
|---|---|
| `firmware/esp32s3/x68k_app.bin` | 410,928 バイト（MD5 `608867ec63aed7fd8b688bc86463cb6d`） |
| `firmware/esp32s3/x68k_fs.img`（手元用・再配布不可） | 3,502,080 バイト（MD5 `3af6790ffac386cd226e5d0aa6115759`） |
| `firmware/esp32s3/x68k_all.bin`（手元用・再配布不可） | 6,713,344 バイト（MD5 `ebf0b5c2cc5b771f43fc63af5d14ae59`） |
| `.rwtext`（IRAM コード） | 100,116 バイト |
| `.stack`（空き内部 SRAM） | 182,060 バイト |
| フラッシュ設定 | `DIO` / `40m` / `16MB`（Checksum・Validation hash ともに valid） |
| PC 単体テスト（`cargo test --release`） | **28 / 28 通過** |

`x68k_all.bin` の構成（全領域バイト一致・隙間 `0xFF` を確認済み）:

| 開始位置 | 中身 | 大きさ | MD5 |
|---|---|---|---|
| `0x0` | `bootloader.bin` | 20,784 バイト | `0e9512a36dd5f1f19909cb535ca834fa` |
| `0x8000` | パーティション表（`partitions.csv`、4 KB） | 4,096 バイト | `54a0da72961599a288527ebd24d2bafd` |
| `0x10000` | `x68k_app.bin` | 410,928 バイト | `608867ec63aed7fd8b688bc86463cb6d` |
| `0x310000` | `x68k_fs.img`（`IPLROM.DAT`, `CGROM.DAT`, `CH68_110.XDF`, `HUMAN302.XDF`） | 3,502,080 バイト | `3af6790ffac386cd226e5d0aa6115759` |

※ `x68k_fs.img` と `x68k_all.bin` は手元の ROM・OS・デモディスクを含むため、`.gitignore` で除外しており、再配布しません。

## 実機ガードレールと `ver 0.2.0` への課題

### 守るべき実機ガードレール
- 内部 SRAM ヒープは 64 KB reclaimed 領域のみ（`esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 65536)`）。
- `.rwtext < 105,000 B`・`.stack >= 175,000 B` を維持し、`x68k_esp32s3` 側には `core1_short_spin` 以外の `#[esp_hal::ram]` を追加しない。
- `Box<[T]>` の初期化で大きな配列一時変数をスタックに置かない（`vec![...].into_boxed_slice()` を使用）。
- Core 1 の音声合成は 32 フレーム単位＋GDMA 毎帯の `hook.on_tick()` を維持する。
- `PSRAM_MODE = OctalSpi`、`PSRAM_FREQ = Freq40m`、`FlashFreq40m`、`DIO / 40m / 16MB` を維持する。

### `ver 0.2.0` 以降の候補
- ボス戦（`bench4`、90%）など最重場面の 100% 化
- BG レイヤー（PCG タイル背景）の実装
- USB Mass Storage（MSC）によるディスクの書き戻し・入れ替え
- ゲームパッド入力対応（『超連射68K』等の操作）
