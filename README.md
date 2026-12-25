# esp32-x68k

**English**: A Sharp X68000 emulator written in Rust, running on an ESP32-S3 with a small ILI9341 LCD. It boots Human68k and plays X68000 games with graphics and sound, at full speed (99–100% of the original 10 MHz machine in the games tested).

- FM and ADPCM sound over USB. Play with a gamepad (tested with a PS5 controller) or keyboard through a web page in Chrome or Edge.
- Includes [DEEPER](games/deeper/), an original 3D shooter for the X68000 (MIT).
- ROMs and the OS are **not** included. You need to provide your own.
- The documentation is in Japanese. Unofficial hobby project, no warranty. MIT License.

Rust で書いた X68000（シャープ、1987年）のエミュレーター。ESP32-S3 の上で Human68k を起動し、X68000 のゲームを絵と音つきで、ほぼ実機と同じ速さで動かせます。

- ライセンス: MIT（Copyright (c) 2026 haruka_apps）
- ROM・OS は同梱しません。扱いは [NOTICE.md](NOTICE.md) を読んでください。

## 現在の到達点

| 段階 | 内容 | 状態 |
|---|---|---|
| 1 | PC 上の Rust で IPL-ROM から Human68k の「A>」まで | **完了**（記録: [docs/stage1.md](docs/stage1.md)） |
| 2 | ESP32-S3 に載せて ILI9341 に「A>」 | **完了**（実機で `A>`・`dir` を確認、4,175 kHz / 実機の 41%。かんたん手順: [docs/easy_guide.md](docs/easy_guide.md)、詳しい記録: [docs/stage2.md](docs/stage2.md)） |
| 3 | 実機 10MHz に近づける | **完了**（JIT なしの純 Rust インタプリタで **12,084 kHz / 実機の 120.8%** を達成。記録: [docs/stage3.md](docs/stage3.md)） |
| 4 | グラフィック・スプライト・FM 音源・ADPCM、USB オーディオ、デモ再生 | **完了（`ver 0.1.0`）**（『超連射68K』デモを絵と音つきで再生。通常アクション **10,001 kHz / 100%**、ボス戦 **9,099 kHz / 90%**、USB UAC 1.0 32 kHz（測定した約 47 秒間で音切れの増加 0）。記録: [docs/stage4.md](docs/stage4.md)） |
| 5 | `ver 0.2.0`（ゲームパッド、最重場面の高速化、BG レイヤー、USB メモリ） | **完了（`ver 0.2.0`）**（PS5 のコントローラーで操作。高速化でボス戦も **10,001 kHz / 100%**。BG の表示。基板が USB ドライブになり、ROM とフロッピーを Finder で入れ替えられる。記録: [docs/stage5.md](docs/stage5.md)） |
| 6 | `ver 0.3.0`（画面の写真と録画、自作の 3D ゲーム） | **完了（`ver 0.3.0`）**（ブラウザーのページから、写真と音つきの動画を保存。自作の 3D シューティング『奥へ、もっと奥へ（DEEPER）』が、実機で **99〜100%** の速さで動く。記録: [docs/stage6.md](docs/stage6.md)） |

段階 1 で確かめたこと:

- 68000 コアは SingleStepTests/m68000 の **317,500 件すべて**で、レジスタ・メモリ・サイクル数が一致（アドレスエラーの 55,606 件を含む）。
- IPL-ROM（EXPERT 用 v1.0）から Human68k 3.02（フロッピー）が起動して `A>` が出る。`dir` も動く。

## 構成

```
crates/
  m68k/           68000 コア（no_std、アロケーションなし）
  x68k-core/      X68000 本体（no_std + alloc）。機械依存部分は host.rs のトレイトで分離
  x68k-frontend/  機械に依存しないフロントエンド処理（端末からのキー入力、小さな画面への縮小、ディスクの書き込み保持）
  x68k-view/      基板から届いた画面を、ブラウザーのページで絵にする（WebAssembly）
  flashfs/        小さな FAT16 リーダーと、フラッシュへの書き込み（no_std）
  usbdrive/       基板を USB ドライブに見せる処理（マスストレージ、まとめ書き。no_std、ver 0.2.0 から）
  x68k-pc/        PC 用フロントエンド（ヘッドレス。PNG と文字で画面を書き出す）
firmware/
  esp32s3/        ESP32-S3（N16R8）+ ILI9341 用ファームウェア（esp-hal、別ワークスペース）
web/
  pad.html        ゲームパッドとキーボードを基板へ送り、画面を映して録画するページ（Chrome / Edge）
tools/
  make_cgrom.py   東雲フォント（BDF）から CGROM の代わりを作る
  make_flashfs.py ROM とディスクイメージを入れた FAT16 イメージ（フラッシュ用）を作る
  make_messages.py 液晶に出す日本語の案内文を、東雲フォントから作る
  make_view.py    web/pad.html の描画プログラムを作り直す（描画の部分を変えたときだけ使う）
  make_all_image.py ファームウェアと FAT16 イメージを、0x0 に書く 1 つのファイルにまとめる
  fetch_sst.sh    SingleStepTests/m68000 を取得する
docs/
  stage1.md       段階 1 の記録
  stage2.md       段階 2 の記録と、実機への書き込み手順（ターミナルを使う方法）
  stage3.md       段階 3 の記録（高速化の計測と改善、12,084 kHz 達成）
  stage4.md       段階 4 の記録（グラフィック・スプライト・音源・USB 複合・デモ再生、ver 0.1.0）
  stage5.md       段階 5 の計画と記録（ver 0.2.0）
  stage6.md       段階 6 の計画と記録（ver 0.3.0、画面の保存と録画、3D ゲーム）
  easy_guide.md   ブラウザだけで書き込んで試す、かんたん手順
games/
  penguin-strike/ 自作の X68000 用ミニ縦シュー（デモプレイつき、MIT）。動作確認にも使える
  deeper/         自作の X68000 用 3D シューティング『奥へ、もっと奥へ』（デモプレイつき、MIT）
  bg-test/        BG（タイル背景）の表示を確かめる自作ディスク（MIT）
```

`x68k-core` が実装しているもの: メモリマップとバスエラー、MFP（タイマー・割り込み・キーボード受信）、CRTC（タイミング・テキストのラスターコピー・256×256／ライン倍増・`R09` ラスター割り込みチェイン）、ビデオコントローラ（パレット・優先度合成）、DMAC（チャネル 0 の FDC 転送、チャネル 3 の ADPCM 転送、メモリ間転送、チェイン）、FDC（uPD72065、XDF/DIM）、IOC、RTC、システムポート、PPI、OPM（YM2151、8 ch × 4 オペレータ純整数 FM 音源）、ADPCM（MSM6258、4-bit デコーダ）、スプライト（128 個・16×16・フレーム途中最大 12 段のラスター分割対応）、BG（2 面・8×8 と 16×16・スプライトとの優先順位、`ver 0.2.0` から）、テキスト／16・256・65536 色グラフィック合成、ステレオ `AudioMixer`。ESP32-S3 ファームウェア（`firmware/esp32s3/src/usb_composite.rs`）はネイティブ USB 複合デバイス（CDC-ACM シリアル＋UAC 1.0 32 kHz ステレオ音声入力）を実装しています。`ver 0.2.0` からは、再起動して USB ドライブになり、ROM とフロッピーのファイルを Finder などで入れ替えられます（`firmware/esp32s3/src/drive.rs`）。

時間の進め方はイベント駆動です。デバイスは「次に状態が変わる時刻」を返し、CPU はそこまで止まらずに走ります。命令ごとにデバイスを進めることはしません（x68k-stackchan の記録で速度の決め手になった点）。

## 自作のゲーム

[games/deeper](games/deeper/) は、3D シューティング『奥へ、もっと奥へ（DEEPER）』です（MIT）。巨大戦艦、夜の都市、トンネル、液体金属、フラクタルの核を抜けて、もとの場所まで戻ります。ビルド済みのディスク `DEEPER.XDF` を同梱しています（ROM・OS は入っていません）。

[games/penguin-strike](games/penguin-strike/) は、このプロジェクトで作った X68000 用の 1 面だけの縦シューです（MIT）。フロッピーから直接起動し、必要なのは IPL-ROM だけです。デモプレイは毎回同じ動きになるので、エミュレーターの動作確認にも使えます。ビルド済みのディスク `PENGUIN.XDF` を同梱しています（ROM・OS は入っていません）。

## PC で動かす

Rust（stable）が必要です。

1. `roms/` フォルダを作り（`mkdir -p roms`）、`IPLROM.DAT` と `HUMAN302.XDF` を置く（入手先は NOTICE.md）。
2. 文字を出すには CGROM の代わりが要ります。自由に使ってよい東雲フォントを取得して変換します（取得先は [docs/stage2.md](docs/stage2.md) の手順 3）。

   ```sh
   python3 tools/make_cgrom.py --kanji16 xfonts-shinonome-0.9.11/bdf/shnmk16.bdf \
       --ank16 xfonts-shinonome-0.9.11/bdf/shnm8x16r.bdf -o roms/CGROM.DAT
   ```

3. 起動して、画面を PNG と文字で書き出す。

   ```sh
   cargo run --release -p x68k-pc -- --rom roms/IPLROM.DAT --cgrom roms/CGROM.DAT \
       --fd0 roms/HUMAN302.XDF --frames 900 --png screen.png --text
   ```

   キー入力を送る例（700 フレーム目から `dir` と Enter）:

   ```sh
   cargo run --release -p x68k-pc -- --rom roms/IPLROM.DAT --cgrom roms/CGROM.DAT \
       --fd0 roms/HUMAN302.XDF --frames 1400 --key-start 700 --keys 'dir\n' --text
   ```

4. 320×240 の液晶に映る絵を確かめる（`--lcd-png out` で `out_fit.png` と `out_crop.png` を書き出す）。

5. 音声を WAV ファイルに書き出す（48 kHz ステレオ 16-bit PCM、`--fd1` で 2 枚目のフロッピーも指定可能）。

   ```sh
   cargo run --release -p x68k-pc -- --rom roms/IPLROM.DAT --cgrom roms/CGROM.DAT \
       --fd0 roms/CH68_110.xdf --fd1 roms/HUMAN302.XDF \
       --frames 5400 --wav out.wav --wav-start 3600
   ```

6. 動画（mp4、音つき）に書き出す（`ffmpeg` が必要）。

   ```sh
   cargo run --release -p x68k-pc -- --rom roms/IPLROM.DAT --cgrom roms/CGROM.DAT \
       --fd0 games/penguin-strike/PENGUIN.XDF --frames 3900 --video penguin.mp4 --video-start 500
   ```

7. 速度と内訳を測る（電源投入から 900 フレーム後、`A>` で待っている状態の 600 フレーム）。

   ```sh
   cargo run --release -p x68k-pc -- --rom roms/IPLROM.DAT --fd0 roms/HUMAN302.XDF --bench
   cargo run --release -p x68k-pc -- --rom roms/IPLROM.DAT --fd0 roms/HUMAN302.XDF --profile
   ```

その他のオプションは `--help` 相当の使い方表示（引数なしで実行）を見てください。`--trace-iocs` は IOCS の文字出力を `iocs_console.bin`（Shift_JIS）に書き出します。

## ESP32-S3 で動かす

### 配線

次の組み合わせで、動くことを確かめています。

- 基板: FREENOVE の ESP32-S3 WROOM（ESP32-S3-WROOM-1 **N16R8**。フラッシュ 16 MB、PSRAM 8 MB）
- 液晶: 2.4 インチ TFT SPI 240×320 V1.3（**ILI9341**）

どちらもピンが付いているものなら、ジャンパー線 8 本でつなげます。基板の端子の名前は、基板に書いてある文字です。

| 液晶の端子 | 基板の端子 | 役目 |
|---|---|---|
| VCC | **5V** | 電源 |
| GND | GND | 電源の 0 V |
| CS | **3**（GPIO3） | 液晶を選ぶ |
| RESET | **1**（GPIO1） | 液晶を初期化する |
| DC | **2**（GPIO2） | 命令と絵のデータを区別する |
| SDI（MOSI） | **42**（GPIO42） | 命令と絵のデータ |
| SCK | **41**（GPIO41） | データを送るタイミング |
| LED | **3V3** | 画面の明かり（いつも点灯） |

液晶のほかの端子（SDO（MISO）、`T_` で始まるタッチ用、`SD_` で始まる SD カード用）は、つなぎません。

- 線をつなぐ・外すときは、**USB ケーブルを抜いてから**にしてください。
- **「3」と「3V3」を取り違えないでください。** 名前が似ていて、基板の同じ側にあります。
- 5V につなぐのは、液晶の VCC だけです。基板の番号の端子（GPIO）は 3.3V 用で、5V をつなぐと壊れることがあります。
- 別の液晶を使うときは、VCC に 5V をつないでよいか、その液晶の説明書で確かめてください。3.3V 専用のものもあります。
- USB ケーブルは、「USB-OTG」（基板によっては「USB」）と書かれた方に挿します。「USB-UART」（または「COM」「UART」）の方ではありません。
- 番号を変えたいときは、`firmware/esp32s3/src/main.rs` の `GPIO` の番号を直して、ビルドし直します。

ほかの基板や液晶では確かめていません。

### 書き込み

このリポジトリには、書き込むイメージ（ファームウェア・ブートローダー・ROM・OS 入りの `x68k_all.bin` など）は入っていません。ROM・OS は自分で用意し、イメージは [docs/stage2.md](docs/stage2.md) の手順で自分で作ります。ブラウザ（Chrome）だけで書き込む手順は [docs/easy_guide.md](docs/easy_guide.md) にあります。ターミナルを使う手順（ツールの導入、ビルド、FAT16 イメージの作成、書き込み、キー入力の方法）は [docs/stage2.md](docs/stage2.md) にあります。

## テスト

```sh
cargo test --release                 # 単体テスト（ROM 不要）
tools/fetch_sst.sh                   # 68000 のテストデータを取得
cargo run --release -p m68k --example sst --features m68k/ae-timing -- third_party/m68000/v1
```

`ae-timing` はアドレスエラー時のサイクル数まで合わせるための計数で、テスト専用です（通常のビルドでは無効）。
