# HIDL 4.0 over hwbinder：手写客户端需要的字节规则

这些规则是**在真机上逐条打出来的**，不是从源码推的：来源是 `platform/system/libhwbinder`、
`platform/system/libhidl` 与 `hardware/interfaces/keymaster/4.0` 的源码，加上设备回执与
`hw-Parcel` 日志的对账。想要一条"能不能用"，只有设备说了算。

## 事务码是 1-based

`Interface.cpp` 的 `resolveInheritance()` 从 `FIRST_CALL_TRANSACTION = 1` 开始按声明顺序累加，
生成代码里写死成 `case 16 /* begin */:`。所以 `IKeymasterDevice@4.0` 的码是：

| 码 | 方法 | | 码 | 方法 |
|---|---|---|---|---|
| 1 | getHardwareInfo | | 11 | attestKey |
| 2 | getHmacSharingParameters | | 12 | upgradeKey |
| 3 | computeSharedHmac | | 13 | deleteKey |
| 4 | verifyAuthorization | | 14 | deleteAllKeys |
| 5 | addRngEntropy | | 15 | destroyAttestationIds |
| 6 | generateKey | | **16** | **begin** |
| 7 | importKey | | **17** | **update** |
| 8 | importWrappedKey | | **18** | **finish** |
| 9 | getKeyCharacteristics | | **19** | **abort** |
| 10 | exportKey | | 20/21 | deviceLocked、earlyBootEnded（@4.1） |

## interface token

`writeInterfaceToken` 就是 `writeCString`：**裸 ASCII + `\0`，再补到 4 字节**。没有长度前缀，
不是 UTF-16，也不是 String16。

| 目标 | 字节数 |
|---|---|
| `android.hardware.keymaster@4.0::IKeymasterDevice` | 49 → 补到 **52** |
| `android.hidl.manager@1.0::IServiceManager` | 42 → 补到 **44** |

令牌里的版本号必须和被调方法所属的接口一致。拿 4.1 的令牌去调 4.0 的方法，
`enforceInterface` 会当场顶回，回执只有 4 字节 `01000080`（`EX_TRANSACTION_FAILED`）。

## 对象帧：40 字节，帧连续，载荷后置

`binder_buffer_object` 是内核 uapi 里的结构，40 字节：

```
0   u32 type           // BINDER_TYPE_PTR = 0x70742a85
4   u32 flags          // BINDER_BUFFER_FLAG_HAS_PARENT = 1
8   u64 buffer         // 载荷的真实用户态地址（内核 copy_from_user 用）
16  u64 length
24  u64 parent         // 父对象在 offsets 里的下标
32  u64 parent_offset  // 载荷在父对象里的字节偏移
```

- 帧在 data 流里**背靠背连续**，帧之间不补 8（只在令牌后补到 4）；`offsets` 逐帧登记这个位置，
  必须严格递增。读端 `Parcel::readObject()` 只按对象列表前进，**从不因为载荷移动 `DPOS`**。
- 载荷不占 data 流：`prepare()` 统一追加到尾部，把真地址回填进帧的 `buffer`。
  `length > 0` 时 `buffer` 给 0 就是 `copy_from_user(NULL)`，回执直接 `BR_FAILED_REPLY`。
- `buffers_size` 覆盖所有载荷，按 8 字节向上取整求和。

## `hidl_vec<T>` / `hidl_string`

16 字节头，自己占一帧：`ptr@0`、`size@8`、`pad@12`；元素数组/字符区是另一帧，
`flags=1`、`parent_offset=0`。`mSize` 是元素个数；`hidl_string` 的字符区长度是 `size + 1`，
末尾必须是 `0`。空 vec 只有头帧，**不要再给一个 0 长度的子对象**——服务端会抛异常。

## 回复开头是 int32 status

回包 = `[int32 status][结果...]`，`ok` 是 0；非 0 时后面跟一条 String16 异常消息，不是结果。
`EX_TRANSACTION_FAILED`（`0x80000001`）时什么都不写，错误只从 `transact()` 的返回值体现。

## `KeyParameter`（32 字节，align 8）

```
0   u32  tag        // 判别字就是它，union 没有独立 discriminator
4        padding
8   8B   f          // 老式裸 union，无判别字
16  8B   blob.ptr   // 子对象：parent_offset = i*32 + 16
24  u32  blob.size
28       padding
```

元素数组的长度必须正好是 `count * 32`，服务端按 `lsl x1, x8, #5` 算期望值，差一个字节就报
`Buffer length N does not match expected size M`。

`HardwareAuthToken` 与 `VerificationToken` 都是 56 字节：`authenticatorType@24` 之后、
`securityLevel@32` 之后各补 4 字节给后面的 `u64` / `vec`。空令牌用全零 + 空 mac。

## tag 值与枚举

`wire = (TagType << 28) | n`，`ENUM=1, ENUM_REP=2, UINT=3, BOOL=7, BYTES=9`：

| tag | 值 | | tag | 值 |
|---|---|---|---|---|
| PURPOSE | `0x20000001` | | APPLICATION_ID | `0x90000259` |
| ALGORITHM | `0x10000002` | | APPLICATION_DATA | `0x900002BC` |
| KEY_SIZE | `0x30000003` | | NONCE | `0x900003E9` |
| BLOCK_MODE | `0x20000004` | | MAC_LENGTH | `0x300003EB` |
| CALLER_NONCE | `0x70000007` | | ASSOCIATED_DATA | `0x900003E8` |
| NO_AUTH_REQUIRED | `0x700001F7` | | ROLLBACK_RESISTANCE | `0x7000012F` |

`KeyPurpose` ENCRYPT=0、DECRYPT=1、WRAP_KEY=5；`BlockMode` GCM=32；`Algorithm` AES=32；
`KeyFormat` RAW=3。`STORAGE_KEY` 在 4.0 里**不存在**（4.1 才有，`BOOL|722`）。

## 错误码（设备上实际见到的）

| 码 | 名字 | 什么时候出现 |
|---|---|---|
| -7 | UNSUPPORTED_BLOCK_MODE | `begin` 的 inParams 缺 `BLOCK_MODE` |
| -8 | INCOMPATIBLE_BLOCK_MODE | 密钥本身没带这个 mode，`begin` 却指定了 |
| -9 | UNSUPPORTED_MAC_LENGTH | 缺 `MAC_LENGTH` |
| -11 | INCOMPATIBLE_PADDING_MODE | `begin` 里给的 PADDING 与密钥不符 |
| -22 | （`BAD_VALUE`，服务端拒收） | 实参形状不对，多半是对象/载荷错位 |
| -33 | INVALID_KEY_BLOB | blob 不对**或参数集不全**，两者同一码 |
| -38 | INVALID_ARGUMENT | `begin` 的 inParams 里塞了不该塞的 `PURPOSE` |
| -52 | INVALID_NONCE | 参数齐了但 nonce 与密钥要求不符 |
| -62 | KEY_REQUIRES_UPGRADE | 旧版本 blob（升级备份那套会出现） |

## `begin` 请求的落地形状（code 16）

```
[52] token
[4 ] KeyPurpose
[40] 帧 keyBlob 的头 {ptr,size,pad}
[40] 帧 keyBlob 的字节
[40] 帧 inParams 的头
[40] 帧 inParams 的元素数组 (32*m)
[40]×k 帧 各元素中非空 blob 的子对象 (parent_offset = i*32+16)
[40] 帧 authToken 结构体 (56 字节)
[40] 帧 authToken.mac (parent_offset = 40)
```

回复是 `[status][ErrorCode][outParams...][OperationHandle u64]`，句柄总在最后 8 字节。

## 踩过的判据（照这个顺序排错最快）

1. 回执 `eaffffff`（-22）→ 实参形状错：先数对象帧个数，再看 `offsets` 是否连续。
2. 回执 `01000080` → 令牌没通过 `enforceInterface`，版本号或写法不对。
3. 只有 `BR_FAILED_REPLY`、连 status 都没有 → 内核层：对象 `buffer` 不是真地址，或者 `offsets` 没按 8 对齐。
4. 业务错误码（-33 / -38 / -52）→ 编码已经对了，问题在参数集或密钥本身。
5. 拿不准就看服务端自己说什么：`adb logcat -d | grep -E 'hw-Parcel|enforceInterface'`。

## binder 句柄的引用计数：一次 acquire 配一次 release

回执里带回来的 `flat_binder_object`，收端要自己 `BC_ACQUIRE` 一次才算真正持有；用完之后
`BC_RELEASE` 一次。这两条命令都是**没有回复**的单向事务，写进去就完事。

踩过的坑：`acquire_handles` 里 `BC_ACQUIRE` 那段被写了两遍（第二段才是带 errno 检查的版本），
于是每个句柄被强引用两次、只释放一次，binder 节点的计数只增不减。现象不会立刻报错，
要等到服务端因为引用数不对而拒绝回收才显形——这类"多发一次单向事务"的 bug，在日志里
通常什么也看不到，只能靠对着代码数配对。
