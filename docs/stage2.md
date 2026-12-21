# 段階 2: ESP32-S3 に載せて ILI9341 に「A>」を出す

状態: **完了**（2026-12-21、ESP32-S3-WROOM-1 N16R8 + ILI9341 の実機で `A>` 表示と `dir` の動作を確認。4,175 kHz / 実機 10 MHz の 41%）。

## 作ったもの

```
firmware/esp32s3/          ESP32-S3 用ファームウェア（esp-hal 1.2、no_std）
  partitions.csv           パーティション表（16MB フラッシュ用）
  cargo-config.toml        ビルドの設定（.cargo/config.toml へコピーして使う）
  patches/xtensa-lx-rt/    xtensa-lx-rt 0.23.0 のローカルパッチ（Reset の global_asm! 統合）
  src/main.rs              起動・メインループ
  src/display.rs           ILI9341 の制御
  src/storage.rs           フラッシュのパーティションと FAT16
crates/flashfs/            読み出し専用の小さな FAT16 リーダー（no_std）
crates/x68k-frontend/      機械に依存しない表示縮小・キー入力・ディスク（no_std、PC でテスト済み）
tools/make_flashfs.py      ROM とディスクイメージを入れた FAT16 イメージを作る
```

| 項目 | 内容 |
|---|---|
| フレームワーク | esp-hal 1.2（ベアメタル、no_std）。esp-idf-hal は、この作業環境から ESP-IDF の配布元に接続できずビルドを確かめられないため見送った |
| 画面 | ILI9341、SPI2 を 20MHz（1 回目は 40MHz）、DMA 使用。電源・駆動タイミング等の標準初期化コマンドを実装。SCK=41、MOSI=42、DC=2、RESET=1、CS=3（配線は変更なし） |
| 表示方法 | 最初は 768×512 の左下を 1:1 で切り出し（`A>` が出る場所）。Ctrl+] v で全体の縮小表示に切り替え |
| 画面の更新 | 200ms ごと（エミュレーションと同じコアで実行。段階 3 で別コアへ移す予定） |
| キー入力 | ネイティブ USB 端子の USB-Serial-JTAG（PC からは CDC のシリアルポートに見える）。端末で打った文字が X68000 のキーになる |
| ROM・ディスク | フラッシュの `x68k` パーティション（約 12.9MB）に FAT16 で置く。IPLROM.DAT（必須）、CGROM.DAT、*.XDF / *.DIM（名前順に FD0、FD1） |
| ディスクへの書き込み | PSRAM に保持するだけ（電源を切ると消える）。フラッシュへの保存は段階 4 の USB メモリと一緒に作る |
| メモリ | 8MB の PSRAM（オクタル、40MHz、`flash_frequency = FlashFreq40m` を明示）にメイン 2MB・VRAM 1MB・CGROM 768KB・IPL 128KB。合計約 3.9MB。内部 RAM の reclaimed ヒープは 65,536 バイト |
| ログ | `esp-println` の `jtag-serial` でネイティブ USB 側（USB-Serial-JTAG）へ出力。起動時に前回のリセット理由（`reset_reason`）を記録し、起動時の記録は RAM にも残して端末から最初のキーが届いたときと Ctrl+] s で出す |
| 起動の進み具合 | 液晶を青にしたあと、準備が 1 つ進むごとに左上に緑の四角（7 つ）。失敗した段階は赤（IPL-ROM がないときはマゼンタ）の四角 |
| パニック | 理由と起動時の記録を 5 秒ごとに出し続ける（端末をあとから開いても読める） |

USB は計画では TinyUSB の複合デバイス（UAC・CDC・MSC）です。段階 2 ではキー入力だけなので、チップ内蔵の USB-Serial-JTAG を使いました。段階 4 で TinyUSB へ切り替えます（esp-hal から TinyUSB を使う方法は段階 4 で決めます）。

## パーティション表（書き込む前に確認をお願いします）

| 名前 | 種類 | 開始 | 大きさ | 用途 |
|---|---|---|---|---|
| nvs | data/nvs | 0x9000 | 24KB | （予備） |
| phy_init | data/phy | 0xF000 | 4KB | （予備） |
| factory | app | 0x10000 | 3MB | ファームウェア（今は約 270KB） |
| x68k | data/fat | 0x310000 | 12.9MB（0xCF0000） | ROM とディスクイメージ（FAT16） |

**手順 6 の `espflash flash` は、ブートローダー（0x0〜）とパーティション表（0x8000）を書き換えます。** 基板に今入っているプログラムは消えます。手順 7 の `write-bin` は `x68k` パーティション（0x310000 以降）だけを書きます。

## かんたんな方法（ブラウザだけで書き込む）

ターミナルや道具の導入をせずに試すには、[easy_guide.md](easy_guide.md) の手順を使ってください。Chrome から Espressif 公式の書き込みページ（esptool-js）で、1 つのファイル `firmware/esp32s3/x68k_all.bin` を 0x0 に書きます。キー入力も Chrome のシリアル端末ページで行うので、USB ケーブルはネイティブ USB 側の 1 本で足ります。

`x68k_all.bin`（5,451,776 バイト、段階 2 達成版は md5 `78dab699471d0c9b8b956d539fdd12ea`）の中身:

| 場所 | 中身 |
|---|---|
| 0x0 | ブートローダー（`bootloader.bin`、md5 `0e9512a36dd5f1f19909cb535ca834fa`。ESP-IDF v5.5.2 で `CONFIG_BOOTLOADER_FLASH_XMC_SUPPORT=n`・`CONFIG_ESP_CONSOLE_USB_SERIAL_JTAG=y` としてビルド） |
| 0x8000 | パーティション表（上の表、md5 `54a0da72961599a288527ebd24d2bafd`） |
| 0x10000 | ファームウェア（`x68k_app.bin`、277,872 バイト、md5 `c8096b3886d2d8f73f1769669d74255d`） |
| 0x310000 | FAT16 イメージ（IPLROM.DAT、CGROM.DAT、HUMAN302.XDF、2,240,512 バイト） |

IPL-ROM と Human68k が入っているため、リポジトリには含めません（`.gitignore` の `*.bin`）。作り方:

```sh
cd esp32-x68k
python3 tools/make_flashfs.py -o x68k_fs.img roms/IPLROM.DAT roms/CGROM.DAT roms/HUMAN302.XDF
python3 tools/make_all_image.py \
    --bootloader firmware/esp32s3/bootloader.bin \
    --partition-table firmware/esp32s3/partitions.csv \
    firmware/esp32s3/x68k_app.bin x68k_fs.img -o firmware/esp32s3/x68k_all.bin
```

### ブートローダー（`bootloader.bin`）について

`bootloader.bin` はリポジトリに入っていません（`.gitignore` の `*.bin`）。実機で確認したのは、ESP-IDF v5.5.2 で次の設定にしてビルドした 2 段目ブートローダー（md5 `0e9512a36dd5f1f19909cb535ca834fa`）です。確認に使った基板のフラッシュ ID は `0x464018`（XMC）でした。

```text
CONFIG_IDF_TARGET="esp32s3"
CONFIG_ESPTOOLPY_FLASHMODE_DIO=y
CONFIG_ESPTOOLPY_FLASHFREQ_40M=y
CONFIG_ESPTOOLPY_FLASHSIZE_16MB=y
# CONFIG_BOOTLOADER_FLASH_XMC_SUPPORT is not set
CONFIG_ESP_CONSOLE_USB_SERIAL_JTAG=y
```

作り方の例（ESP-IDF v5.5 を入れた端末で。上の 6 行を `sdkconfig.defaults` に書いておく）:

```sh
cp -r $IDF_PATH/examples/get-started/hello_world bl && cd bl
cp /path/to/sdkconfig.defaults .
idf.py set-target esp32s3
idf.py bootloader        # build/bootloader/bootloader.bin ができる
```

未確認の点:

- この手順で作り直したものが、上の md5 と同じになるかは確かめていません（ESP-IDF の版や、ビルドの日時の埋め込みで変わる可能性があります）。
- `espflash flash` に同梱のブートローダーで ver 0.1.0 が動くかは確かめていません。段階 2 で白い画面になった主な原因は `xtensa-lx-rt` の不具合（下の「特定した原因と修正内容」）で、ブートローダーの差し替えは原因を切り分ける途中で行ったものです。

`espflash save-image --merge --skip-padding` でまとめたファームウェアを渡す従来の呼び方（`python3 tools/make_all_image.py firmware_merged.bin x68k_fs.img -o x68k_all.bin`）も引き続き使えます。

ブートローダーのログ（UART0）は、この方法では見えません。ファームウェアのログ（速度の `bench: ...` の行を含む）と Ctrl+] の出力は、ネイティブ USB 側のシリアル端末に出ます。

2 回目からは、ファームウェアだけの `x68k_app.bin`（`x68k_all.bin` の 0x10000 からの部分と同じバイト列。`espflash save-image --chip esp32s3 --flash-size 16mb target/xtensa-esp32s3-none-elf/release/x68k-esp32s3 x68k_app.bin` で作る）を 0x10000 に書けば足ります。ブートローダーとパーティション表、`x68k` パーティションには触れません。

## 書き込みと確認の手順（Mac、ターミナルを使う方法）

### 1. 道具を入れる（初回だけ）

```sh
# Rust（入っていなければ）
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# ESP32-S3 用の Rust（Xtensa）と、書き込みツール
cargo install espup --locked
espup install --targets esp32s3
cargo install espflash --locked
```

`espup install` の最後に表示される `~/export-esp.sh` を、ビルドするターミナルで毎回読み込みます。

```sh
. ~/export-esp.sh
```

### 2. ファームウェアをビルドする

```sh
cd esp32-x68k/firmware/esp32s3
cargo build --release
```

ビルドの設定（ターゲット、標準ライブラリのビルド、ログの水準）は `.cargo/config.toml` にあります。`cargo-config.toml` は同じ内容の控えで、コピーする必要はありません。

ビルド済みのファームウェアはリポジトリに含めていません。

### 3. CGROM の代わりを作る（文字を出すのに必要）

東雲フォントは、16 ドットの漢字と英数字の、自由に使ってよいフォントです（ライセンスは実質パブリックドメイン。変換・再配布も自由）。取得先は次のどちらかです。

- 元の配布元（efont プロジェクト）: http://openlab.ring.gr.jp/efont/shinonome/ の `shinonome-0.9.11p1.tar.bz2`
- Ubuntu のパッケージの元ファイル（同じ版。こちらで取得と変換を確認）:
  http://archive.ubuntu.com/ubuntu/pool/universe/x/xfonts-shinonome/xfonts-shinonome_0.9.11.orig.tar.gz

展開すると `bdf/shnmk16.bdf`（漢字）と `bdf/shnm8x16r.bdf`（英数字）があります。Ubuntu の方を使う例:

```sh
cd esp32-x68k
curl -LO http://archive.ubuntu.com/ubuntu/pool/universe/x/xfonts-shinonome/xfonts-shinonome_0.9.11.orig.tar.gz
tar xzf xfonts-shinonome_0.9.11.orig.tar.gz
python3 tools/make_cgrom.py --kanji16 xfonts-shinonome-0.9.11/bdf/shnmk16.bdf \
    --ank16 xfonts-shinonome-0.9.11/bdf/shnm8x16r.bdf -o roms/CGROM.DAT
```

この手順で作った `CGROM.DAT` の md5 は `809c4a25a675cbe1cbc05e7f08d8fd3b` でした（Ubuntu の元ファイルから作った場合）。

### 4. フラッシュに入れる FAT16 イメージを作る

```sh
python3 tools/make_flashfs.py -o x68k_fs.img roms/IPLROM.DAT roms/CGROM.DAT roms/HUMAN302.XDF
```

### 5. 基板の UART 側の USB 端子を Mac につなぐ

ポート名を調べます（例: `/dev/cu.usbserial-110` や `/dev/cu.wchusbserial...`）。

```sh
ls /dev/cu.*
```

### 6. ファームウェアとパーティション表を書き込む（**ブートローダーとパーティション表を書き換えます**）

```sh
cd esp32-x68k/firmware/esp32s3
espflash flash --chip esp32s3 --flash-size 16mb --partition-table partitions.csv \
    --port /dev/cu.usbserial-XXXX target/xtensa-esp32s3-none-elf/release/x68k-esp32s3
```

確認に使ったブートローダー（上の「ブートローダーについて」）を使う場合は、`--bootloader bootloader.bin` を付けます。

### 7. FAT16 イメージを書き込む

```sh
cd esp32-x68k
espflash write-bin --chip esp32s3 --port /dev/cu.usbserial-XXXX 0x310000 x68k_fs.img
```

### 8. ログを見る

2 回目の版から、ログはネイティブ USB 側（手順 9 の端末）に出ます。ネイティブ USB 側がパソコンにつながっていないときだけ UART0 に出ます（`espflash monitor --chip esp32s3 --port /dev/cu.usbserial-XXXX` で見る）。ブートローダーのログは UART0 だけです。

起動すると、液晶がいったん青になり、左上に緑の四角が 7 つ並んでから X68000 の画面に変わります。ログには次のような行が出ます。

- `PSRAM: 8388608 bytes at ..., test 0 bad words in ... ms`
- `x68k partition: IPLROM.DAT 131072 bytes` など（フラッシュから読めたファイル）
- `FD0: HUMAN302.XDF`
- 1500 フレーム目に `bench: ...`（速度。10000 kHz が実機と同じ。最後にテキスト画面の最後の行）。Ctrl+] r でリセットすると、そこから数え直してもう一度出る

途中で失敗したときは、その段階に赤（IPL-ROM がないときはマゼンタ）の四角が出て、理由が 5 秒ごとに端末に出ます。

### 9. キーを打つ

基板の USB 側（ネイティブ USB）の端子も Mac につなぎ、もう一つのターミナルで開きます。

```sh
ls /dev/cu.usbmodem*
screen /dev/cu.usbmodemXXXX 115200
```

最初にキーを打つと、起動時の記録が出ます。`dir` と Enter を打つと、ディレクトリ一覧が出るはずです。Ctrl+] に続けて次のキーで操作できます。

| キー | 動作 |
|---|---|
| v | 1:1 の切り出しと、全体の縮小表示を切り替える |
| h / j / k / l | 切り出す位置を左 / 下 / 上 / 右へ動かす |
| t | テキスト画面の内容をこのターミナルに出す |
| s | 起動時の記録と、速度などを出す |
| p | 実機と同じ 10MHz 上限と全速力（MAX）を切り替える |
| o | 画面を 180 度回す（上下が逆のとき） |
| r | X68000 をリセットする（速さの測定も最初からやり直す） |

`screen` を終えるには Ctrl+A を押してから k、y です。

### 10. 確かめること

- 画面に `A>` が出たか（写真があれば）
- ログの起動時の記録と `bench: ...` の行
- 電源を入れてから `A>` が出るまでのおおよその時間
- 文字化け・色の異常・画面の上下左右の向き

## 実機での結果

### 1 回目（2026-12-21、x68k_all.bin md5 cbe33d01b4ba461462538441f598ad99）

確認できた事実:

- esptool-js（Chrome）で `x68k_all.bin` を 0x0 に書き込めた。書き込み後の照合で、ファイルとフラッシュの md5 が一致した（`Hash of data verified.`）。ケーブルはネイティブ USB 側の 1 本。
- **液晶は白いままだった**（青にならなかった）。

この時点のファームウェアでは、ログが UART0 にしか出ず、ケーブル 1 本では何も読めなかった。どこで止まったかは分からない。

考えられる原因（推測。確かめていない）:

1. PSRAM を 80MHz にしていた。esp-hal 1.2.3 のオクタル PSRAM の初期化は、80MHz で必要になるタイミング調整（ESP-IDF の `spi_timing_psram_tuning`）を行わない（esp-hal のソースに "this is unsupported for now" とある。これは確認済み）。調整なしで読み書きが狂い、液晶の初期化より前（PSRAM の初期化の直後、ヒープの統計を取るところ）で止まった可能性がある。1 回目の版は、液晶の初期化が PSRAM の初期化より後だった。
2. 書き込み後のリセットで、基板が書き込み待ちの状態のままだった（ケーブルを抜き挿ししていなければ）。
3. 液晶に命令が届いていない（SPI 40MHz がジャンパー線には速すぎる、など）。

### 2 回目（診断版、x68k_app.bin md5 33c299e18c81a364099d13ed0e6900b6）

- 液晶は白いまま、Chrome のシリアル端末は接続直後に `The device has been lost` で切断された。
- PSRAM も DMA も使わない最小の Rust 診断版でも同じく即切断したため、まずフラッシュ ID `0x464018`（XMC-D）向けに ESP-IDF v5.5.2 でビルドしたブートローダー（`CONFIG_BOOTLOADER_FLASH_XMC_SUPPORT=n`、`CONFIG_ESP_CONSOLE_USB_SERIAL_JTAG=y`、`bootloader.bin` md5 `0e9512a36dd5f1f19909cb535ca834fa`）を 0x0 に書き込んだ。
- さらに純 C（ESP-IDF v5.5）の最小診断アプリを書き込んだところ、**液晶が青になり `spi_errors=0`・USB-Serial-JTAG 安定** を確認。これで基板・配線・液晶・ブートローダーの正常が確定し、原因を Rust / `esp-hal` 側に絞り込めた。

### 特定した原因と修正内容

QEMU（`qemu-system-xtensa -M esp32s3`）と逆アセンブル（`xtensa-esp32s3-elf-objdump`）およびコード確認で、以下の問題が見つかったためすべて修正した。

1. **主原因：`xtensa-lx-rt 0.23.0` の `Reset` 分割 `global_asm!` の並び替え**
   - `Reset` が 3 つの `global_asm!` に分かれていたため、`rustc 1.100.0` が `wsr.vecbase` / `callx4 main` の末尾を `Reset` の先頭より前に配置していた。`memw` 実行後にゼロパディングを抜けて `__default_naked_exception` へ落ち、`VECBASE` が ROM（`0x40000000`）のまま例外→再起動ループになっていた（`main()` に入る前に落ちていた）。
   - **修正**：`firmware/esp32s3/patches/xtensa-lx-rt/` で `Reset` を単一の `cfg_global_asm!` ブロックに統合し、`Cargo.toml` の `[patch.crates-io]` で差し替えた。
2. **フラッシュ ID `0x464018`（XMC-D）対応のブートローダー**
   - `CONFIG_BOOTLOADER_FLASH_XMC_SUPPORT=n`・`CONFIG_ESP_CONSOLE_USB_SERIAL_JTAG=y` で ESP-IDF v5.5.2 の 2 段目ブートローダーをビルドして `0x0` に配置した（`bootloader.bin`、md5 `0e9512a36dd5f1f19909cb535ca834fa`）。
3. **`PsramConfig` の `flash_frequency` 未指定**
   - 未指定だと既定の 80MHz が使われ、40MHz DIO 起動のフラッシュ設定と不整合になっていた。
   - **修正**：`flash_frequency: FlashFreq::FlashFreq40m` を明示した。
4. **内部 RAM の reclaimed ヒープの重複（esp-hal #6973）**
   - `size: 73744` は ESP32-S3 の ROM スタック（`0x3FCEB710`）と末尾 8KB が重なる。
   - **修正**：`size: 65536` に縮小した。
5. **`esp-println 0.18.0` の `auto` 機能の不具合**
   - ESP32-S3 で `auto` を使うと `USB_DEVICE_INT_RAW`（`0x60038008`）ではなく EP1 データ FIFO（`0x60038000`）を誤読する。
   - **修正**：`esp-println` の feature を `auto` から `jtag-serial` に変更した。
6. **ILI9341 の初期化不足**
   - 実機で点灯確認できた電源・駆動タイミング等の標準初期化コマンド（`0xCB`、`0xCF`、`0xE8`、`0xEA`、`0xED`、`0xF7`、`0xC0`、`0xC1`、`0xC5`、`0xC7`、`0xB1`、`0xB6`）を `src/display.rs` に追加した。

### 3 回目（修正版・段階 2 達成、2026-12-21）

- 書き込んだもの：`0x0` に修正済み `bootloader.bin`（md5 `0e9512a36dd5f1f19909cb535ca834fa`）、`0x10000` に修正済み `x68k_app.bin`（277,872 バイト、md5 `c8096b3886d2d8f73f1769669d74255d`）。これらとパーティション表・FAT16 イメージをまとめた `x68k_all.bin`（md5 `78dab699471d0c9b8b956d539fdd12ea`）も再作成した。
- **実機での結果**：
  - 起動後そのまま液晶に **`A>`** が表示された。
  - USB-Serial-JTAG 経由のキーボード入力で **`dir` が動作し、ファイル一覧が表示された**。
  - 起動ログの要点：
    - `reset_reason=Some(CoreUsbUart)`
    - 液晶初期化（SPI 20 MHz）と青画面表示：`639 ms`
    - 8 MB Octal PSRAM（AP gen3、64 Mbit、3V、アドレス `0x3c050000`）：**`test 0 bad words in 763 ms`**
    - 空きヒープ：`8,443,872 bytes free`（セットアップ前）→ **`4,326,888 bytes free`**（セットアップ後）
    - FAT16 読み込み：`IPLROM.DAT`（131,072 B）、`CGROM.DAT`（786,432 B）、`HUMAN302.XDF`（1,261,568 B）→ `FD0: HUMAN302.XDF`
  - **ベンチマーク（フレーム 900〜1500、LCD 20 MHz・1 コア動作）**：
    - `108190210 cycles in 25909 ms => 4175 kHz (41% of 10 MHz), LCD 20 MHz`
    - 末尾テキスト行に Human68k のファンクションキー表示（`C1 CU CA S1 SU VOID NWL INS N&CU EOF`）を確認。

## この環境で確かめたこと

- ファームウェアが Xtensa（`xtensa-esp32s3-none-elf`）向けにビルドできる。アプリの大きさは 277,872 バイト（約 271KB）で、3MB のパーティションの約 9%。
- `espflash` および Python でパーティション表が正しいこと（`x68k` パーティションがフラッシュの末尾 16MB ちょうどで終わること、MD5 が `54a0da72961599a288527ebd24d2bafd` で一致すること）を確認した。
- `tools/make_flashfs.py` が作るイメージを、`fsck.fat` が正常と判定し、`mtools` で取り出したファイルが元と一致した。Rust 側の FAT16 リーダーでも同じイメージを読めた（テスト）。
- キー入力の解釈、画面の縮小・切り出し、ディスクの書き込み保持を PC でテストした（5 件）。PC 版で 320×240 に縮小した画面を画像にして、`A>` が読めることを確かめた。
- 東雲フォントから作った `CGROM.DAT` で PC 版を起動し、起動時の日本語のメッセージ（漢字）が正しく出ることを画像で確かめた。
- 修正版 `x68k-esp32s3.elf` の `Reset` が逆アセンブルで連続配置されていること（`memw` → `wsr.ccompare0..2` → `isync` → `wsr.vecbase` → `callx4 __post_init` → `callx4 main`）と、QEMU（`qemu-system-xtensa -M esp32s3`）で例外なしに `main()` まで進入することを確認した。
- esptool-js のページ（https://espressif.github.io/esptool-js/ ）の表示を確かめた。書き込み先の欄は最初 `0x1000` になっている（ESP32 向けの値）ので、`0x0` または `0x10000` に直す必要がある。このページの Console は表示だけで、キーを送れない。キー入力には Chrome のシリアル端末ページ（https://googlechromelabs.github.io/serial-terminal/ ）を使う。

## 確かめられなかったこと・今後の課題

- QEMU（`qemu-system-xtensa -M esp32s3`）は当初「esp-hal との相性」と推測していたが、実際には **`xtensa-lx-rt 0.23.0` の `Reset` 分割 `global_asm!` バグを正しく再現していた**。修正版は QEMU でも `Reset` を抜けて `main()` → `esp_hal::init()` まで進む（その先は QEMU が `bbpll_cal_done` を模擬しないため停止するが、実機では正常に通過する）。
- 現在の速度は **4,175 kHz（実機 10 MHz の 41%）**。実機 10 MHz への高速化（描画の別コア化、SPI 40MHz 化や PSRAM 80MHz の検討、CPU・メモリ処理の最適化）は段階 3 で行う。
