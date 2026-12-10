# 让另一台手机跑起来

Vela 不认机型名字，只认一份 profile。加一台新机器 = 写一份 profile，
不用改代码。

## 一、profile 长什么样

见 `profiles/mars.profile`。格式是 `key = value`，`#` 开头是注释，
列表用逗号分隔。可写的项：

| 项 | 取值 | 说明 |
|---|---|---|
| `device` | `mars` | `ro.product.device`，用于核对 |
| `model` | `Xiaomi 11 Pro` | 给人看的名字 |
| `slots` | `a/b` 或 `single` | 有没有双槽 |
| `super` | `yes` / `no` | 逻辑分区是否在 super 里 |
| `fstab` | 逗号分隔路径 | 候选项，按可能性排序 |
| `metadata_encryption` | `aes-256-xts:wrappedkey_v0` 或空 | 与机型 fstab 一致 |
| `file_encryption` | `aes-256-xts:aes-256-cts:v2` 或空 | 同上 |
| `key_service` | `keymaster` / `keymint` / `none` | 谁持有解 `/data` 的钥匙 |
| `never_write` | 逗号分隔分区 | 只读边界，写入前必须校验 |
| `support` | `read` / `write` / `unverified` | 这台机器验证到哪一步 |

## 二、加一台机器的步骤

1. 复制 `profiles/mars.profile` 改成自己的代号；
2. 从手机里取出 fstab（`/vendor/etc/fstab.*`）对照填 `metadata_encryption` /
   `file_encryption`；不确定就留空；
3. 在手机上跑 `vela doctor --profile <你的 profile>`，它会逐项告诉你能不能做、
   缺什么：
   - 分区表、`userdata`、`/data` 设备
   - 加密方式与密钥材料
   - 密钥服务（Keymaster / KeyMint）
   - `dm-default-key` 内核支持
4. 七项全 `ok` 才谈挂载；有任何一项 `--`，先把原因写进 issue，不要刷机。

## 三、只有 `fastboot boot` 才算验证

- 默认只发 ramdisk/boot 镜像，先 `fastboot boot` 试；
- 验证顺序固定：出界面 → 只读挂载 `/data` → 列目录 → 才谈写入；
- `support` 只在真机走完对应步骤后升级，没走过就是 `unverified`。

## 四、为什么要这一层

机型差异集中在四类：分区与槽位、fstab 路径、加密方式、按键 evdev 编号。
把它们写进 profile 之后，程序里只认"有没有这个能力"，不再出现
`if device == "mars"` 这种分支——这也是 issue 模板里会要求贴
`vela doctor` 输出的原因。
