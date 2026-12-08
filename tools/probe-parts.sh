#!/system/bin/sh
# read-only recon: partition names, backing block device, size in 512B sectors
for f in /dev/block/by-name/*; do
  n=$(basename "$f")
  t=$(readlink -f "$f" 2>/dev/null)
  b=$(basename "$t")
  s=$(cat "/sys/class/block/$b/size" 2>/dev/null)
  case "$s" in
    ''|*[!0-9]*) s=0 ;;
  esac
  echo "$n|$b|$s"
done
