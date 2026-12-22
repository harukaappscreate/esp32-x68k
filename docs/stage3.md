# 段階 3: 実機 10MHz に近づける

状態: **完了**（2026-12-21、ESP32-S3-WROOM-1 N16R8 + ILI9341 の実機で **12,084 kHz / 実機 10 MHz の 120.8% / 82.7 ns/c** を、JIT なしの純 Rust インタプリタで達成。段階 2 時点の 4,066 kHz から **2.97 倍**）。

## 計測のやり方（`x68k-stackchan` と同じ物差し）

先行事例である `kexi/x68k-stackchan`（MIT）の `docs/knowledge/` にある計測手法にならい、推測ではなく実機の数値を 1 段階ずつ確認しながら改善しました。

- **条件**: 電源投入（または `Ctrl+] r`）からフレーム 900〜1500（Human68k 3.02 が `A>` で待機している 600 フレーム、`108,190,210` サイクル）。
- **`ns/c` 分解**: `total` = `run`（CPU・バス実行）+ `draw`/`handoff`（描画または Core 1 への受け渡し）+ `other`（入力処理など）。
- **空 CPU の床（`empty(4c)` / `empty(14c)`）**: `Cpu::run_empty`（`ver 0.2.0` で削除）で命令実行と例外フレーム書き込みだけを除き、同じループ・イベント起床条件で回したときの 1 サイクルあたりの時間。`run - empty(4c)` を正味の命令実行コスト（`exec`）として比較。
- **ESP32-S3 EXTMEM キャッシュカウンタ**: I-Cache（32KB / 8-way / 32B、`ICACHE_CTRL=0x0000000f`）、D-Cache（64KB / 32B、`DCACHE_CTRL=0x0000000d`）、`CACHE_CONF_MISC=0x00000007` の実測値を記録。
- **PC 側プロファイル（`x68k-pc --profile`）**:
  - フレーム 900〜1500: `108,190,208` サイクル、`7,517,553` 命令、**平均 `14.39` サイクル/命令**
  - メモリ参照（合計 `23,248,923` 回）: RAM 上位（`$002000-`）**89.61%**、IPL-ROM **5.28%**、RAM 下位（`$000000-$001FFF`）**5.09%**、I/O **0.02%**、TVRAM **0.01%**
  - 命令群の上位: `0100 misc` **39.41%**、`0110 Bcc/BSR/BRA` **20.88%**、`0010 MOVE.L` **11.09%**、`0011 MOVE.W` **6.97%**、`1011 CMP/EOR` **4.42%**、`1101 ADD/ADDX` **4.42%**、`0000 imm/bit` **3.90%**、`0001 MOVE.B` **2.79%**
  - イベント起床: `8,085` 回（実機では `8,086` 回）、平均 `13,381.6` サイクル/回

## 実機計測の推移（フレーム 900〜1500）

| 段階 | 速さ | 実機 10 MHz 比 | total (ns/c) | run (ns/c) | draw / handoff | empty(4c) | exec (vs 4c) | I-Cache ミス | PSRAM D-Cache ミス率 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 開始時（段階 2 計測版） | 4,066 kHz | 40.7% | 245.9 | 159.2 | draw 86.3 (85x/109ms) | 40,968 kHz (24.4) | 134.8 | 306,734 | 0.17% |
| ステップ 1（描画を Core 1 へ） | 5,527 kHz | 55.3% | 180.9 | 180.6 | handoff 0.0 (c1 65x/98ms) | 39,607 kHz (25.2) | 155.4 | 325,100 | 0.16% |
| ステップ 2（Core 1 待機修正＋8px 描画＋IRAM） | 6,587 kHz | 65.9% | 151.8 | 151.7 | handoff 0.0 (c1 59x/82ms) | 41,540 kHz (24.0) | 127.7 | 19 (0.00%) | 0.18% |
| ステップ 3（RAM 高速経路＋`group4` ジャンプ表＋`ae-timing` 分離） | 8,403 kHz | 84.0% | 118.9 | 118.9 | handoff 0.0 (c1 46x/82ms) | 41,628 kHz (24.0) | 94.9 | 18 (0.00%) | 0.22% |
| ステップ 4（`#[repr(C)]` 配置＋`ea` インライン化＋`u32` 化＋1 分岐ループ） | 9,223 kHz | 92.2% | 108.4 | 108.4 | handoff 0.0 (c1 41x/82ms) | 41,786 kHz (23.9) | 84.5 | 10 (0.00%) | 0.19% |
| **ステップ 5（32 ビット化＋`Cpu::run`/`exec` 一体化＋長語高速経路＋境界チェック除去）** | **12,084 kHz** | **120.8%** | **82.7** | **82.7** | **handoff 0.0 (c1 32x/82ms)** | **66,640 kHz (15.0)** | **67.7** | **12 (0.00%)** | **0.16%** |

※ ステップ 5 の平均命令長での空 CPU 床は `empty(14c) = 214,657 kHz (4.6 ns/c)`、正味 `exec = 78.1 ns/c (94.43%)`。  
※ 参考値（`x68k-stackchan`）: JIT なしで `7,962 kHz`、Xtensa JIT ありで `10,063 kHz`。

ステップ 5 の実機ログ（そのまま）:

```text
[ 30130ms INFO] bench: frames 900-1500, 108190210 cycles in 8953 ms => 12084 kHz (120% of 10 MHz), LCD 20 MHz, last text line "    C1       CU       CA       S1       SU         VOID     NWL      INS      N&CU     EOF"
[ 30131ms INFO] prof: total=82.7 ns/c (12084 kHz) | run=82.7 ns/c (99.97%) | handoff=0.0 ns/c (0.00%, 32x) | c1=32x/82ms | other=0.0 ns/c (0.02%)
[ 30841ms INFO] prof: w=8086 (13379 c/w) | empty(4c)=66640 kHz (15.0 ns/c) exec=67.7 (81.86%) | empty(14c)=214657 kHz (4.6 ns/c) exec=78.1 (94.43%)
[ 30841ms INFO] prof: cache ICACHE_CTRL=0x0000000f DCACHE_CTRL=0x0000000d MISC=0x00000007
[ 30842ms INFO] prof: ibus miss=12/390843165 (0.00%) | dbus spiram miss=76376/45470637 (0.16%) | dbus flash miss=0
```

## 各ステップの変更内容

### ステップ 1: 描画を Core 1 に分離（`4,066 → 5,527 kHz`, +35.9%）
- `VideoState` と `render_span_volatile`（[render.rs](../crates/x68k-core/src/render.rs)）、`panel_row_with`（[scale.rs](../crates/x68k-frontend/src/scale.rs)）、`draw_snapshot`（[display.rs](../firmware/esp32s3/src/display.rs)）を追加。
- `CpuControl::start_app_core`（`APP_CORE_STACK: Stack<8192>`、32 ビット atomic のみ使用）で Core 1 に ILI9341 描画と SPI 転送を分離。
- Core 0 の描画負荷 `86.3 ns/c`（全体の 35.1%）を `0.0 ns/c` に削減。

### ステップ 2: Core 1 待機修正＋8 ピクセル描画＋IRAM 配置（`5,527 → 6,587 kHz`, +19.2%）
- Core 1 の待機ループが空の `core::hint::spin_loop()` のままだと LLVM に削除され、Core 1 が 240 MHz で `SYSTIMER` と `FORCE_DRAW.swap`（`s32c1i`）を連打して Core 0 の I-Cache を奪っていたことが判明。`#[esp_hal::ram]` 関数内で `core::hint::black_box(n)` を使う待機に修正し、`swap` 前に `load` 確認を入れた。
- `render_span_volatile` にテキスト専用 8 ピクセルまとめ描画を追加し、Core 1 描画時間を `98ms → 82ms` に短縮。
- `m68k` と `x68k-core` のホット関数に `#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]` を付け、Flash I-Cache ミスを **325,100 → 19（0.00%）** に激減させた。

### ステップ 3: RAM 高速経路＋`group4` 改善＋`ae-timing` 分離（`6,587 → 8,403 kHz`, +27.6%）
- `X68kBus` の `read_byte` / `read_word` / `write_byte` / `write_word` を `#[inline(always)]` の RAM 高速経路と `#[cold] #[inline(never)]` の `*_slow` に分割（[bus.rs](../crates/x68k-core/src/bus.rs)）。
- 全体の 39.4% を占める `group4` の 22 段線形 `if` 判定を `(op >> 8) & 0xF` のジャンプ表に置き換え、4,096 命令すべてで一致する単体テスト `group4_dispatch_matches_all_4096_opcodes` を追加（[ops.rs](../crates/m68k/src/ops.rs)）。
- アドレスエラー用の `instr_start` / `acc` 更新を `cfg!(feature = "ae-timing")` の内側に閉じ込め、`read32` / `write32` の奇数チェック重複除去と `push32` / `pop32` のインライン化を実施（[lib.rs](../crates/m68k/src/lib.rs)）。

### ステップ 4: 構造体配置＋`ea` インライン化＋`u32` 化＋1 分岐ループ（`8,403 → 9,223 kHz`, +9.8%）
- `X68kBus` と `Cpu` に `#[repr(C)]` を付けてホットフィールドを先頭（オフセット 0..32）へ寄せ、Xtensa の 2 バイト命令 `l32i.n` / `s32i.n` で触れるようにした。
- `ea.rs` / `ops.rs` の内部引数（`op` / `mode` / `reg` / `cc` / `kind`）を `u32` 化し、`l32r 0xffff; and` を削減。
- `ea` と `read_operand` で頻出の `mode <= 2`（`Dn` / `An` / `(An)`）をインライン展開し、`3..=7` を `ea_slow` へ分離。
- `Cpu::run` の 5 つのまれな判定を 1 分岐に統合、`op_move<const SZ>` を定数特化、`group4_cold` を分離。

### ステップ 5: 32 ビットサイクル管理＋`Cpu::run`/`exec` 一体化（`9,223 → 12,084 kHz`, +31.0%）
- 実行ループ内を 32 ビットの `slice_cycles` / `slice_limit` に変更し、ループ終了時に 64 ビット `self.cycles` に合算。毎命令の 64 ビット繰り上がり付き加算・期限比較を撤廃（[lib.rs](../crates/m68k/src/lib.rs)）。
- `bus.now` の更新を 0.02% の I/O 経路（と CRTC 書き込み）に入った時だけの遅延更新に変更（[bus.rs](../crates/x68k-core/src/bus.rs)）。`op_move`・`BSR`・`JSR` はメモリ書き込み後にサイクルを加算し、I/O 時刻を 1 サイクル単位で完全維持。
- `Cpu::run` を独立した `.rwtext` 関数にし、`exec` を `#[inline(always)]` で一体化して毎命令の `callx8 exec` を撤廃（`run_frame` は `4,232 B → 818 B`）。
- `read32` / `write32` に 1 回の範囲チェックで済む RAM 高速経路（`try_read_long_fast` / `try_write_long_fast`）を追加。
- `self.ir` 保存をエラー時のみ（`ir_override` 対応）にし、`ea.rs` と `op_movem` のレジスタ添字を `& 7` マスクして `Cpu::run` 内の `panic_bounds_check` を **0 件** にした。

## 得られた主な Xtensa / ESP32-S3 知見

- **PSRAM（40 MHz オクタル）の D-Cache ミス率は 0.16〜0.22%** にすぎず、ボトルネックは PSRAM ではなく **Flash I-Cache 競合** と **インタプリタ本体の命令数・関数呼び出し・64 ビット演算** だった。
- Xtensa の LLVM では空の `core::hint::spin_loop()` ループが最適化で消去されるため、待機ループには `#[esp_hal::ram]` 内で `core::hint::black_box` が必要。
- 実験的なインラインアセンブラ（`asm!`）は nightly 機能フラグが必要で安定版では使えないが、`#[repr(C)]` 配置・`u32` 化・`& 7` マスク・32 ビット化・ループ一体化だけで十分な機械語品質が出せた。
- ステップ 5 では速度だけでなくコードサイズも縮小し、`.rwtext` は **約 82.9 KB → 75,216 B**、空き内部 SRAM（`.stack`）は **229,984 B** まで広がった。

## 成果物と検証

| 項目 | 値 |
|---|---|
| `firmware/esp32s3/x68k_app.bin` | 291,680 バイト（md5 `6bc76a78f9cc36c81412d0b61e7e886e`） |
| `firmware/esp32s3/x68k_all.bin` | 5,451,776 バイト（md5 `90488e3cd81674c9c4fcf14362369569`） |
| `.rwtext`（IRAM コード） | 75,216 バイト |
| `.stack`（空き内部 SRAM） | 229,984 バイト |
| フラッシュ設定 | `DIO` / `40m` / `16MB`（Checksum・Validation hash ともに valid） |

`x68k_all.bin` の中身（全領域バイト一致を確認済み）:

| 開始位置 | 中身 | 大きさ | md5 |
|---|---|---|---|
| `0x0` | `bootloader.bin` | 20,784 バイト | `0e9512a36dd5f1f19909cb535ca834fa` |
| `0x8000` | パーティション表（`partitions.csv`、4 KB） | 4,096 バイト | `54a0da72961599a288527ebd24d2bafd`（エントリ部 `7e5db5cb4be4dec89daa7999dd2c0c51`） |
| `0x10000` | `x68k_app.bin` | 291,680 バイト | `6bc76a78f9cc36c81412d0b61e7e886e` |
| `0x310000` | FAT16（`IPLROM.DAT`, `CGROM.DAT`, `HUMAN302.XDF`） | 2,240,512 バイト | `ee18fbd7f740c4e688d30bd448486222` |

PC 側での検証（全ステップ完了後）:
- `cargo test --release` および `cargo test --release --features m68k/ae-timing`: **全件通過**
- 1,500 フレーム完全一致（段階 2 基準とビット単位で同一）:
  - `cycles=270471154`、`pc=008756`、`sr=2004`、`bus errors 4 (last EAFC14)`、`io reads 67603 writes 41386`、`fdc sectors read 291`、`bench=108190212 cycles`
  - PC ベンチ速度: `2,320 MHz → 2,617 MHz`（ステップ 5 で +12.8%）

## 段階 4 への引き継ぎ

- **ペース合わせ（10 MHz 上限）**: 現在は段階 4 の速度回帰を追いやすくするため、全速力（120.8%）＋フレーム 1500 での `bench:` / `prof:` 自動計測を残している。実機 10 MHz のペース合わせは、段階 4 の音声出力（FM 音源 / ADPCM）と同期させて導入する。
- **液晶 SPI クロック**: ジャンパ線での安定動作を優先し、20 MHz のまま維持している（Core 1 上で 1 フレーム描画 82 ms、Core 0 への影響は `0.0 ns/c`）。
