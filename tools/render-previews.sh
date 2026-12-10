#!/usr/bin/env bash
# 用真机的帧缓冲重画 assets/preview/*.png。
#
# 前提：手机已经 root（脚本走 `adb shell su -c`），装有 platform-tools，
# `crates/vela-drm` 已经交叉编译好（musl release）。
#
# 用法：
#   tools/render-previews.sh                 # 用默认路径的二进制和中文字体
#   tools/render-previews.sh -s SERIAL     # 多台设备时指定序列号
#   VELA_BIN=/tmp/vela-drm tools/render-previews.sh
#
# 它做的事：推二进制与四个字体到 /data/local/tmp → 逐页画进帧缓冲再读回成 PNG
# → 拉回 .adb-tmp/prev → 把 11 张页面图覆盖进 assets/preview。
# 浮层图（面板）留在 .adb-tmp/prev/prev/panel_*.png，不入库。
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
bin=${VELA_BIN:-$root/target/aarch64-unknown-linux-musl/release/vela-drm}
fonts=${VELA_FONTS:-}
if [ -z "$fonts" ]; then
  # 字体不入库（MiSans 许可不允许改编子集），常见位置是仓库里的 assets/fonts
  # 或同级的 vela/assets/fonts
  for d in "$root/assets/fonts" "$root/../vela/assets/fonts"; do
    [ -f "$d/MiSans-Regular.ttf" ] && { fonts=$d; break; }
  done
fi
serial=${ANDROID_SERIAL:-}

while getopts "s:f:b:" opt; do
  case $opt in
    s) serial=$OPTARG ;;
    f) fonts=$OPTARG ;;
    b) bin=$OPTARG ;;
    *) echo "用法: $0 [-s 序列号] [-f 字体目录] [-b vela-drm 路径]" >&2; exit 2 ;;
  esac
done

[ -f "$bin" ] || {
  echo "找不到 $bin" >&2
  echo "先编：cargo build -p vela-drm --release --locked --target aarch64-unknown-linux-musl" >&2
  exit 2
}

for f in MiSans-Regular MiSans-Medium MiSans-Semibold JetBrainsMono-Regular; do
  [ -f "$fonts/$f.ttf" ] || { echo "缺字体：$fonts/$f.ttf" >&2; exit 2; }
done

adb=${ADB:-adb}
if [ -n "$serial" ]; then
  adb="$adb -s $serial"
fi

# adb 是宿主程序：给它 Windows 风的路径，别给 /mnt/d/…
winpath() { command -v cygpath >/dev/null 2>&1 && cygpath -m "$1" || sed 's#^/mnt/\([a-z]\)/#\1:/#' <<<"$1"; }

pages="home install plan progress transfer boot storage tools triage timeline settings"
panels="usb storage fbe power"

echo "→ 推二进制与字体"
$adb push "$(winpath "$bin")" /data/local/tmp/vela-drm-prev >/dev/null
$adb shell 'su -c "chmod 755 /data/local/tmp/vela-drm-prev; mkdir -p /data/local/tmp/fonts"'
for f in MiSans-Regular MiSans-Medium MiSans-Semibold JetBrainsMono-Regular; do
  $adb push "$(winpath "$fonts/$f.ttf")" "/data/local/tmp/fonts/$f.ttf" >/dev/null
done

echo "→ 画 11 页"
$adb shell 'su -c "rm -rf /data/local/tmp/prev; mkdir -p /data/local/tmp/prev"'
for p in $pages; do
  $adb shell "su -c 'VELA_FONTS_DIR=/data/local/tmp/fonts /data/local/tmp/vela-drm-prev --frame /data/local/tmp/prev/$p.png --page $p 2>&1 | tail -1'"
done

echo "→ 画四个面板（不进仓库，留着看）"
for s in $panels; do
  $adb shell "su -c 'VELA_FONTS_DIR=/data/local/tmp/fonts /data/local/tmp/vela-drm-prev --frame /data/local/tmp/prev/panel_$s.png --show $s 2>&1 | tail -1'"
done

tmp=$root/.adb-tmp/prev
rm -rf "$tmp"
mkdir -p "$tmp"
$adb pull /data/local/tmp/prev/ "$(winpath "$tmp")"/ >/dev/null

echo "→ 覆盖 assets/preview"
for p in $pages; do
  cp "$tmp/prev/$p.png" "$root/assets/preview/$p.png"
  printf '  %-10s %8d 字节\n' "$p" "$(stat -c%s "$root/assets/preview/$p.png")"
done
echo "面板图：$tmp/prev/panel_*.png"
echo
echo "接下来：如果页面内容变了，README 的验证状态与 docs/app.js 也要跟着改；"
echo "提交前跑 node --check docs/app.js。"
