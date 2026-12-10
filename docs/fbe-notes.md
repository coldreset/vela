# /data 为什么解不开，什么时候能解开

这份笔记只讲机制：recovery 侧读 `/data` 到底卡在哪一层、怎么从现象判断卡在哪、什么样的 recovery 才有机会解开。
不记录任何具体刷机过程，也不把"某一次成功"当成通用承诺。

## 1. 三层钥匙，不是一个"密码"

Android 10 以后，`/data` 上有三种叠在一起的保护：

| 层 | 密钥来自 | 用户凭据参与吗 | 作用 |
| --- | --- | --- | --- |
| 全盘加密（FDE） | 单一 master key | 是 | Android 9 及以前；今天基本绝迹 |
| metadata 加密（`dm-default-key`） | `/metadata` 里的 key | **不参与** | 保护"哪个 inode 属于哪个用户"这类元数据 |
| FBE（`fbe.contents` / `fbe.filenames`） | keymaster/weaver 包装的 key | 是 | 每个用户的 DE（设备）与 CE（凭据）两个域 |

所以"输对密码就能看到文件"只在**三层都通了**之后才成立。旧 recovery 经常死在第一层，跟密码无关。

## 2. 典型失败长什么样（现象 → 判据）

开机阶段（还没让用户输密码）就出现：

- 设置 key 目录 `/metadata/vold/metadata_encryption` 后报"无法解密 metadata"；
- 紧接着退化为 FDE 路线，去找全盘 footer；
- 找不到 footer，报"crypto key location 取值异常 / 取不到 footer"；
- 用户输凭据时，日志里**没有任何 keymaster/weaver 调用**，直接回"密码错误"。

后一条是关键判据：**凭据根本没被送到硬件去校验**。此时"密码错误"是假信息，输什么都会失败。

## 3. 根因：keymaster 版本与包装方式

- 新机型的 keymaster 是 4.1（服务名形如 `android.hardware.keymaster@4.1-service-*`），凭据校验经由它和 weaver 完成；
- recovery 需要自己在 vendor manifest 里找到 `android.hardware.keymaster` 条目、读出 `@4.1::IKeymasterDevice/default`，才会走 4.x 的校验路径；
- 老一点的 recovery 只认 3.0/4.0，找不到就直接判定"不支持 FBE credential"；
- 另一处常见不匹配是文件名字段的包装方式：新机是 `wrappedkey_v0` + `inlinecrypt_optimized`，老代码按 `aes-256-cts:v1` 解析，必然失败。

这两处都不是"加密更强了"，而是**接口换代了**：老代码没有实现新接口。

### 3.5 密钥还绑在系统版本上（真机上量到的）

`begin()` 的参数里有 `OS_VERSION` 与 `OS_PATCHLEVEL`，它由 HAL 从 `ro.build.version.release`
与 `ro.build.version.security_patch` 读出来送进 TA。**blob 里记的版本与当前环境不一致时，
`begin()` 必回 `KEY_REQUIRES_UPGRADE`（-62）**，与你有没有输密码无关——同一份 `/metadata` 密钥，
在 Android 里能解，在 recovery 里报 -62，就是这个原因（recovery 的 ramdisk 自带一套
`ro.build.version.*`，值往往是构建它的那套系统，而不是这台手机的）。

量下来的判据：把 ramdisk 里那两行改成设备真值后，`begin` 直接回 0，`finish` 拿到 238 字节的卷密钥，
`exportKey` 给出 68 字节材料；`upgradeKey` 对任何 `(OS_VERSION, OS_PATCHLEVEL)` 组合都回 -33，
所以"升级 blob"这条路在这台 TA 上走不通。细节与时间线见
[`notes/fbe-data-key.md`](notes/fbe-data-key.md)。

## 4. 成功的判据（对日志逐条对）

如果 recovery 支持这一代，开机阶段应当看到：

1. 识别出 keymaster 4.x；
2. `metadata` 解密成功，并给出新的块设备（形如 `/dev/block/dm-6`）；
3. `/data` 被真正挂载（`mount` 里能看到该 dm 设备）；
4. 用户输入凭据后，用户 0 的 CE 被解开，`/data/media/0`（或 `/data/media/<id>`）里的文件名恢复正常。

## 5. 用现象定位卡在哪一层

| 现象 | 结论 |
| --- | --- |
| `/data` 根本没挂上 | metadata 层没通，凭据再对也没用 |
| `/data` 挂上了，`/data/system` 能读，但 `/data/media/0` 是乱码文件名 | metadata 通了，CE 没通（还缺用户凭据，或凭据校验失败） |
| `/data/media/0` 文件名正常 | 三层都通了，可以拷数据 |

这张表比任何日志都直观，排查时先看它。

## 5.5 没设锁屏密码时：CE 用默认凭据，自动解开

如果设备上根本没有锁屏凭据（数字/字母/图案都没设），FBE 的 CE 域用的是 `default_password` 这个默认凭据，开机时自动解开。真机实测（2026-12-10，mars）：

- 开机进 recovery 后 `twrp.user.0.decrypt` 直接是 `1`，不需要任何输入；
- `/data/media/0` 里的文件名从一开始就正常（`Alarms` / `DCIM` / `Download` …），不是乱码；
- 再手动跑一次 `twrp decrypt default_password` 也只是立即返回，没有校验动作。

也就是说：**"能不能解"只取决于 recovery 认不认这一代 keymanager/metadata，跟有没有密码无关**。有密码时要密码，没密码时用默认凭据；反而是"没密码"更容易被读——这就是为什么想保住数据安全，锁屏凭据不能省。

> 注意：判断"有没有凭据"不能只看 `locksettings get-disabled`（MIUI 上关掉密码后它仍返回 `false`）。可靠的做法是看开机后 `/sdcard` 是否免解锁可读，或进 recovery 看 `twrp.user.0.decrypt`。

## 6. 拿数据的姿势

- **临时启动**：`fastboot boot <recovery.img>` 只把镜像送进内存，不写任何分区，重启即回原系统。这是唯一推荐的方式；
- 解开之后用 `adb pull` 按目录取：`/data/media/<id>`（照片、下载）、`/data/data`（应用数据）、`/data/app`（安装包原件）；
- A/B 机型不要用 `fastboot flash boot <第三方 recovery>`：那里装的是内核 + ramdisk，写坏了要拿原厂 `boot` 备份救回来，风险远大于收益。

## 7. 边界与免责

- 同一机型、不同 ROM 状态（降级、跨版本升级、BL 解锁方式不同）会改变 keymaster/weaver 的实现与行为，**一次成功不代表下次也行**；
- 不同机型的 recovery 是分别构建的，同一个思路需要对应机型的构建；
- 解密失败时请先按第 5 节定位层次，再判断是不是"不支持"，不要被"密码错误"误导；
- 这套流程主体是"读出来"：单分区写回（先备份原块、写完校验、失败回滚）在真机上验过；
  整包 OTA 的写回涉及 AVB/verity 与 metadata 一致性，另说。
