# NOTICE

本プロジェクト（esp32-x68k）は MIT ライセンスで配布します（`LICENSE`）。
Copyright (c) 2026 haruka_apps

ソースコードは、次の 2 つを除いて本プロジェクトで書き起こしたものです。

- `firmware/esp32s3/patches/xtensa-lx-rt/`: `xtensa-lx-rt 0.23.0`（`MIT OR Apache-2.0`、esp-rs）に修正を加えたコピー（下の「ビルド時に取得するもの」を参照）。
- `firmware/esp32s3/build.rs`: esp-generate のテンプレートが生成したもの（esp-generate は `MIT OR Apache-2.0`）。

`web/pad.html` には、`crates/x68k-view` を WebAssembly に翻訳したものを埋め込んであります（`tools/make_view.py`）。本プロジェクトのプログラムのほかに、Rust の標準ライブラリ（core、alloc、compiler-builtins。`MIT OR Apache-2.0`、The Rust Project Developers）の一部が入っています。

`firmware/esp32s3/src/messages.rs` の字の絵は、`tools/make_messages.py` で東雲フォント（パブリックドメイン）から作ったものです。

## X68000 の ROM・OS について

**このリポジトリには X68000 の ROM も OS も含みません。ディスクイメージも、このプロジェクトで作った `games/penguin-strike/PENGUIN.XDF`、`games/bg-test/BGTEST.XDF`、`games/deeper/DEEPER.XDF`（中身はそれぞれのプログラムだけ、MIT）を除いて含みません。** ROM・OS は使う人が自分で用意して `roms/` に置きます（`roms/` は `.gitignore` で除外しています）。

| ファイル | 内容 | 入手 |
|---|---|---|
| `IPLROM.DAT` | IPL-ROM（128KB、$FE0000〜$FFFFFF） | 権利各社が無償公開（X68000 LIBRARY: http://retropc.net/x68000/software/sharp/ ） |
| `HUMAN302.XDF` | Human68k version 3.02 システムディスク | 同上 |
| `CGROM.DAT` | 文字 ROM の代わり | 公開対象外。`tools/make_cgrom.py` で東雲フォントなどから作る |

### 無償公開の許諾条件（同梱の「許諾条件.txt」より、本プロジェクトに関係する点）

権利者はシャープ株式会社・株式会社ハドソン・株式会社計測技研・株式会社アクセス・株式会社アイエヌシーの 5 社です。許諾は使用権の許諾であり、著作権の移転ではありません。

- 本ソフトウェア製品とその成果物は、X シリーズ実機とそのエミュレーター上でのみ使用できる。
- 複製・解析・改変は自由。ただし成果物は無償配布のみで、営利目的の行為は禁止。改変した成果物を配布・公開するときはソースコードも同時に公開する。再頒布するときは許諾条件の文書を添付する。
- **別表１に挙げられたものは「営利を目的としない配布・複製は自由。ただし解析または改変は認められない」。別表１の 14 番目は「X68000／X68030 シリーズパソコン本体内蔵 ROM の $FE0000 番地から $FFFFFF 番地までのプログラム部分」、つまり IPL-ROM である。**

このため本プロジェクトでは次のようにしています。

- IPL-ROM は**無改変のまま実行するだけ**にする。逆アセンブル・パッチ・内容の抜き出し（ROM 内のフォントの流用を含む）はしない。デバッグはエミュレーター側の観察（I/O レジスタへの読み書きなど）と、公開資料・他のエミュレーターの記録に基づいて行う。
- Human68k は別表１に含まれないが、本プロジェクトは改変せずにそのまま起動するだけにする。
- どちらもリポジトリに含めない。配布物（ソース・バイナリ）にも含めない。
- ユーザーが自分で用意したデモ・ゲームのディスクイメージ（`CH68_110.xdf` など）も同様に、リポジトリや配布物には含めません。それらをまとめたローカル書き込み用イメージ（`x68k_fs.img`、`x68k_all.bin`）は `.gitignore` で除外しています。

再配布を考える場合は、必ず許諾条件の原文を確認してください。

### 動作確認に使ったゲーム『超連射68k』について

段階 4 の確認には、よっしん（FAMIBE NO YOSSHIN）氏のフリーソフト『超連射68k ver1.10』の X68000 版ディスクイメージ `CH68_110.xdf` を使いました。

- 入手先: 作者の公式ページ https://yosshin4004.github.io/x68k/crs68k/official/index.html （無料で公開されている）
- 公式ページに載っている sha256 は `6d8169ef89654fd7986b65eecfb5444dc496ac8e2f888b385a6b531ea3ef2146`。確認に使ったファイルと一致した。
- 権利表記: プログラム・グラフィック ©1995 1998 FAMIBE NO YOSSHIN、サウンド ©1995 1998 LOSER KASHIWAGI。
- 公式ページには再配布の条件が書かれていない。そのため本プロジェクトでは再配布せず、使う人がそれぞれ公式ページから入手する形にしています。

### 自作ゲーム『PENGUIN STRIKE』『奥へ、もっと奥へ（DEEPER）』と確認用ディスク『BG TEST』について

`games/penguin-strike/`、`games/deeper/`、`games/bg-test/` のプログラム・絵・曲・効果音・ディスクイメージ（`PENGUIN.XDF`、`DEEPER.XDF`、`BGTEST.XDF`）は、このプロジェクトで作ったもので、MIT ライセンスです。例外は DEEPER の題名の日本語 6 文字で、東雲フォント（パブリックドメイン）の字形を使っています。IPL-ROM の中身は解析しておらず、公開されている IOCS の呼び出し方だけを使っています。IOCS コールの番号は PROJECT C Library の `iocs.h`（パブリックドメイン）を参照しました。書き込み用イメージ `penguin_fs.img`・`bgtest_fs.img` は IPL-ROM を含むため除外しています。

### CGROM について

CGROM（漢字フォント ROM）は無償公開の対象外です。`tools/make_cgrom.py` で東雲フォント（BDF）から代わりのイメージを作れます。生成したイメージもリポジトリには含めません。

## テスト・参考に使うもの（同梱しない）

| 名前 | ライセンス | 使い方 |
|---|---|---|
| [SingleStepTests/m68000](https://github.com/SingleStepTests/m68000) | MIT | 68000 コアの命令単位テスト。`tools/fetch_sst.sh` で取得 |
| [東雲フォント](http://openlab.ring.gr.jp/efont/shinonome/) | 実質パブリックドメイン | 使う人が取得して `tools/make_cgrom.py` で変換（液晶の案内文に使う字だけは、上のとおり同梱） |

## ビルド時に取得するもの（同梱しない）

ESP32-S3 用ファームウェア（`firmware/esp32s3`）は、ビルド時に次のクレートを crates.io から取得します。いずれも MIT または Apache-2.0 です。

| 名前 | 用途 |
|---|---|
| esp-hal, esp-alloc, esp-println, esp-storage, esp-bootloader-esp-idf | ESP32-S3 のハードウェア制御・メモリ確保・ログ・フラッシュ・パーティション表 |
| embassy-usb-driver | ネイティブ USB（CDC-ACM + UAC 1.0、マスストレージ）用ドライバトレイト。PC でのテストにも使う |
| log, critical-section | ログ、排他制御 |

`firmware/esp32s3/patches/xtensa-lx-rt/` は、`xtensa-lx-rt 0.23.0`（`MIT OR Apache-2.0`、元は `esp-rs/esp-hal`、Copyright 2021 esp-rs）にパッチを当てたコピーです。ライセンス文は同じフォルダの `LICENSE-MIT` と `LICENSE-APACHE`（esp-hal のリポジトリ、crate 公開時のコミット `160b107` のもの）です。`rustc 1.100` で `Reset` 内の分割された `global_asm!` が並び替えられる不具合を回避するため、`Reset` を単一の `cfg_global_asm!` ブロックにまとめています。

`firmware/esp32s3/bootloader.bin`（`.gitignore` で除外）は、ESP-IDF v5.5.2 の 2 段目ブートローダー（Apache-2.0）を `CONFIG_BOOTLOADER_FLASH_XMC_SUPPORT=n`・`CONFIG_ESP_CONSOLE_USB_SERIAL_JTAG=y` でビルドしたものです。`espflash flash` を使う場合は、`espflash` に同梱のブートローダー（Apache-2.0）が書き込まれます。ビルドしたファームウェアを配布する場合は、これらのライセンス表示を添付してください。

## 参考にした情報

コードは持ち込んでいません。設計と仕様の確認に次を読みました。

- [x68k-stackchan](https://github.com/kexi/x68k-stackchan)（MIT, Copyright (c) 2026 Kei Nakayama）: `docs/knowledge/` の記録（ブートの流れ、実装の落とし穴、イベント駆動化、CGROM の配置）。CGROM の 16x16 漢字の配置（区 1〜7 → 行 0〜6、区 16〜84 → 行 8〜76）はここに記載された事実に従っています。
- [msx68k](https://github.com/toyoshim-i/msx68k)（MIT OR Apache-2.0）: 構成の参考として README とドキュメントを読みました。
- MAME の X68000 ドライバのメモリマップとして知られている情報（どの領域がバスエラーになるか）。ソースは持ち込んでいません。
- wasm-68k（GPL-2.0）・Rumiga（GPL-3.0）・neetan（All rights reserved）のコードは読んでおらず、使っていません。
