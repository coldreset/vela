//! HIDL 4.0 的 parcel 拼装：按 `docs/notes/hidl-wire.md` 里的字节规则手工写出
//! `IKeymasterDevice` 需要的请求体。
//!
//! 这里只做编码和解码，不碰驱动；把它当成"把结构体折成字节"的一层，好在主机上
//! 用单测盯住每一个偏移。binder 那一侧只负责把 `data`、`offsets`、`buffers`
//! 三段交给内核。
//!
//! 关键形状：hwbinder 的对象帧在 `data` 里**连续排列**，帧里的 `buffer` 字段指向
//! 载荷，载荷本身不占 `data` 流。读端读完一个帧就把读位置推到下一个帧（`DPOS` 只
//! 按帧前进 40 字节），所以载荷只能排在所有帧之后，靠 `buffer` 找回来。

/// `binder_buffer_object` 的长度。
pub const OBJECT_BYTES: usize = 40;
/// `BINDER_TYPE_PTR`，也就是 `B_PACK_CHARS('p', 't', '*', B_TYPE_LARGE)`。
pub const TYPE_PTR: u32 = 0x7074_2a85;
/// 子对象标志 `BINDER_BUFFER_FLAG_HAS_PARENT`。
pub const HAS_PARENT: u32 = 1;

/// `IKeymasterDevice@4.0` 的事务码：1-based，按 `.hal` 声明顺序。
pub const GET_HARDWARE_INFO: u32 = 1;
/// `getKeyCharacteristics`
pub const GET_CHARACTERISTICS: u32 = 9;
/// `begin`
pub const BEGIN: u32 = 16;
/// `update`
pub const UPDATE: u32 = 17;
/// `finish`
pub const FINISH: u32 = 18;

/// `abort(OperationHandle)`：把没走完的操作槽还回去。
pub const ABORT: u32 = 19;

/// `upgradeKey(vec<uint8_t> keyBlob, vec<KeyParameter> upgradeParams)`：
/// 旧格式的 blob（TA 回 `KEY_REQUIRES_UPGRADE` -62）用它换成当前版本。
pub const UPGRADE_KEY: u32 = 12;

/// `android.hardware.keymaster@4.0::IKeymasterDevice`
pub const INTERFACE: &str = "android.hardware.keymaster@4.0::IKeymasterDevice";

/// 一个 `KeyParameter` 的 tag 与载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    /// `keymaster_tag_t` 的 wire 值。
    pub tag: u32,
    /// 8 字节的 union 载荷；`BYTES` 类参数这里是 0。
    pub value: u64,
    /// `BYTES` 类参数的字节；其余为空。
    pub blob: Vec<u8>,
}

impl Param {
    /// 一个整数参数，值放在 union 里。
    pub fn number(tag: u32, value: u32) -> Self {
        Self {
            tag,
            value: u64::from(value),
            blob: Vec::new(),
        }
    }

    /// 一个字节串参数，值放在 blob 里。
    pub fn bytes(tag: u32, blob: Vec<u8>) -> Self {
        Self {
            tag,
            value: 0,
            blob,
        }
    }
}

/// `KeyPurpose::DECRYPT`
pub const PURPOSE_DECRYPT: u32 = 1;
/// `Tag::PURPOSE`
pub const TAG_PURPOSE: u32 = 0x2000_0001;
/// `IKeymasterDevice::generateKey` 的事务码（vtable 第 6 项）。
pub const GENERATE_KEY: u32 = 6;

/// `exportKey`：把带 `Tag::STORAGE_KEY` 的 blob 换成可直接喂给内核的密钥材料。
pub const EXPORT_KEY: u32 = 10;

/// `exportKey` 的第一参 `KeyFormat`：`RAW`（4.0 types.hal 里 `RAW = 3`）。
pub const KEY_FORMAT_RAW: u32 = 3;
/// `IKeymasterDevice::deleteKey` 的事务码。
pub const DELETE_KEY: u32 = 13;
/// `Tag::NO_AUTH_REQUIRED`（BOOL，503）：告诉 TA 这把密钥的操作不需要硬件认证令牌。
pub const TAG_NO_AUTH_REQUIRED: u32 = 0x7000_01f7;
/// `Tag::ALGORITHM`
pub const TAG_ALGORITHM: u32 = 0x1000_0002;
/// `Tag::KEY_SIZE`
pub const TAG_KEY_SIZE: u32 = 0x3000_0003;
/// `Algorithm::AES`
pub const ALGORITHM_AES: u32 = 32;
/// `KeyPurpose::ENCRYPT`
pub const PURPOSE_ENCRYPT: u32 = 0;
/// `PaddingMode::NONE` 之外，`PaddingMode::NONE` 已是 1，这里只补散列用的摘要值。
pub const DIGEST_NONE: u32 = 0;
/// `Tag::DIGEST`
pub const TAG_DIGEST: u32 = 0x2000_0005;

/// `Tag::BLOCK_MODE`
pub const TAG_BLOCK_MODE: u32 = 0x2000_0004;
/// `Tag::PADDING`
pub const TAG_PADDING: u32 = 0x2000_0006;
/// `PaddingMode::NONE`
pub const PADDING_NONE: u32 = 1;
/// `Tag::APPLICATION_ID`
pub const TAG_APPLICATION_ID: u32 = 0x9000_0259;
/// `Tag::NONCE`
pub const TAG_NONCE: u32 = 0x9000_03e9;
/// `Tag::OS_VERSION`（UINT，705）：密钥绑定的系统版本。
pub const TAG_OS_VERSION: u32 = 0x3000_02c1;
/// `Tag::OS_PATCHLEVEL`（UINT，706）：密钥绑定的安全补丁级别。
pub const TAG_OS_PATCHLEVEL: u32 = 0x3000_02c2;
/// `Tag::MIN_MAC_LENGTH`：`GcmModeMinMacLen` 用的就是它。
pub const TAG_MIN_MAC_LENGTH: u32 = 0x3000_0008;
/// `Tag::MAC_LENGTH`
pub const TAG_MAC_LENGTH: u32 = 0x3000_03eb;
/// `BlockMode::GCM`
pub const MODE_GCM: u32 = 32;
/// 128 位 MAC，也就是 16 字节 tag。
pub const MAC_BITS: u32 = 128;

/// 一个待回填的载荷：`buffer` 字段在 `data` 里的位置与要写进去的字节。
#[derive(Debug, Clone)]
struct Pending {
    /// 帧里 `buffer` 字段的偏移。
    field: usize,
    /// 载荷字节。
    bytes: Vec<u8>,
}

/// 一段待发送的 parcel：流、对象偏移表、外置 buffer 总长。
#[derive(Debug, Default, Clone)]
pub struct Parcel {
    /// 主数据流：令牌、内联标量、然后是一串连续的对象帧。
    pub data: Vec<u8>,
    /// 每个对象帧在 `data` 里的偏移，升序。
    pub offsets: Vec<u64>,
    /// 外置 buffer 的总字节数，每个按 8 字节向上取整。
    pub buffers: usize,
    /// 每个帧的载荷在 `data` 里的偏移，`prepare` 之后可用。
    pub places: Vec<usize>,
    /// 每个帧的载荷长度，`prepare` 之后可用。
    pub lengths: Vec<usize>,
    /// 还没落到 `data` 里的载荷。
    pending: Vec<Pending>,
}

impl Parcel {
    /// 从 interface token 开始：裸 ASCII + `\0`，补到 4 字节。
    ///
    /// 真机二分出来的唯一可接受写法：`libhwbinder` 的 `enforceInterface` 把令牌
    /// 当 C 字符串读，前面多一个 `u32(len+1)` 前缀会让它读错位置，事务被服务端
    /// 直接拒掉（`0x80000001`）。
    pub fn with_token(interface: &str) -> Self {
        let mut parcel = Parcel::default();
        parcel.data.extend_from_slice(interface.as_bytes());
        parcel.data.push(0);
        parcel.pad4();
        parcel
    }

    /// 令牌的候选写法，只给探测用。
    ///
    /// 1. `u32(len+1)` + ASCII + `\0`
    /// 3. UTF-16LE + `u32(units)` + UTF-16 `\0`
    /// 4. 裸 ASCII + `\0`（真机可用的那个）
    /// 5. `u32(1)` + ASCII + `\0`
    pub fn with_token_form(interface: &str, form: u8) -> Self {
        let mut parcel = Parcel::default();
        match form {
            3 => {
                let units: Vec<u8> = interface
                    .encode_utf16()
                    .flat_map(|unit| unit.to_le_bytes().to_vec())
                    .collect();
                parcel.word((units.len() / 2) as u32);
                parcel.data.extend_from_slice(&units);
                parcel.word(0);
            }
            4 => {
                parcel.data.extend_from_slice(interface.as_bytes());
                parcel.data.push(0);
            }
            5 => {
                parcel.word(1);
                parcel.data.extend_from_slice(interface.as_bytes());
                parcel.data.push(0);
            }
            _ => {
                parcel.word(interface.len() as u32 + 1);
                parcel.data.extend_from_slice(interface.as_bytes());
                parcel.data.push(0);
            }
        }
        parcel.pad4();
        parcel
    }

    fn pad4(&mut self) {
        while !self.data.len().is_multiple_of(4) {
            self.data.push(0);
        }
    }

    /// 一个 u32，裸拷贝。
    pub fn word(&mut self, value: u32) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    /// 一个 u64，裸拷贝；可以落在 4 mod 8。
    pub fn long(&mut self, value: u64) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    /// 写一个对象帧，载荷排队等 `prepare` 追到尾部。
    ///
    /// 返回帧在 `offsets` 里的下标，用来给子帧填 `parent`。
    fn frame(&mut self, payload: Vec<u8>, parent: Option<u32>, parent_offset: usize) -> u32 {
        let at = self.data.len();
        let index = self.offsets.len() as u32;
        let flags = if parent.is_some() { HAS_PARENT } else { 0 };
        self.offsets.push(at as u64);
        self.buffers += payload.len().next_multiple_of(8);
        self.pending.push(Pending {
            field: at + 8,
            bytes: payload.clone(),
        });
        // `struct binder_buffer_object`：type、flags、buffer、length、parent、
        // parent_offset，共 40 字节。`buffer` 先留 0，`prepare` 里回填真地址。
        self.data.extend_from_slice(&TYPE_PTR.to_le_bytes());
        self.data.extend_from_slice(&flags.to_le_bytes());
        self.data.extend_from_slice(&0u64.to_le_bytes());
        self.data
            .extend_from_slice(&(payload.len() as u64).to_le_bytes());
        self.data
            .extend_from_slice(&u64::from(parent.unwrap_or(0)).to_le_bytes());
        self.data
            .extend_from_slice(&(parent_offset as u64).to_le_bytes());
        debug_assert_eq!(self.data.len() - at, OBJECT_BYTES);
        index
    }

    /// 每个 buffer 对象的摘要：`(帧在 data 里的偏移, 长度, parent 序号, parent_offset)`。
    ///
    /// 出错时读端只会说"长度不对"，这里把发出去的对象原样列出来，好和读端的期望
    /// 逐条对照。
    pub fn objects(&self) -> Vec<(u64, u64, u64, u64)> {
        self.offsets
            .iter()
            .map(|at| {
                let at = *at as usize;
                let word = |field: usize| {
                    u64::from_le_bytes(
                        self.data[at + field..at + field + 8]
                            .try_into()
                            .expect("帧里这 8 字节一定在"),
                    )
                };
                (at as u64, word(16), word(24), word(32))
            })
            .collect()
    }

    /// 把载荷追到 `data` 尾部，再把每个帧的 `buffer` 填成真地址。
    ///
    /// 必须在 `data` 定稿之后、发 ioctl 之前调用：根对象的 `buffer` 是内核
    /// `copy_from_user` 的目标，不能是 0。
    pub fn prepare(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        let mut places = Vec::with_capacity(pending.len());
        for item in &pending {
            while !self.data.len().is_multiple_of(8) {
                self.data.push(0);
            }
            places.push(self.data.len());
            self.data.extend_from_slice(&item.bytes);
        }
        while !self.data.len().is_multiple_of(8) {
            self.data.push(0);
        }
        self.places = places.clone();
        self.lengths = pending.iter().map(|item| item.bytes.len()).collect();
        let base = self.data.as_ptr() as u64;
        for (item, place) in pending.iter().zip(places) {
            let address = base + place as u64;
            self.data[item.field..item.field + 8].copy_from_slice(&address.to_le_bytes());
        }
    }

    /// 第 `index` 个帧的载荷；`prepare` 之前是空的。
    pub fn payload(&self, index: usize) -> &[u8] {
        match (self.places.get(index), self.lengths.get(index)) {
            (Some(place), Some(length)) => &self.data[*place..*place + *length],
            _ => &[],
        }
    }

    /// 写一个 `hidl_string`：16 字节头 `{buffer, size}` 加字符区。
    ///
    /// 头里的长度是**字符串字节数**（不含结尾 `\0`）；字符区末尾补 `\0`。
    pub fn string(&mut self, value: &str) {
        let mut header = Vec::with_capacity(16);
        header.extend_from_slice(&0u64.to_le_bytes()); // 字符指针，由子帧修正
        header.extend_from_slice(&(value.len() as u64).to_le_bytes());
        let head = self.frame(header, None, 0);
        let mut chars = value.as_bytes().to_vec();
        chars.push(0);
        self.frame(chars, Some(head), 0);
    }

    /// 写一个 `vec<uint8_t>`。
    ///
    /// 空的时候**也要**写一个长度 0 的子对象：读端对每个 vec 都无条件读一次
    /// 内容 buffer（`readEmbeddedBuffer(count)`），少写一个它就会把我们后面
    /// 那个 16 字节的头当成内容，报 `Buffer length 16 does not match expected
    /// size 0`，然后整个参数流错位。
    pub fn bytes(&mut self, value: &[u8]) {
        let mut header = Vec::with_capacity(16);
        header.extend_from_slice(&0u64.to_le_bytes());
        header.extend_from_slice(&(value.len() as u64).to_le_bytes());
        let head = self.frame(header, None, 0);
        self.frame(value.to_vec(), Some(head), 0);
    }

    /// 写一个空的 `vec<KeyParameter>`：头 16 字节，元素数组为空。
    pub fn empty_params(&mut self) {
        let mut header = Vec::with_capacity(16);
        header.extend_from_slice(&0u64.to_le_bytes());
        header.extend_from_slice(&0u64.to_le_bytes());
        let head = self.frame(header, None, 0);
        self.frame(Vec::new(), Some(head), 0);
    }

    /// 写一个空的 `VerificationToken`。
    ///
    /// 布局（56 字节）：`challenge`(0) + `timestamp`(8) + `parametersVerified`
    /// (16) + `securityLevel`(32) + 4 字节填充 + `mac`(40)。两个 vec 都写长度
    /// 0 的子对象——早先这里只写 16 字节的头，服务端按 56 字节去读，报的正是
    /// `Buffer length 16 does not match expected size 56`。
    pub fn empty_verification_token(&mut self) {
        let head = self.frame(vec![0u8; 56], None, 0);
        self.frame(Vec::new(), Some(head), 16);
        self.frame(Vec::new(), Some(head), 40);
    }

    /// 写一个 `vec<KeyParameter>`。
    ///
    /// 元素在线上是 **32 字节**，与服务端 `sizeof(KeyParameter)` 一致：
    /// `tag`(4) + 对齐 4 + union 值(8) + `blob` 的 16 字节头。
    /// `blob` 头里指针在 **+16**、长度是 **u32 在 +24**——这两个偏移是从
    /// `libkeymaster4support` 的 `writeEmbeddedToParcel(KeyParameter)` 反汇编里
    /// 抠出来的（`adds x5, x3, #0x10` 与 `ldr w2, [x0, #0x18]`），不是猜的。
    /// 早先按 40 字节写，服务端按 `count * 32` 算长度，一差就整段拒收。
    pub fn params(&mut self, params: &[Param]) {
        const STRIDE: usize = 32;
        const BLOB_PTR: usize = 16;
        const BLOB_LEN: usize = 24;
        let mut elements = vec![0u8; params.len() * STRIDE];
        let mut blobs: Vec<(usize, Vec<u8>)> = Vec::new();
        for (index, param) in params.iter().enumerate() {
            let at = index * STRIDE;
            elements[at..at + 4].copy_from_slice(&param.tag.to_le_bytes());
            if param.blob.is_empty() {
                elements[at + 8..at + 16].copy_from_slice(&param.value.to_le_bytes());
            } else {
                let len = param.blob.len() as u32;
                elements[at + BLOB_LEN..at + BLOB_LEN + 4].copy_from_slice(&len.to_le_bytes());
            }
            // 每个元素**都**带着自己的子对象，数字元素给一个空对象：读端是
            // 无条件按顺序读一个子 buffer，少写一个后面全体错位，症状正是
            // `Buffer length N does not match expected size 0`。
            blobs.push((at + BLOB_PTR, param.blob.clone()));
        }
        let mut header = Vec::with_capacity(16);
        header.extend_from_slice(&0u64.to_le_bytes());
        header.extend_from_slice(&(params.len() as u64).to_le_bytes());
        let head = self.frame(header, None, 0);
        let array = self.frame(elements, Some(head), 0);
        for (offset, blob) in blobs {
            self.frame(blob, Some(array), offset);
        }
    }

    /// 写一个空的 `HardwareAuthToken`：全零 56 字节，MAC 为空。
    pub fn empty_auth_token(&mut self) {
        let head = self.frame(vec![0u8; 56], None, 0);
        self.frame(Vec::new(), Some(head), 40);
    }
}

/// `begin(KeyPurpose, vec<uint8_t> keyBlob, vec<KeyParameter> inParams, HardwareAuthToken)`
pub fn begin_request(key_blob: &[u8], app_id: &[u8]) -> Parcel {
    // 照抄 vold 的 `beginParams(appId)`：`GcmModeMacLen` 展开就是
    // BLOCK_MODE(GCM) + PADDING(NONE) + MAC_LENGTH(128)，再叠 APPLICATION_ID。
    // `PURPOSE` 不放这里：真机上带着它 begin 会被 TA 判 INVALID_ARGUMENT，
    // 而 AOSP 那边 purpose 是 begin 的第一个实参，不在 `inParams` 里。
    let mut params = vec![
        Param::number(TAG_BLOCK_MODE, MODE_GCM),
        Param::number(TAG_PADDING, PADDING_NONE),
        Param::number(TAG_MAC_LENGTH, MAC_BITS),
    ];
    if !app_id.is_empty() {
        params.push(Param::bytes(TAG_APPLICATION_ID, app_id.to_vec()));
    }
    begin_request_with(key_blob, &params)
}

/// `begin` 的通用形态：参数集由调用方给，`fbe-key params` 用它逐个试。
pub fn begin_request_with(key_blob: &[u8], params: &[Param]) -> Parcel {
    let mut parcel = Parcel::with_token(INTERFACE);
    parcel.word(PURPOSE_DECRYPT);
    parcel.bytes(key_blob);
    parcel.params(params);
    parcel.empty_auth_token();
    parcel
}

/// `update(OperationHandle, vec<KeyParameter>, vec<uint8_t> input, authToken, verificationToken)`
pub fn update_request(handle: u64, nonce: Option<&[u8]>, input: &[u8]) -> Parcel {
    let mut parcel = Parcel::with_token(INTERFACE);
    parcel.long(handle);
    match nonce {
        Some(nonce) => parcel.params(&[Param::bytes(TAG_NONCE, nonce.to_vec())]),
        None => parcel.params(&[]),
    }
    parcel.bytes(input);
    parcel.empty_auth_token();
    parcel.empty_verification_token();
    parcel
}

/// `generateKey(vec<KeyParameter> keyParams, ...)`：只带进去参数集，产出 blob。
pub fn generate_key_request(params: &[Param]) -> Parcel {
    let mut parcel = Parcel::with_token(INTERFACE);
    parcel.params(params);
    parcel
}

/// `deleteKey(vec<uint8_t> keyBlob)`
pub fn delete_key_request(key_blob: &[u8]) -> Parcel {
    let mut parcel = Parcel::with_token(INTERFACE);
    parcel.bytes(key_blob);
    parcel
}

/// `exportKey(KeyFormat, vec<uint8_t> keyBlob, vec<uint8_t> clientId, vec<uint8_t> appData)`
pub fn export_key_request(
    format: u32,
    key_blob: &[u8],
    client_id: &[u8],
    app_data: &[u8],
) -> Parcel {
    let mut parcel = Parcel::with_token(INTERFACE);
    parcel.word(format);
    parcel.bytes(key_blob);
    parcel.bytes(client_id);
    parcel.bytes(app_data);
    parcel
}

/// `upgradeKey(vec<uint8_t> keyBlob, vec<KeyParameter> upgradeParams)`
pub fn upgrade_key_request(key_blob: &[u8], params: &[Param]) -> Parcel {
    let mut parcel = Parcel::with_token(INTERFACE);
    parcel.bytes(key_blob);
    parcel.params(params);
    parcel
}

/// `finish(OperationHandle, vec<KeyParameter>, vec<uint8_t> input, vec<uint8_t> signature, ...)`
pub fn finish_request(handle: u64, input: &[u8], signature: &[u8]) -> Parcel {
    let mut parcel = Parcel::with_token(INTERFACE);
    parcel.long(handle);
    parcel.params(&[]);
    parcel.bytes(input);
    parcel.bytes(signature);
    parcel.empty_auth_token();
    parcel.empty_verification_token();
    parcel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_ascii_nul_and_padded_to_four() {
        let parcel = Parcel::with_token(INTERFACE);
        assert_eq!(parcel.data.len() % 4, 0);
        assert_eq!(parcel.data.len(), 52);
        assert_eq!(parcel.data[INTERFACE.len()], 0);
        assert!(parcel.offsets.is_empty());
    }

    #[test]
    fn frames_are_forty_bytes_and_back_to_back() {
        let mut parcel = begin_request(&[1, 2, 3], &[9u8; 64]);
        parcel.prepare();
        for window in parcel.offsets.windows(2) {
            assert_eq!(window[1] - window[0], OBJECT_BYTES as u64);
        }
        for offset in &parcel.offsets {
            let at = *offset as usize;
            assert_eq!(&parcel.data[at..at + 4], &TYPE_PTR.to_le_bytes());
        }
    }

    #[test]
    fn payloads_sit_after_every_frame() {
        let mut parcel = begin_request(&[1, 2, 3], &[9u8; 64]);
        parcel.prepare();
        let last = *parcel.offsets.last().expect("至少有一个帧");
        for place in &parcel.places {
            assert!(*place as u64 >= last + OBJECT_BYTES as u64);
        }
    }

    #[test]
    fn a_parameter_is_thirty_two_bytes_with_no_discriminator() {
        let mut parcel = begin_request(&[1, 2, 3], &[]);
        parcel.prepare();
        // 帧 0／1＝keyBlob 头与空字节区，2＝参数表头，3＝元素数组。
        let array = parcel.payload(3);
        let tag = u32::from_le_bytes(array[0..4].try_into().unwrap());
        assert_eq!(tag, TAG_BLOCK_MODE);
        let value = u64::from_le_bytes(array[8..16].try_into().unwrap());
        assert_eq!(value, u64::from(MODE_GCM));
    }

    #[test]
    fn a_child_frame_names_its_parent_index() {
        let mut parcel = begin_request(&[7u8; 8], &[3u8; 64]);
        parcel.prepare();
        for (index, offset) in parcel.offsets.iter().enumerate() {
            let at = *offset as usize + 24;
            let parent = u64::from_le_bytes(parcel.data[at..at + 8].try_into().unwrap());
            assert!(parent < index as u64 || parent == 0);
        }
    }

    #[test]
    fn every_parameter_carries_its_own_child_object() {
        let mut parcel = begin_request(&[0x11u8; 8], &[0xaau8; 64]);
        parcel.prepare();
        // 帧 0／1＝keyBlob，2＝参数表头，3＝元素数组，4／5／6＝三个数字元素的空子对象，
        // 7＝APPLICATION_ID 的 blob。读端每个元素都按顺序读一个子对象。
        for index in 4..=6 {
            assert!(parcel.payload(index).is_empty(), "帧 {index} 应为空子对象");
        }
        let app = parcel.payload(7);
        assert_eq!(&app[..64], &[0xaau8; 64]);
        let elements = parcel.payload(3);
        assert_eq!(elements.len(), 4 * 32);
        let len = u32::from_le_bytes(elements[96 + 24..96 + 28].try_into().unwrap());
        assert_eq!(len, 64);
    }

    #[test]
    fn a_string_keeps_its_characters_in_their_own_frame() {
        const NAME: &str = "android.hidl.manager@1.0::IServiceManager/default";
        let mut parcel = Parcel::with_token("x");
        parcel.string(NAME);
        parcel.prepare();
        assert_eq!(parcel.offsets.len(), 2);
        let header = parcel.payload(0);
        assert_eq!(
            u64::from_le_bytes(header[8..16].try_into().unwrap()),
            NAME.len() as u64
        );
        let chars = parcel.payload(1);
        assert_eq!(&chars[..NAME.len()], NAME.as_bytes());
        assert_eq!(chars[NAME.len()], 0);
    }

    #[test]
    fn an_empty_vec_still_writes_an_object() {
        let mut parcel = finish_request(1, &[], &[]);
        parcel.prepare();
        assert!(parcel.data.len() > 60);
        assert_eq!(parcel.data.len() % 8, 0);
    }

    #[test]
    fn an_operation_handle_may_sit_at_four_mod_eight() {
        let parcel = update_request(0x1122_3344_5566_7788, None, &[1]);
        let at = 52;
        let handle = u64::from_le_bytes(parcel.data[at..at + 8].try_into().unwrap());
        assert_eq!(handle, 0x1122_3344_5566_7788);
    }
}
