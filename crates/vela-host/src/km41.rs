//! The key service, over the phone's binder.
//!
//! Only what opening the data partition needs: get the service, then drive
//! `begin` / `update` / `finish` on the blob the phone keeps, so that the key
//! vold wrapped with the phone's own key comes back out.
//!
//! Everything below is HIDL 1.0 over `/dev/hwbinder`; the framework
//! `servicemanager` on `/dev/binder` does not know about these services.

use crate::binder;
use crate::hidl;

/// The interface the keymaster 4.x service answers on.
pub const INTERFACE: &str = "android.hardware.keymaster@4.1::IKeymasterDevice";

/// The instance that carries the phone's own keys.
pub const INSTANCE: &str = "default";

/// The HIDL side of the lookup: `android.hidl.manager@1.0::IServiceManager`.
///
/// 令牌必须与**被调方法所属的版本**一致：`get` 是 1.0 的方法，带 1.1 的令牌会被
/// `enforceInterface()` 顶回来（反过来也一样）。`get` 的实参是接口名 + 实例名，
/// 两个字符串，不是一个拼好的路径。
const HIDL_MANAGER: &str = "android.hidl.manager@1.0::IServiceManager";

/// `IServiceManager::get(fqName)`, first method in the interface.
const GET_SERVICE: u32 = 1;

/// `BINDER_TYPE_HANDLE`：回复里承载服务句柄的对象类型。
const BINDER_TYPE_HANDLE: u32 = 0x7368_2a85;

/// `IServiceManager::list()`, fourth method: no arguments, one vector back.
const LIST_SERVICES: u32 = 4;

/// The handle the service manager hands out, or why there is none.
///
/// HIDL services are looked up on `/dev/hwbinder`, through hwservicemanager's
/// own interface. A handle only means something on the descriptor that
/// received it, so every call shares the one descriptor.
pub fn service() -> Result<u64, String> {
    service_of(INTERFACE, INSTANCE)
}

/// 用一个已知句柄发一条"只带令牌"的请求，纯粹为了看它通不通。
pub fn probe_handle(handle: u64, code: u32) -> Result<Vec<u8>, String> {
    let mut parcel = hidl::Parcel::with_token(HIDL_MANAGER);
    transact(handle, code, &mut parcel)
}

/// 从 `get` 的回复里取句柄号（没给就是 `None`）。
pub fn handle_of(reply: &[u8]) -> Option<u64> {
    if reply.len() < 16 {
        return None;
    }
    if u32::from_le_bytes(reply[4..8].try_into().ok()?) != BINDER_TYPE_HANDLE {
        return None;
    }
    let handle = u32::from_le_bytes(reply[12..16].try_into().ok()?);
    (handle != 0).then_some(u64::from(handle))
}

/// 按接口名 + 实例名要一个服务，返回它的句柄。
pub fn service_of(name: &str, instance: &str) -> Result<u64, String> {
    let reply = get_reply(name, instance)?;
    if reply.len() < 12 {
        return Err(format!("回复 {} 字节：{}", reply.len(), hex(&reply)));
    }
    let status = i32::from_le_bytes(reply[0..4].try_into().expect("刚查过长度"));
    if status != 0 {
        return Err(format!(
            "HIDL status {status}：{}（回复 {} 字节：{}）",
            String::from_utf8_lossy(&reply[4..]).trim_end_matches('\0'),
            reply.len(),
            hex(&reply[..reply.len().min(48)])
        ));
    }
    // 回复形状是 `[Status][flat_binder_object]`：类型、标志、句柄、`cookie`。
    // 句柄是对象里的 32 位域，别把它前面的 `flags`（带 `ACCEPTS_FDS`）当成句柄。
    if reply.len() < 16 {
        return Err(format!("回复 {} 字节：{}", reply.len(), hex(&reply)));
    }
    let kind = u32::from_le_bytes(reply[4..8].try_into().expect("刚查过长度"));
    if kind != BINDER_TYPE_HANDLE {
        return Err(format!(
            "回复里不是句柄对象（{kind:#010x}，回复 {} 字节：{}）",
            reply.len(),
            hex(&reply[..reply.len().min(48)])
        ));
    }
    let handle = u64::from(u32::from_le_bytes(
        reply[12..16].try_into().expect("刚查过长度"),
    ));
    if handle == 0 {
        return Err(format!(
            "hwservicemanager 没给句柄（回复 {} 字节：{}）",
            reply.len(),
            hex(&reply[..reply.len().min(48)])
        ));
    }
    Ok(handle)
}

/// 在 keymaster 设备上逐个方法号试"只发令牌、不带实参"的请求。
///
/// 无实参的方法（`getHardwareInfo`、`getHmacSharingParameters`、`deleteAllKeys`…）
/// 会正常回复一个 `ErrorCode`；方法号不存在时服务端直接回 `BR_FAILED_REPLY`，
/// 实参读失败时回 `Status` 异常。三种结果在回复长度上就能区分。
pub fn scan_device(codes: std::ops::RangeInclusive<u32>) -> Result<Vec<(u32, String)>, String> {
    let handle = service()?;
    let mut out = Vec::new();
    // 内核眼里的我们：`/sys/kernel/debug/binder/proc/<pid>` 里 `ref` 那几行就是本进程
    // 现有的句柄表。参考号对不对，看这张表最准。
    let path = format!("/sys/kernel/debug/binder/proc/{}", std::process::id());
    let table = match std::fs::read_to_string(&path) {
        Ok(text) => {
            let refs: Vec<&str> = text
                .lines()
                .filter(|line| line.contains("ref "))
                .take(6)
                .collect();
            format!("{} 条 ref：{}", refs.len(), refs.join(" | "))
        }
        Err(why) => format!("读不到 {path}：{why}"),
    };
    out.push((0, table));
    // 句柄到底是哪一头的服务：拿 manager 的令牌和方法号再问一次。
    let mut parcel = hidl::Parcel::with_token(HIDL_MANAGER);
    let said = match transact(handle, LIST_SERVICES, &mut parcel) {
        Ok(reply) => format!("manager 令牌可用，回复 {} 字节", reply.len()),
        Err(why) => format!("manager 令牌也不行：{why}"),
    };
    out.push((0, said));
    // 对照：把 manager 自己要到手，再用它的句柄发同一条请求。这条通，说明"用句柄
    // 发事务"这套机制没问题，问题就在另一头那个节点。
    let said = match service_of("android.hidl.manager@1.0::IServiceManager", INSTANCE) {
        Ok(manager) => {
            let mut parcel = hidl::Parcel::with_token(HIDL_MANAGER);
            match transact(manager, LIST_SERVICES, &mut parcel) {
                Ok(reply) => format!("manager 自取句柄 {manager}，list 回复 {} 字节", reply.len()),
                Err(why) => format!("manager 自取句柄 {manager}，list 失败：{why}"),
            }
        }
        Err(why) => format!("manager 自取失败：{why}"),
    };
    out.push((0, said));
    // 句柄号到底给了几：拿 manager 的令牌和小号逐个试，哪个号回 14724 字节，哪个
    // 就是真句柄。"句柄无效"时内核在 dmesg 里会写 got transaction to invalid handle。
    for candidate in 1..=8u64 {
        let mut parcel = hidl::Parcel::with_token(HIDL_MANAGER);
        let said = match transact(candidate, LIST_SERVICES, &mut parcel) {
            Ok(reply) => format!("句柄 {candidate} 通，回复 {} 字节", reply.len()),
            Err(why) => format!("句柄 {candidate}：{why}"),
        };
        out.push((0, said));
    }
    for code in codes {
        let mut parcel = hidl::Parcel::with_token(INTERFACE);
        let said = match transact(handle, code, &mut parcel) {
            Ok(reply) => {
                let head = &reply[..reply.len().min(16)];
                format!("{} 字节 {}", reply.len(), hex(head))
            }
            Err(why) => why,
        };
        out.push((code, said));
    }
    Ok(out)
}

/// 向 `hwservicemanager` 要一个服务，原样返回回复字节。
///
/// `get` 的实参是"接口名 + 实例名"两个字符串（`hwservicemanager` 实现的 1.0
/// 接口就是这个形状），不是一个拼好的 `接口/实例` 路径。
pub fn get_reply(name: &str, instance: &str) -> Result<Vec<u8>, String> {
    let mut parcel = hidl::Parcel::with_token(HIDL_MANAGER);
    parcel.string(name);
    parcel.string(instance);
    transact(0, GET_SERVICE, &mut parcel)
}

/// `IServiceManager::list()`，无实参，回 `vec<hidl_string>`。
///
/// 这条路径用来把"读实参失败"和"回复通道不通"分开：它不带任何实参，只要能拿到
/// 带载荷的回复，就说明令牌与事务通道都是通的。
pub fn list_services() -> Result<Vec<u8>, String> {
    let mut parcel = hidl::Parcel::with_token(HIDL_MANAGER);
    transact(0, LIST_SERVICES, &mut parcel)
}

/// 带一个字符串实参去试各个方法号，用来定 vtable 顺序与实参形状。
///
/// 每个方法号都发同一份"令牌 + 一个 `hidl_string`"的 parcel：实参个数对上的
/// 方法会正常回复（哪怕内容是"找不到服务"），对不上的会回 `Status` 异常，
/// 两者从回复长度和首字就能分辨。
pub fn probe_codes(name: &str, codes: std::ops::RangeInclusive<u32>) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for code in codes {
        let mut parcel = hidl::Parcel::with_token(HIDL_MANAGER);
        parcel.string(name);
        let said = match transact(0, code, &mut parcel) {
            Ok(reply) => {
                let head = &reply[..reply.len().min(16)];
                format!("{} 字节 {}", reply.len(), hex(head))
            }
            Err(why) => why,
        };
        out.push((code, said));
    }
    out
}

/// One descriptor for the whole process; the mapping is a raw pointer, so it
/// lives in a thread-local instead of a `static`.
fn with_device<T>(body: impl FnOnce(&binder::Binder) -> Result<T, String>) -> Result<T, String> {
    thread_local! {
        static DEVICE: std::cell::RefCell<Option<binder::Binder>> =
            const { std::cell::RefCell::new(None) };
    }
    DEVICE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let opened = binder::Binder::open("/dev/hwbinder")
                .map_err(|why| format!("打不开 /dev/hwbinder: {why}"))?;
            *slot = Some(opened);
        }
        body(slot.as_ref().expect("刚放进去的"))
    })
}

/// 把拼好的 parcel 交给服务端，返回内核送回来的回复字节。
pub fn transact(handle: u64, code: u32, parcel: &mut hidl::Parcel) -> Result<Vec<u8>, String> {
    transact_full(handle, code, parcel).map(|reply| reply.data)
}

/// 同上，但把回复里的外置 buffer 一起带回来，用来跟随 `hidl_vec` 指针。
pub fn transact_full(
    handle: u64,
    code: u32,
    parcel: &mut hidl::Parcel,
) -> Result<binder::Reply, String> {
    parcel.prepare();
    with_device(|b| {
        b.transact_parcel(handle, code, &parcel.data, &parcel.offsets, parcel.buffers)
            .map_err(|why| format!("事务失败: {}", why.zh()))
    })
}

/// 回复里第一个字是 HIDL 的 status，第二个字才是 `ErrorCode`。
///
/// `begin` 的回复形状是 `[status][error][vec<KeyParameter>][handle]`；密钥解封
/// 成功时 `outParams` 通常是空的，所以操作句柄稳稳落在最后 8 字节。这里按这个
/// 形状取值，同时把整个回复长度报出来，形状不对时一眼能看出来。
pub fn read_begin(reply: &[u8]) -> Result<(i32, Option<u64>), String> {
    if reply.len() < 12 {
        return Err(format!(
            "回复只有 {} 字节（{}），连 status 和 error 都不够",
            reply.len(),
            hex(reply)
        ));
    }
    let status = i32::from_le_bytes(reply[0..4].try_into().expect("刚查过长度"));
    if status != 0 {
        let detail = reply
            .get(4..)
            .map(|rest| {
                String::from_utf8_lossy(rest)
                    .trim_end_matches('\0')
                    .to_string()
            })
            .unwrap_or_default();
        return Err(format!("HIDL status = {status}，异常信息 {detail:?}"));
    }
    let error = i32::from_le_bytes(reply[4..8].try_into().expect("刚查过长度"));
    let handle = if reply.len() >= 28 {
        Some(u64::from_le_bytes(
            reply[reply.len() - 8..].try_into().expect("刚查过长度"),
        ))
    } else {
        None
    };
    Ok((error, handle))
}

/// 对 `keyBlob` 发起一次解密 `begin`，`app_id` 是 vold 推导出来的应用标识。
pub fn begin(key_blob: &[u8], app_id: &[u8]) -> Result<(u64, i32), String> {
    let handle = service()?;
    let mut parcel = hidl::begin_request(key_blob, app_id);
    if std::env::args().any(|arg| arg.starts_with("dump")) {
        // 诊断：把发出去的对象数组原样列出来。
        for (at, length, parent, parent_offset) in parcel.objects() {
            eprintln!("对象 @{at} 长度 {length} parent {parent} parent_offset {parent_offset}");
        }
        eprintln!(
            "data 共 {} 字节，offsets {} 个",
            parcel.data.len(),
            parcel.objects().len()
        );
        let head: Vec<String> = parcel
            .data
            .iter()
            .take(72)
            .map(|b| format!("{b:02x}"))
            .collect();
        eprintln!("前 72 字节 {}", head.join(" "));
    }
    let reply = transact(handle, hidl::BEGIN, &mut parcel)?;
    let (error, operation) = read_begin(&reply)?;
    match operation {
        Some(operation) => Ok((operation, error)),
        None => Err(format!(
            "回复 {} 字节，形状不像 begin：{}",
            reply.len(),
            hex(&reply)
        )),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 一个 `KeyParameter`：tag、数字值、以及 `BYTES` 类型的字节载荷。
pub type Param = (u32, u64, Vec<u8>);

/// `getKeyCharacteristics(keyBlob, clientId, appData)`。
///
/// 回执是 `[status][error][vec<TEE 强制参数>][vec<软件强制参数>]`，两个 `vec` 的
/// 元素数组都在外置 buffer 里——内核送回来的那些 buffer 由 `Reply` 一起带着，
/// 所以能顺着指针把 tag 全读出来。用它看清 blob 里到底授权了哪个
/// `APPLICATION_ID`，比反复猜 appId 快得多。
pub fn characteristics(key_blob: &[u8], client_id: &[u8]) -> Result<Vec<Param>, String> {
    characteristics_with(hidl::GET_CHARACTERISTICS, key_blob, client_id)
}

/// 同上，但事务码由调用方给：4.1 服务上方法编号需要现场确认。
pub fn characteristics_with(
    code: u32,
    key_blob: &[u8],
    client_id: &[u8],
) -> Result<Vec<Param>, String> {
    let handle = service()?;
    // 令牌必须和 `begin` 用同一个 4.0 接口名：服务端 `enforceInterface` 认的是
    // 它自己那层的名字，写成 4.1 会被判 FAILED_TRANSACTION（回执只有 4 字节）。
    let mut parcel = hidl::Parcel::with_token(hidl::INTERFACE);
    parcel.bytes(key_blob);
    parcel.bytes(client_id);
    // 第三个实参是 `vec<uint8_t> appData`，不是 `vec<KeyParameter>`——照 .hal 原文
    // `getKeyCharacteristics(vec<uint8_t> keyBlob, vec<uint8_t> clientId, vec<uint8_t> appData)`。
    parcel.bytes(&[]);
    let reply = transact_full(handle, code, &mut parcel)?;
    if std::env::args().any(|arg| arg.contains("dump")) {
        eprintln!("chars 回执 {} 字节：{}", reply.data.len(), hex(&reply.data));
        for (at, chunk) in &reply.children {
            eprintln!("  子 buffer {at:#x} 长 {}：{}", chunk.len(), hex(chunk));
        }
    }
    let error = reply.word(4) as i32;
    if error != 0 {
        return Err(format!(
            "事务码 {code} 返回 ErrorCode {error}（status {}，回复 {} 字节，{}）",
            reply.word(0) as i32,
            reply.data.len(),
            hex(&reply.data)
        ));
    }
    let mut out = Vec::new();
    // `KeyCharacteristics` 就是两个 `vec<KeyParameter>`，各自占一个帧位（8 与 48）。
    for field in [8usize, 48] {
        let Some((pointer, count)) = read_vec(&reply, field) else {
            continue;
        };
        let Some(bytes) = reply.at(pointer) else {
            continue;
        };
        for index in 0..count {
            let start = index * 32;
            let element = bytes
                .get(start..start + 32)
                .ok_or_else(|| format!("第 {index} 个元素越界"))?;
            let tag = u32::from_le_bytes(element[0..4].try_into().expect("刚查过长度"));
            let value = u64::from_le_bytes(element[8..16].try_into().expect("刚查过长度"));
            let blob_pointer = u64::from_le_bytes(element[16..24].try_into().expect("刚查过长度"));
            let blob_len =
                u32::from_le_bytes(element[24..28].try_into().expect("刚查过长度")) as usize;
            let blob = match (blob_len, reply.at(blob_pointer)) {
                (0, _) => Vec::new(),
                (len, Some(chunk)) => chunk.get(..len).unwrap_or(chunk).to_vec(),
                (_, None) => Vec::new(),
            };
            out.push((tag, value, blob));
        }
    }
    if out.is_empty() {
        return Err(format!(
            "参数为空：回复 {} 字节，status {}，error {}，{}",
            reply.data.len(),
            reply.word(0) as i32,
            error,
            hex(&reply.data)
        ));
    }
    Ok(out)
}

/// `generateKey(vec<KeyParameter>)`：造一把 AES-GCM、可加密可解密的临时密钥，
/// 参数集里带 `APPLICATION_ID`，用来验证 `begin` 的参数集是否与 TA 的期望一致。
pub fn generate_key(handle: u64, app_id: &[u8]) -> Result<(Vec<u8>, i32), String> {
    let params = vec![
        hidl::Param::number(hidl::TAG_ALGORITHM, hidl::ALGORITHM_AES),
        hidl::Param::number(hidl::TAG_KEY_SIZE, 256),
        hidl::Param::number(hidl::TAG_PURPOSE, hidl::PURPOSE_ENCRYPT),
        hidl::Param::number(hidl::TAG_PURPOSE, hidl::PURPOSE_DECRYPT),
        // 只留 vold 造存储密钥时真给的三个：算法、长度、用途。
        // BLOCK_MODE / PADDING / DIGEST 是 *操作* 级参数，塞进 generateKey 会被 TA 判
        // 不支持（实测 -58，AOSP 错误表里 UNSUPPORTED_KDF 一类）。
        hidl::Param::bytes(hidl::TAG_APPLICATION_ID, app_id.to_vec()),
        hidl::Param::number(hidl::TAG_NO_AUTH_REQUIRED, 1),
    ];
    let mut parcel = hidl::generate_key_request(&params);
    let reply = transact_full(handle, hidl::GENERATE_KEY, &mut parcel)?;
    if std::env::args().any(|arg| arg.contains("dump")) {
        eprintln!(
            "generateKey 回执 {} 字节：{}",
            reply.data.len(),
            hex(&reply.data)
        );
        for (at, chunk) in &reply.children {
            eprintln!("  子 buffer {at:#x} 长 {}：{}", chunk.len(), hex(chunk));
        }
    }
    let error = reply.word(4) as i32;
    if error != 0 {
        return Err(format!(
            "generateKey 返回 ErrorCode {error}（status {}，回复 {} 字节，{}）",
            reply.word(0) as i32,
            reply.data.len(),
            hex(&reply.data)
        ));
    }
    let (pointer, count) =
        root_vec(&reply, 0).ok_or_else(|| format!("回执里没有 keyBlob：{}", hex(&reply.data)))?;
    let blob = match reply.at(pointer) {
        Some(chunk) => chunk.get(..count).unwrap_or(chunk).to_vec(),
        None => Vec::new(),
    };
    Ok((blob, error))
}

/// `begin` 的通用入口：purpose 由调用方给（解密是 `DECRYPT`），参数集在
/// `vold::beginParams` 那三条之外可以再叠 `extra`。
pub fn begin_with(
    handle: u64,
    purpose: u32,
    key_blob: &[u8],
    app_id: &[u8],
    extra: &[hidl::Param],
) -> Result<(u64, i32), String> {
    let mut params = vec![
        hidl::Param::number(hidl::TAG_BLOCK_MODE, hidl::MODE_GCM),
        hidl::Param::number(hidl::TAG_PADDING, hidl::PADDING_NONE),
        hidl::Param::number(hidl::TAG_MAC_LENGTH, hidl::MAC_BITS),
    ];
    if !app_id.is_empty() {
        params.push(hidl::Param::bytes(
            hidl::TAG_APPLICATION_ID,
            app_id.to_vec(),
        ));
    }
    params.extend_from_slice(extra);
    begin_with_params(handle, purpose, key_blob, &params)
}

/// `begin` 的最底层入口：参数集原样发出去，用来对比不同 tag 组合。
pub fn begin_with_params(
    handle: u64,
    purpose: u32,
    key_blob: &[u8],
    params: &[hidl::Param],
) -> Result<(u64, i32), String> {
    let mut parcel = hidl::Parcel::with_token(hidl::INTERFACE);
    parcel.word(purpose);
    parcel.bytes(key_blob);
    parcel.params(params);
    parcel.empty_auth_token();
    let reply = transact(handle, hidl::BEGIN, &mut parcel)?;
    let (error, operation) = read_begin(&reply)?;
    match operation {
        Some(operation) => Ok((operation, error)),
        None => Err(format!(
            "回复 {} 字节，形状不像 begin：{}",
            reply.len(),
            hex(&reply)
        )),
    }
}

/// `deleteKey(vec<uint8_t>)`：清理自造的临时密钥。
pub fn delete_key(handle: u64, key_blob: &[u8]) -> Result<i32, String> {
    let mut parcel = hidl::delete_key_request(key_blob);
    let reply = transact(handle, hidl::DELETE_KEY, &mut parcel)?;
    Ok(if reply.len() >= 8 {
        i32::from_le_bytes(reply[4..8].try_into().expect("刚查过长度"))
    } else {
        -1
    })
}

/// `getHardwareInfo`：问对面到底是哪个 TA。回复是
/// `[status][SecurityLevel u32][keymasterName][keymasterAuthorName]`，名字本体在外置
/// buffer 里；这里把整包原样带回去，调用方自己按字符串找。
pub fn hardware_info(handle: u64) -> Result<binder::Reply, String> {
    let mut parcel = hidl::Parcel::with_token(hidl::INTERFACE);
    transact_full(handle, hidl::GET_HARDWARE_INFO, &mut parcel)
}

/// 剥掉 keystore 的容器头。
///
/// vold 记在 `/metadata` 里的 `keymaster_key_blob` 前面有 8 字节 `pKMblob\0`；
/// HAL 的 `begin` / `exportKey` 只认裸 keymaster blob，带头上机会被 TA 判
/// `INVALID_KEY_BLOB`（-33）。这一点是设备上逐个字节比出来的：剥 8 字节后
/// 同一个 blob 立刻从 -33 变成参数级错误。
pub fn strip_container(blob: &[u8]) -> &[u8] {
    const HEAD: &[u8] = b"pKMblob\0";
    if blob.len() > HEAD.len() && blob.starts_with(HEAD) {
        &blob[HEAD.len()..]
    } else {
        blob
    }
}

/// `upgradeKey(blob, params)`：把旧格式的 blob 换成当前 TA 认的格式。
///
/// TWRP 里同一个 `keymaster_key_blob` 会回 `-62 KEY_REQUIRES_UPGRADE`（Android
/// 正常启动时不回），而 vold 的 `BeginKeystoreOp` 就是先写完
/// `keymaster_key_blob_upgraded` 再用新 blob 重试，所以这里给同一条路。
pub fn upgrade_key(handle: u64, key_blob: &[u8]) -> Result<Vec<u8>, String> {
    let mut parcel = hidl::upgrade_key_request(strip_container(key_blob), &[]);
    let reply = transact_full(handle, hidl::UPGRADE_KEY, &mut parcel)?;
    let code = reply.word(4) as i32;
    if code != 0 {
        return Err(format!(
            "upgradeKey 返回 ErrorCode {code}（{}）",
            zh_code(code)
        ));
    }
    let upgraded = take_output(&reply, 0);
    if upgraded.is_empty() {
        return Err(format!(
            "upgradeKey 说成功，却给了空 blob：{}",
            hex(&reply.data)
        ));
    }
    Ok(upgraded)
}

/// 解封，遇到 `KEY_REQUIRES_UPGRADE` 就升级一次再重试。
///
/// 返回明文和「升级后的 blob」（没升级时为 `None`），调用方把新 blob 落到
/// `keymaster_key_blob_upgraded`，下一次就不用再升级。
pub fn unseal_with_upgrade(
    handle: u64,
    key_blob: &[u8],
    app_id: &[u8],
    message: &[u8],
) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    match decrypt_with_keystore(handle, key_blob, app_id, message) {
        Ok(plain) => Ok((plain, None)),
        Err(why) if why.contains("ErrorCode -62") => {
            let upgraded = upgrade_key(handle, key_blob)?;
            let plain = decrypt_with_keystore(handle, &upgraded, app_id, message)?;
            Ok((plain, Some(upgraded)))
        }
        Err(why) => Err(why),
    }
}

/// 用 keymaster 解开 vold 的 `encrypted_key`。
///
/// 这就是 `MetadataCrypt.cpp` 的 `decryptWithKeystoreKey`：`encrypted_key` 是
/// `nonce(12) || 密文 || mac(16)`，begin 时把 nonce 和 `vold::beginParams`
/// 一起送进去，update 一次送 `密文 || mac`，finish 送空。返回的是 238 字节明文，
/// 也就是「包装好的存储密钥」blob。
pub fn decrypt_with_keystore(
    handle: u64,
    key_blob: &[u8],
    app_id: &[u8],
    message: &[u8],
) -> Result<Vec<u8>, String> {
    use hidl::{Param, TAG_APPLICATION_ID, TAG_BLOCK_MODE, TAG_MAC_LENGTH, TAG_NONCE, TAG_PADDING};
    if message.len() <= 12 + 16 {
        return Err(format!(
            "encrypted_key 只有 {} 字节，连 nonce 和 mac 都不够",
            message.len()
        ));
    }
    let (nonce, body) = message.split_at(12);
    let params = vec![
        Param::number(TAG_BLOCK_MODE, hidl::MODE_GCM),
        Param::number(TAG_PADDING, hidl::PADDING_NONE),
        Param::number(TAG_MAC_LENGTH, hidl::MAC_BITS),
        Param::bytes(TAG_APPLICATION_ID, app_id.to_vec()),
        Param::bytes(TAG_NONCE, nonce.to_vec()),
    ];
    let (operation, error) = begin_with_params(
        handle,
        hidl::PURPOSE_DECRYPT,
        strip_container(key_blob),
        &params,
    )?;
    if error != 0 {
        return Err(format!(
            "begin 返回 ErrorCode {error}（{}）",
            zh_code(error)
        ));
    }
    let mut parcel = hidl::update_request(operation, None, body);
    let reply = transact_full(handle, hidl::UPDATE, &mut parcel)?;
    let code = reply.word(4) as i32;
    let consumed = reply.word(8);
    if code != 0 {
        let _ = abort(handle, operation);
        return Err(format!(
            "update 返回 ErrorCode {code}（{}），已消费 {consumed} 字节",
            zh_code(code)
        ));
    }
    // GCM 解密时明文是 update 吐出来的：它在内部先扣下末尾 MAC_LENGTH 字节当
    // 标签，剩下的立刻解密返回；finish 只负责校验标签，output 自然是空的。
    let mut out = take_output(&reply, 1);
    let mut parcel = hidl::finish_request(operation, &[], &[]);
    let reply = transact_full(handle, hidl::FINISH, &mut parcel)?;
    let code = reply.word(4) as i32;
    if code != 0 {
        return Err(format!(
            "finish 返回 ErrorCode {code}（{}）：{}",
            zh_code(code),
            hex(&reply.data)
        ));
    }
    out.extend(take_output(&reply, 1));
    // finish 的回复是 `[status][error][outParams][output]`，两个 vec 各占一帧；
    if out.is_empty() {
        return Err("finish 之后没有拿到明文：update 和 finish 两边都是空的".to_string());
    }
    Ok(out)
}

/// 取回执里第 `index` 个根帧对应的 `vec<uint8_t>` 内容。
///
/// 返回空 `Vec` 表示这个字段本来就是空的（`finish` 的 `output` 就是），
/// 与「找不到」区分开：调用方按顺序拼接 update 与 finish 的输出。
pub fn take_output(reply: &binder::Reply, index: usize) -> Vec<u8> {
    let Some((pointer, count)) = root_vec(reply, index) else {
        return Vec::new();
    };
    if count == 0 {
        return Vec::new();
    }
    reply
        .at(pointer)
        .map(|chunk| chunk.get(..count).unwrap_or(chunk).to_vec())
        .unwrap_or_default()
}

/// `abort(OperationHandle)`：出错时把操作槽还回去。
pub fn abort(handle: u64, operation: u64) -> Result<i32, String> {
    let mut parcel = hidl::Parcel::with_token(hidl::INTERFACE);
    parcel.long(operation);
    let reply = transact(handle, hidl::ABORT, &mut parcel)?;
    Ok(if reply.len() >= 8 {
        i32::from_le_bytes(reply[4..8].try_into().expect("刚查过长度"))
    } else {
        -1
    })
}

/// `exportKey(RAW, blob, clientId, appData)`：把存储密钥换成内核要的裸密钥材料。
pub fn export_key(
    handle: u64,
    key_blob: &[u8],
    client_id: &[u8],
    app_data: &[u8],
) -> Result<Vec<u8>, String> {
    let mut parcel = hidl::export_key_request(
        hidl::KEY_FORMAT_RAW,
        strip_container(key_blob),
        client_id,
        app_data,
    );
    let reply = transact_full(handle, hidl::EXPORT_KEY, &mut parcel)?;
    let code = reply.word(4) as i32;
    if code != 0 {
        return Err(format!(
            "exportKey 返回 ErrorCode {code}（{}）",
            zh_code(code)
        ));
    }
    let (pointer, count) = root_vec(&reply, 0)
        .ok_or_else(|| format!("exportKey 回执里没有密钥材料：{}", hex(&reply.data)))?;
    Ok(reply
        .at(pointer)
        .map(|chunk| chunk.get(..count).unwrap_or(chunk).to_vec())
        .unwrap_or_default())
}

/// 把 keymaster 的错误码翻成人话，只覆盖这条链路上真会遇到的几个。
pub fn zh_code(code: i32) -> &'static str {
    match code {
        0 => "成功",
        -7 => "密钥不允许这个分组模式",
        -8 => "分组模式与密钥不符",
        -9 => "MAC 长度不被接受",
        -11 => "填充模式与密钥不符",
        -21 => "输入长度不对",
        -26 => "需要用户认证",
        -28 => "操作句柄无效",
        -30 => "校验失败",
        -33 => "密钥 blob 不对",
        -38 => "参数不合法",
        -51 => "缺 nonce",
        -52 => "nonce 不对",
        -53 => "缺 MAC 长度",
        -57 => "MAC 长度不合法",
        -62 => "密钥需要升级",
        _ => "未收录的错误码",
    }
}

/// 从回执的某个 `vec` 字段读出「元素指针 + 元素个数」。
///
/// 回执里该字段的位置上是一帧（40 字节对象帧顶掉了原来的指针字段），帧的 `buffer`
/// 指向的缓冲区里才是那对 `(ptr, count)` 头；真正的元素在 `ptr` 指向的缓冲区里。
/// 这是 HIDL 服务端把 `hidl_vec` 送回客户端时的固定形状，跟请求方向正好反过来。
pub fn read_vec(reply: &binder::Reply, at: usize) -> Option<(u64, usize)> {
    let head = reply.at(reply.long(at + 8))?;
    let pointer = u64::from_le_bytes(head.get(0..8)?.try_into().ok()?);
    let count = u64::from_le_bytes(head.get(8..16)?.try_into().ok()?) as usize;
    Some((pointer, count))
}

/// 回执里所有「根对象帧」在 `data` 里的偏移，按出现顺序。
///
/// 根帧 = `flags` 不带 `HAS_PARENT` 的 `BINDER_TYPE_PTR` 帧。`vec` 的元素数组、
/// 字符串的字符区、标量成员的内容都是带 parent 的子帧，会被跳过。帧与帧首尾
/// 相接、每帧 40 字节；起点要看回执头有多长（`finish` 是 8，`update` 多了
/// `inputConsumed` 是 16），所以先按 4 字节步长找第一个 `BINDER_TYPE_PTR`。
pub fn root_frames(reply: &binder::Reply) -> Vec<usize> {
    let mut roots = Vec::new();
    let mut at = 8;
    while at < 32 && reply.word(at) != hidl::TYPE_PTR {
        at += 4;
    }
    while at + 40 <= reply.data.len() {
        if reply.word(at) != hidl::TYPE_PTR {
            break;
        }
        if reply.word(at + 4) & 1 == 0 {
            roots.push(at);
        }
        at += 40;
    }
    roots
}

/// 读第 `index` 个根帧里的 `hidl_vec`，返回 `(元素地址, 元素个数)`。
pub fn root_vec(reply: &binder::Reply, index: usize) -> Option<(u64, usize)> {
    let at = *root_frames(reply).get(index)?;
    read_vec(reply, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_begin_reports_the_code() {
        let mut reply = vec![0u8; 32];
        reply[4..8].copy_from_slice(&(-33i32).to_le_bytes());
        reply[24..32].copy_from_slice(&7u64.to_le_bytes());
        let (error, handle) = read_begin(&reply).expect("status 是 0");
        assert_eq!(error, -33);
        assert_eq!(handle, Some(7));
    }

    #[test]
    fn a_status_that_is_not_zero_is_an_error() {
        let mut reply = vec![0u8; 32];
        reply[0..4].copy_from_slice(&(-2147483647i32).to_le_bytes());
        match read_begin(&reply) {
            Ok(_) => panic!("status 非 0 应当报错"),
            Err(message) => assert!(message.contains("status")),
        }
    }

    #[test]
    fn a_short_reply_is_rejected() {
        assert!(read_begin(&[0u8; 8]).is_err());
    }
}
