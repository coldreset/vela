# 在 Vela 里解开 metadata 加密的 /data

这份记录只讲**验证过的**那条链：从 `/metadata` 里的五个文件，到内核 `/dev/block/mapper` 上出现一个能读的 f2fs。
结论来自真机（mars，Android 13，keymaster 4.1 HIDL，内核 5.4.233-qgki）。日期 2026-12-10。

## 1. 密钥目录长什么样

`/metadata/vold/metadata_encryption/key/`：

| 文件 | 本机大小 | 作用 |
| --- | --- | --- |
| `version` | 1 | 必须是 `1` |
| `secdiscardable` | 16384 | 随机种子，算 appId 用 |
| `stretching` | 10 | `nopassword`（无锁屏）或 `none` |
| `keymaster_key_blob` | 224 | 包装密钥的 blob（`pKMblob` 容器） |
| `encrypted_key` | 266 | `nonce(12) ‖ 密文 ‖ tag(16)`，明文 238 字节 |

同级还有 `key_back/`（备份，内容相同）与 `dsu/`（DSU 那套，blob 版本更老，本机会回 `KEY_REQUIRES_UPGRADE`）。

## 2. appId 怎么算

```
appId = SHA512( "Android secdiscardable SHA512" 补 NUL 到 128 字节 ‖ secdiscardable 的 16 KiB )
```

`stretching = nopassword` 时不再追加任何东西；`none` 才会把 secret 原文接在后面。
（无锁屏机型不需要用户凭据就能算出这一步。）

## 3. 三步调用 keymaster 4.1（走 `begin`/`update`/`finish`）

```
begin (16): purpose=DECRYPT, keyBlob = keymaster_key_blob,
            inParams = BLOCK_MODE=GCM + PADDING=NONE + MAC_LENGTH=128(appId) + APPLICATION_ID=appId + NONCE
update (17): 一次性送 ct ‖ tag
finish (18): 送空输入 → 得到 238 字节明文
```

明文开头是 `pKMblob\0…`，即 vold 存进去的**存储密钥 blob**，不是裸密钥。

```
exportKey (10): KeyFormat=RAW, keyBlob = 那 238 字节, clientId 空, appData 空
                → 68 字节 wrapped key 材料
```

这 68 字节每次运行都不一样（TEE 现场派生），**必须现算现用，不能截断**：截成 64 字节内核的密钥槽装不进去
（`crypto_qti_keyslot_program: program key failed with error -22`）。

## 4. dm-default-key 怎么建

```
create  vela_data
load    <start> <len> default-key <68 字节 hex>
        wrappedkey_v0 sector_size:<逻辑块大小> iv_large_sectors
resume
```

三条 feature 缺一不可：

| 写法 | 偏移 1024 读到的 4 字节 |
| --- | --- |
| `wrappedkey_v0` | `2b9d59d6`（乱码） |
| `wrappedkey_v0 iv_large_sectors` | `2b9d59d6` |
| **`wrappedkey_v0 sector_size:4096 iv_large_sectors`** | **`1020f5f2`（f2fs）** |

`sector_size` 取 `/sys/class/block/<base>/queue/logical_block_size`，本机是 4096。按 512 字节数据单元算出来的 DUN 是错的，
解密出来就是噪声。`set_dun` 这个 feature 本机内核没有，带上直接 `EINVAL`。

## 5. 读之前要知道的两件事

- **必须整块 4 KiB 读**。inline crypto 按 4 KiB 单位解密，只读 4 字节内核回 `EIO`。
- 魔数在偏移 **1024**：`10 20 f5 f2`。读到它就说明密钥与参数全对。

然后 `mount -t f2fs -o ro,norecovery /dev/block/mapper/vela_data /mnt/vela-data` 即可列出真实目录
（本机顶层 60 项：`app`/`dalvik-cache`/`misc`/`system`/`vendor_ce`…）。

## 6. 排除掉的路

- **`unwrapKey` 不存在**：keymaster HIDL 4.0/4.1 的 `IKeymasterDevice` 里没有这个方法，`convertStorageKeyToEphemeral`
  也没有（那是 KeyMint AIDL 的）。真正能用的是 `begin`/`update`/`finish` 与 `exportKey`。
- **不要套 AIDL 的 KeyParameter 编码**：KeyMint 的 `KeyParameter` 带 `present`/`size` 前缀，HIDL 的是裸结构，
  元素固定 32 字节（`tag@0`、`f@8`、`blob.ptr@16`、`blob.size(u32)@24`）。
- **`begin` 里不要带 `PURPOSE`**：带上回 `-38 INVALID_ARGUMENT`；`PURPOSE` 由 `begin` 的第一个实参给。
- **参数集缺一样就回 `-33 INVALID_KEY_BLOB`**，看着像"blob 不对"，实际是参数不全：`BM+PAD+ML+APP+NONCE` 五样齐了才会回 `-52`
  （nonce 之前那一步没给）。

## 6.5 一条经验：这套只在 recovery 里跑

在已经开机的 Android 上验证过三次，结论是**别这么干**：

| 动作 | 结果 |
| --- | --- |
| 第一次 `map` | 成功，能读 `/mnt/vela-data` |
| 第二次 `map`（先卸自己的视图、再删了重建映射） | 系统随即重启 |
| 第三次（改成一见旧视图就报现状，不拆建） | 三次都成功 |
| 之后 `umount /mnt/vela-data` | 系统又重启 |

也就是说：**同一块 f2fs 在活着的 Android 里被再挂一次之后，连卸载都会把它弄崩**（这条 f2fs 本来就被 Android 自己挂着、
还带着 `discard`，两个视图共用同一份 checkpoint）。现在代码里有一道闸：看到上一轮留下的可读视图就直接报现状，不再拆建；
但正经用法仍然只有 recovery——每次开机跑一遍，不挂第二遍，也就没有卸载这一步。

另外**不要 `umount /data`**：活着的 Android 上卸载 `/data` 会让系统当场崩掉（实测：命令发出后 adb 立刻离线）。
自己的视图只卸 `/mnt/vela-data`，而在 recovery 之外其实连这一步都不必做。

## 6.6 recovery 里的 `-62 KEY_REQUIRES_UPGRADE` 是属性造成的

TWRP 这类 recovery ramdisk 里带着自己的 `prop.default`，`ro.build.version.release` 是 **`127`**、
`ro.build.version.security_patch` 是 **`2099-12-31`**。keymaster TA 会把这套属性算进密钥的授权绑定里，
于是同一条链在 Android 里成功、在 recovery 里回 **`-62`**（升一次级就变 `-33`，`upgradeKey` 在 QTI 4.1 上也回 `-33`）。

实测判据：

| ramdisk 里的属性 | `begin` 结果 |
| --- | --- |
| `release=127`、`security_patch=2099-12-31`（原样） | `-62 KEY_REQUIRES_UPGRADE` |
| 改成 `release=13`、`security_patch=2023-12-01` | **0**，一路解到 238 字节 blob 与 68 字节材料 |

所以 `tools/pack-recovery.py` 有 `--android-version 13:2023-12-01`（默认值就是它），打包时把 ramdisk 里
`prop.default` 的四行改掉：`ro.build.version.release`、`ro.build.version.release_or_codename`、
`ro.build.version.security_patch`、`ro.vendor.build.security_patch`。
换一台机器要按它 Android 里 `getprop` 的真实值改，不要照抄这两个数字。

## 6.7 打包出来的界面"看得见但点不动"：不要在 2 秒时抢面板

症状是一整排的：点不动、电量显示成 60%（真实是 100%）、FBE 面板报"连不上密钥服务"。它们不是三个问题，
是**同一个原因**——接管面板太早。

同一次启动（`/metadata/vela/vela.log`，重启不丢）里可以逐条对上：

| 观测 | 抢跑（`stop recovery` 在开机 2.000 s） | 等触摸节点之后再接管 |
| --- | --- | --- |
| `/dev/input` | 只有 `qpnp_pon`、`qcom-hv-haptics`、`aw8697_haptic`、`gpio-keys` | 多出触摸节点 |
| 电量 | 读到 `bms/capacity` 的粗值 60 | 读到 `battery/capacity` 的真实值 |
| keymaster | `连不上密钥服务：回复里不是句柄对象（0x73622a85）` | 服务已注册，能解封到 238 字节 |

机制：这台机器的触摸控制器要等**面板上电**才 probe，而面板是 stock recovery 点亮的。recovery 一被停掉，
触摸节点就永远不会出现（补扫 60 秒也没有）；同一时刻 PMIC 只给粗电量、`hwservicemanager` 还没注册 keymaster。

所以 `tools/pack-recovery.py` 生成的 `start.sh` 顺序是：**先**循环等 `/sys/class/input/event*/device/name`
里出现 `touch|fts|synaptics|goodix|focaltech|novatek|himax`（最多 40 s），**再** `stop recovery`，然后起 vela。
判据写在 `start.sh` 里而不是 C 代码里，因为顺序本身就是这一层的语义。

配套的两处代码改动：

- `crates/vela-drm/src/probe.rs` 的 `battery_node(name)` 先等 `/sys/class/power_supply/battery/*`
  最多 4 s，拿不到才退到 `bms/*`——电量不再"偶然对"。
- `crates/vela-drm/src/drm.rs` 的输入节点按 **path** 去重（旧实现按 fd 去重，重扫时同一节点被反复打开，
  设备数每秒增长、fd 泄漏），`Keys::rescan` 最多 60 次；启动时一个触摸都没有才弹一次警告，并把每个节点的
  名字与轴范围写进 `/metadata/vela/vela.log`，每次补扫也留一行 `input: rescan #N ...`。
- 产品镜像不再传 `--touch-debug`，所以点屏幕不会弹坐标。


## 6.8 备份要往 `/data` 写：只读挂载是为了读，不是为了写

映射挂上来时带 `ro,norecovery`。这是恢复环境该有的默认（读是常态），但**备份是这个界面上唯一会写 `/data` 的动作**，
于是第一次在真机上点「开始备份」就撞在文件系统上：

```
create /data/vela/backup/dtbo_b.img.part: Read-only file system
```

做法是把切换权交给"用户确实要写"这一步，而不是开机就挂可写：

- `crates/vela-host/src/fbe.rs` 的 `remount_writable(target)`：先用 `/data/vela/.rw-probe` 试写一次，
  写得进就什么都不做；写不进才 `mount -o remount,rw /data`，再试一次，失败就把 `mount` 的退出码与 errno 一起交出来。
- `crates/vela-drm/src/probe.rs` 的 `spawn_backup()` 在创建目录之前调它，失败信息直接进面板。
- 代价说清楚：f2fs 一旦变成可写，会当场前滚自己的日志——正常开机做的是同一件事，这里只是把它推迟到用户点备份的那一刻。

真机结果（2026-12-11，`dtbo_b`）：备份落成 `dtbo_b.img` 25,165,824 B + `dtbo_b.sha256`；恢复页认它是「可恢复」，
二次确认后写回；对账 `dtbo_b.img` 的 sha256 与分区 sha256 都是 `97ebd40c…`，分区 md5 仍是 `c06ba874…`，
`/data/vela/ledger.log` 记下 `restore backup dtbo_b`。

顺带一个显示问题：失败原因原本被 `ellipsize` 截成 `create /data/vela/backup/….part: Read-only…`，
恰好把最有用的后半句吃掉。现在 `crates/vela-ui/src/canvas.rs` 有 `wrap()`，备份面板按宽度整段换行显示。

## 7. 代码在哪

| 位置 | 干什么 |
| --- | --- |
| `crates/vela-host/src/hidl.rs` | HIDL 线格式：令牌、`hidl_vec`/`hidl_string`、`KeyParameter`、`begin`/`update`/`finish`/`exportKey` 的请求拼装 |
| `crates/vela-host/src/binder.rs` | `/dev/hwbinder` 上的 `BC_TRANSACTION_SG`、回执解析、`BC_ACQUIRE` 后 `BC_FREE_BUFFER` |
| `crates/vela-host/src/km41.rs` | 找服务、`decrypt_with_keystore`、`export_key`、错误码 |
| `crates/vela-host/src/keymaster.rs` | 密钥目录、appId 推导、软件 GCM 解封（`stretching=none` 那一路） |
| `crates/vela-host/src/dm.rs` | `create`/`load`/`resume`/`remove`、`ensure_node`、逻辑块大小 |
| `crates/vela-host/src/fbe.rs` | 把上面整条链收进一个函数 `open_data(stage)`，命令行与 recovery 共用；挂载点自动避让（`/data` 已是挂载点就挂 `/mnt/vela-data`） |
| `crates/vela-cli` 的 `fbe-key` | 命令行的薄封装：`unseal` 只到明文 blob，`open` 到 68 字节材料，`map`（默认）建映射、验魔数、只读挂载 |
| `crates/vela-drm` | recovery 启动时先跑 `map` 阶段，结果写进界面状态；`--open-data` 是同一份库的单跑探针 |

## 8. 界面上怎么看

recovery 起来时先跑一遍 `map` 阶段（不阻塞界面），结论进「工具」页第五张磁贴：

| 磁贴状态 | 含义 |
| --- | --- |
| 还没试过解锁 | 这一轮没跑解密（或不是手机环境） |
| 卡住了：<哪一层> | 失败发生在解封、导出、建映射、验魔数、挂载中的某一层，面板里逐条列到那一步为止 |
| 已解密，只读挂载 | 逐条显示目录、appId、密钥长度、内核材料长度、设备与扇区数、魔数、挂载点 |

面板只陈述这一轮**做到哪一步**，不提供"重试"——解密的开销在 keymaster 调用，重复跑没有意义。
