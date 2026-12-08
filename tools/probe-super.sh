#!/system/bin/sh
# read-only: report logical partitions inside super and how much is used
total=0
for f in /dev/block/mapper/*; do
  [ -e "$f" ] || continue
  n=$(basename "$f")
  s=$(blockdev --getsize64 "$f" 2>/dev/null)
  [ -z "$s" ] && continue
  echo "$n $s"
done
echo "---"
echo "super $(blockdev --getsize64 /dev/block/by-name/super 2>/dev/null)"
echo "userdata $(blockdev --getsize64 /dev/block/by-name/userdata 2>/dev/null)"
echo "metadata $(blockdev --getsize64 /dev/block/by-name/metadata 2>/dev/null)"
