# 设备实验记录：内核、Wi-Fi 与 /data 解密

这份记录只写**在真机上量到的事实**和失败过的路子，方便下一个人不用重踩。日期 2026-12-10，设备 Xiaomi 11 Pro（mars）。

## 三种镜像组合

| 内核 | ramdisk | 能不能起 Vela | 能不能加载厂商 Wi-Fi 模块 |
|---|---|---|---|
| TWRP 5.4.61-qgki | TWRP 的 | 能（12-09 那批截图就是这么抓的） | 不能：厂商 `.ko` 是按 5.4.233 编的，`insmod` 报 `disagrees about version of symbol module_layout` |
| 原厂 5.4.233-qgki | TWRP 的 | **能**（正常启动进 Android，`adb reboot recovery` 进 Vela） | 部分：普通模块（如 `btpower.ko`）能进，Wi-Fi 依赖链断在 `cnss2` |
| 原厂 5.4.233-qgki | 原厂 recovery 的 | 不能：recovery 模式下 init 起不来，卡在开机 logo | 未测到这一步 |

镜像的做法：`bootimage.BootImage(原厂 boot_a).rebuild(gzip(TWRP ramdisk 的 cpio), trim=True)`，两者都带 `ANDROID!` v3 头，工具在 `tools/bootimage.py`。

## Wi-Fi 卡在哪

1. ramdisk 里自带的 `/vendor`（93 个 `.ko`）是 **5.4.61** 的，对原厂内核全部无效。
2. 真正的 vendor 在 super 里，TWRP 会映射成 `/dev/block/mapper/vendor_a`，`mount -t erofs -o ro` 可读。
3. 那份 vendor 里：`btpower.ko` 加载成功；`cnss2.ko` 的两个副本（根目录与 `5.4-gki/`）都报 `disagrees about version of symbol module_layout`；`qca_cld3_wlan.ko` 的 vermagic 与内核完全一致，但依赖 `cnss2`，单独加载只剩 6 个 `Unknown symbol cnss_*`。
4. 也就是说：**Wi-Fi 断在 cnss2 的符号 CRC，不是内核选错**。下一步要看 Android 侧到底从哪一份 `cnss2.ko` 加载（`/proc/modules` 显示 `cnss2 294912`，工作正常）。

## SELinux 的一个坑

Vela 读 `/sys/class/net` 在 `u:r:recovery:s0` 域下会被拒：

```
avc: denied { read } for comm="vela-drm" name="net" dev="sysfs"
  scontext=u:r:recovery:s0 tcontext=u:object_r:sysfs_net:s0 tclass=dir permissive=1
```

TWRP 这套环境是 permissive 所以能过；enforcing 下会拿不到网卡列表。这就是 Wi-Fi 页显示「1/4·接口：/sys/class/net 下没有 wlan\*」的来源。

## /data 解密的可行性

已经具备的条件（真机上看到的）：

- `qseecomd`、`android.hardware.keymaster@4.1-service-qti`、`android.hardware.gatekeeper@1.0-service-qti` 都在跑；
- `/metadata/vold/metadata_encryption/key/` 五个文件齐全（`encrypted_key` 266 B、`keymaster_key_blob` 224 B、`secdiscardable` 16384 B、`stretching` 10 B、`version` 1 B）；
- 内核有 `CONFIG_DM_DEFAULT_KEY=y`、`CONFIG_FS_ENCRYPTION=y`、`CONFIG_FS_ENCRYPTION_INLINE_CRYPT=y`；
- fstab：`fileencryption=aes-256-xts:aes-256-cts:v2+inlinecrypt_optimized+wrappedkey_v0`、`metadata_encryption=aes-256-xts:wrappedkey_v0`。

走不通的路（在"Vela 取代了 TWRP UI"这个前提下）：`twrp decrypt` 依赖 TWRP 自己的 UI/FIFO，调用会挂住；它的 `prepdecrypt` 阶段还会报 `Unable to mount vendor to temporary folder`，因为它去挂 `by-name/vendor`，而本机 vendor 在 super 里。

**2026-12-10 晚补记**：换成一个认识 keymaster 4.1、支持 `wrappedkey_v0` 与 `dm-default-key` v2 的第三方向 recovery（不替换它的 UI，`fastboot boot` 临时起）之后，metadata 这一层是能解的——日志给出 `Successfully decrypted metadata encrypted data partition with new block device: /dev/block/dm-6`，`/data` 挂成 f2fs，`/data/system` 可读；输一次锁屏密码后 `/data/media/0` 文件名恢复正常。也就是说"recovery 解不开"只对官方 TWRP 3.7.0 / 原厂 Mi Recovery 成立。分层与判据见 [`../fbe-notes.md`](../fbe-notes.md)。

这条能力已经搬进 Vela 自己了：`vela fbe-key map` 走 keymaster 的 begin/update/finish
解出存储密钥、再用 exportKey 换材料、建 `dm-default-key` 映射，读到 f2fs 魔数后只读挂载。
逐步的字节规则见 [`fbe-data-key.md`](fbe-data-key.md) 与 [`hidl-wire.md`](hidl-wire.md)。
剩下的 CE 层（用户凭据经 gatekeeper/weaver 派生）与写回，另说。
