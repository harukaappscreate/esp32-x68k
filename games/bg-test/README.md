# BG TEST

X68000 の BG（タイル背景）が正しく表示されるかを確かめるためのディスクです。フロッピーから直接起動し、必要なのは IPL-ROM（`IPLROM.DAT`）だけです。プログラムも絵もこのプロジェクトで作ったもので、MIT ライセンスです（Copyright (c) 2026 haruka_apps）。

5 つの画面を約 8 秒ずつ、繰り返し表示します。ジョイスティックの A ボタン、スペース、リターンで先へ進みます。

| 画面 | 確かめること | 正しい見え方 |
|---|---|---|
| 1 | 8×8 のタイル、反転、BG0 と BG1 の重なり、スプライトとの前後 | `F` の字が N（そのまま）・H（左右）・V（上下）・HV の向き。玉は `1` が縞と格子の後ろ、`2` が縞の前で格子の後ろ、`3` がいちばん前 |
| 2 | スクロール | 2 枚が別々の向きに、つぎ目なく動く。玉は動かない |
| 3 | 512×512 の画面での 16×16 のタイル | BG は 1 枚だけ。後半は横に動く |
| 4 | 画面の途中でのスクロールの切り替え | 上と下の紺色の帯は動かず、あいだの 3 段が別々の速さで動く |
| 5 | 文字・BG・グラフィックの前後 | 前半は BG がグラフィックの前、後半は後ろ。文字はいつもいちばん前 |

画面 1 の下のほうでは、番号の小さい玉がレンガの後ろにいて、番号の大きい四角がその玉に隠れます。玉はレンガの後ろなのに、四角の前にいるように見えますが、これで正しい表示です（スプライトどうしは番号だけで前後が決まり、そのあとで BG との前後が決まるため）。

## 動かし方

- PC（esp32-x68k）: `cargo run --release -p x68k-pc -- --rom roms/IPLROM.DAT --fd0 games/bg-test/BGTEST.XDF --frames 400 --png out.png`
- ブラウザ: [WebX68k](https://uraraworks.github.io/WebX68k/) のドライブ 0 に `BGTEST.XDF` を入れて起動します。
- ESP32-S3: フラッシュの `x68k` 領域（0x310000）に、このディスクを入れたイメージを書きます。元の内容は消えるので、戻すときは元のイメージを同じ場所に書き直します。

  ```sh
  python3 tools/make_flashfs.py -o games/bg-test/bgtest_fs.img \
      roms/IPLROM.DAT roms/CGROM.DAT games/bg-test/BGTEST.XDF
  ```

## ビルド

m68k 用の gcc と binutils、Python 3 が要ります。起動部分・ディスク作成・文字の形は `../penguin-strike` のものを使います。

```sh
sudo apt install gcc-m68k-linux-gnu binutils-m68k-linux-gnu python3
cd games/bg-test
make            # build/BGTEST.XDF ができる
```

`BGTEST.XDF`（1,261,568 バイト、md5 `c16911755d27060a26523fe545f4832e`）は、このソースから作ったものです。
