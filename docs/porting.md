# 让另一台手机跑起来

Vela 不认机型名字，只认一份 profile。加一台新机器 = 写一份 profile，
不用改代码。

## 一、profile 长什么样

见 `profiles/mars.profile`（完整分区表在 `fixtures/mars.toml`）。格式是 `key = value`，
`#` 开头是注释，分区用 `[partition 名字]` 分段。解析器在 `crates/vela-host/src/device.rs`，
**写了不认识的键会直接报 `unknown key`**——这是故意的，免得拼错的项被静默忽略。

| 项 | 取值 | 说明 |
|---|---|---|
| `codename` | `mars` | 必填，`ro.product.device` |
| `model` | `Xiaomi Mi 11 Pro` | 给人看的名字 |
| `soc` | `SM8350` | 芯片型号 |
| `firmware` | `V14.0.13.0.TKACNXM` | 系统版本 |
| `ab` | `true` / `false` | 有没有 A/B |
| `virtual_ab` | `true` / `false` | 逻辑分区是否靠 `/data` 里的快照 |
| `slots` | `2` / `1` | 槽位数 |
| `avb` | `true` / `false` | 校验开没开 |
| `fbe` | `true` / `false` | `/data` 是不是文件级加密 |
| `vbmeta_flags` | `0x3` | AVB0 头里的 flags |
| `super_free` | 字节数或 `2G` | super 里还剩多少 |
| `data_free` | 字节数或 `207G` | `/data` 还剩多少 |
| `never_write` | `boot, vbmeta, super` | 只读边界，槽位后缀会自动剥掉 |
| `active_slot` | `0` / `1` | 当前启动槽 |
| `boot_count` / `max_boot_count` | 整数 | 启动计数与上限 |
| `[partition 名字]` | `size` / `logical` / `fs` | 一个分区段，`size` 支持 `M`/`G` |

换了机型，`vela plan -d <profile>` 与 `vela triage -d <profile>` 都能直接读它；
`triage` 那条会逐项说这台机器当前状态，缺什么就写什么。

## 二、加一台机器的步骤

1. 复制 `profiles/mars.profile` 改成自己的代号；
2. 分区大小抄真机读数（`/proc/partitions`、`ls -l /dev/block/by-name`），`super_free` 抄 `lpdump`
   的 extents 余量，`data_free` 抄 `df`；这三项决定了写入预演敢不敢放行；
3. 跑 `vela triage -d <你的 profile>`：分区表、`/data`、加密方式、密钥服务、
   `dm-default-key` 逐项给结论，带原始读数；
4. 在设备上跑 `vela-drm --fsck <分区>` 确认只读检查能过，再谈挂载与写入。

## 三、只有 `fastboot boot` 才算验证

- 默认只发 ramdisk/boot 镜像，先 `fastboot boot` 试；
- 验证顺序固定：出界面 → 只读挂载 `/data` → 列目录 → 才谈写入；
- 写过的分区要能在 `ledger.log` 里查到、能用备份还原回去，才算这一步验完。

## 四、为什么要这一层

机型差异集中在四类：分区与槽位、fstab 路径、加密方式、按键 evdev 编号。
把它们写进 profile 之后，程序里只认"有没有这个能力"，不再出现
`if device == "mars"` 这种分支——加机型只加一个文件，不改代码。
