# Vela · 帆座：项目交接文档

> **2026-12-09**：`crates/vela-preview` 与 `crates/vela-film` 已移除。前者留下的输出在
> [`docs/index.html`](index.html)（画册：中 / 英 / 动效 / 光标 / 标志），下面提到它们的地方是历史记录。
> 宣传片暂缺，重做时用同一套页面截图 + ffmpeg 合成即可。
>
> 浏览器里看界面：[画册](index.html)（真实渲染图）或 [互动版](live/index.html)（能点，数据是样例）。
> 但它**不是**模拟器：真值仍然只在手机上说，办法是用 `tools/pack-recovery.py` 打包后 `fastboot boot`。


> 一份从零开始的 Android 恢复环境（recovery），先做界面，后做写入，最后上真机。
> 本文件写给"接手这个仓库的人"：读完你能知道它是什么、哪些是真的、哪些是模拟、
> 怎么跑、怎么改、以及下一步该做什么。

- 语言 / 许可：Rust · MIT（见 `LICENSE`）
- 代码量：约 12,500 行 Rust，10 个 crate，32 个提交
- 当前提交：`af7e67d port: the same renderer runs on the phone (aarch64-musl, no NDK)`
- 测试：103 个（`cargo test --workspace` 全绿）
- 文档：`README.md`（介绍）、`docs/roadmap.md`（路线）、本文件（交接）

---

## 1. 三十秒版

我们做了一个**恢复环境**，它最终要在手机开机时替代 Android 起来，用音量键操作，屏幕上显示设备真实状态。

现在做到哪一步：

| 层 | 状态 | 说明 |
|---|---|---|
| 界面（11 页，中英双语） | ✅ 完成 | 同一份 Rust 代码，能出 PNG、能跑浏览器、能在手机上算出像素 |
| 交互状态机（焦点、页面、动作、模拟下载/写入） | ✅ 完成 | 键盘/鼠标/音量键共用一套 `Act` |
| 宿主侧工具（识别包、预演计划、诊断、配方、下载、自更新） | ✅ 完成 | `vela` CLI；定向测试共 281 个全绿 |
| 写入器（备份 → 写 → 失败回滚） | ✅ 文件/块设备后端 + 落盘备份 | 真机 dtbo_b / boot_b 物理分区全部验证；mars 真实 extents 的多逻辑分区文件写入/回滚已验；整包 OTA 未验证 |
| 屏幕输出（DRM/KMS） | ✅ stock + root 域实测 | 1440×3200、88 帧、7 个输入设备、正常交还；已做成 root 模块 |
| 安装页真实扫描/预演 | ✅ 只读真机验证 | 扫 `/data/vela/in`、识别格式/大小/SHA、按真实设备出计划；执行按钮明确“只读预演 · 不写入” |
| 打包成可启动镜像（ramdisk） | 🟡 只读分析完成，未继续刷入 | `fastboot boot` 不用改过的 boot ramdisk；`vendor_boot` 只有模块/fstab、没有 init；自定义 PID1 在 GKI 机上等不到 DRM |
| 真机刷写（fastboot flash） | 🟡 只在非活动槽做过可回滚实验 | dtbo_b / boot_b 写入与恢复通过；自定义 vela5 刷 boot_b 曾 bootloop，已用 stock 备份恢复 |

---

## 2. 三个"真"，先说清楚

这个项目最容易骗人的地方是"看起来能跑"。所以先立规矩：

**真 1：渲染是真的。** `vela-ui` 是纯软件渲染器（tiny-skia + fontdue），同一份代码在
x86 主机、浏览器 wasm、手机 aarch64 上算出的像素几乎完全相同（实测 2,592,000 像素里
**1 个像素差 1 级**，libm 舍入差异）。所以预览图不是"效果图"，是渲染结果。

**真 2：诊断和计划是真的。** `vela-host` 会真的解析 `payload.bin`（AOSP
`update_metadata.proto` 布局）、真的算 sha256、真的按"super 预算逐步扣减"判断放不放得下、
真的从 `fixtures/mars.toml`（用 adb 从这台手机上量出来的）算出结论。

**假（明确是模拟）：** 只有预览/wasm 里的"写入进度"和"下载进度"是状态机在动（`App::tick` 的 9 秒
计时器与下载模拟）；手机上真实写入的进度由 `probe::apply_progress()` 喂进来，计时器在
`st.apply_running` 期间不推进，写失败时也不会再弹"写入完成"。写入器 `apply` 已经能写内存盘、镜像文件或
`/dev/block/by-name/*`，并把原块流式备份到 `--backup-dir`。真机上目前只验证了
`dtbo_b` 的 4 KiB 尾部、完整 24 MiB、4 KiB 测试包流水线，以及 `boot_b` 的 4 KiB 与完整 192 MiB
写入/恢复（写前先做 192 MiB 完整备份）；整包 OTA 写入还没有做。

---

## 3. 仓库结构

```
vela/
├─ crates/
│  ├─ vela-core      数据模型：State / tokens / i18n（Txt）/ 页面状态
│  ├─ vela-ui        渲染器：Canvas、字体、图标、logo、主题、11 个 screen
│  ├─ vela-app       状态机：App、Act、Key、焦点、toast、tick
│  ├─ vela-io        设备边界：BlockDevice / FrameSink trait + 内存实现
│  ├─ vela-host      宿主能力：设备/包/计划/诊断/配方/下载/自更新
│  ├─ vela-cli       `vela` 命令（11 个子命令）
│  └─ vela-drm       真机屏幕：DRM/KMS + evdev（新，被 SELinux 挡住）
├─ assets/
│  ├─ brand/         README 用的横幅与社交预览图
│  ├─ preview/       README 里的 11 页截图
│  └─ fonts/         JetBrains Mono（西）；中文用系统字体或自备 MiSans，不入库
├─ fixtures/         设备描述、配方、样例 payload、发布清单
├─ docs/             index.html 互动预览（app.css / app.js 就在 docs/ 下）+ 路线图 + 本文件
└─ tools/            打包/解包/探测/像素比对脚本（见第 12 节）
```

**依赖原则：** 渲染链只有 `tiny-skia` / `fontdue` / `ttf-parser` / `png`，全是纯 Rust；
`libc` 只给 `vela-drm` 用。没有 C 库依赖，所以能编成静态二进制、能编成 wasm、不需要 NDK。

---

## 4. 界面：11 页，逐页说明

统一规格：**360×800 dp**，边距 16，卡片圆角 22，深色仪表盘风格（底 `#07080B`），
中英双语（`Txt` 同时存两种文案，`Lang::Zh/En` 选）。

| # | id | 中文 | 英文 | 这页干什么 |
|---|---|---|---|---|
| 01 | `home` | 系统状态 | System status | 设备主卡（型号/SOC/固件/槽位/电量/温度/存储/温度曲线）+ 4 个快捷入口 + 控制台实时段 |
| 02 | `install` | 安装系统 | Install system | 本地包真实扫描（`/data/vela/in`）、格式/大小/SHA、按真实设备出预演；逻辑分区预演吃真实 `lpdump` extent；可写性由统一的 `apply_gate` 判定：非活动槽物理分区、非 VABC 设备的 super 原地回填、`payload.bin` 多分区，拒绝时给出具体原因 |
| 03 | `progress` | 正在安装 | Installing | 环形进度（每帧重绘）、速度/剩余/分区计数、`install.log` 实时日志 |
| 04 | `transfer` | 传输 | Transfer | Wi-Fi 读真实状态（SSID/IP/信号）；下载队列是真的：加链接（屏幕键盘）、开始/暂停/取消、续传 `.part`、sha256 通过才能进安装；ADB 接收卡读 `init.svc.adbd`，点按跳到工具箱的 USB 浮层去真的启动；四条下载规则 |
| 05 | `boot` | 启动管理 | Boot systems | 真实两系统卡片（官方 slot / DSU 访客）；点卡片 = 设为下次启动，`切换系统` 两次点击确认后真的排队重启（DSU → `gsi_tool enable` 单次启动，原厂 → `gsi_tool disable`），只读状态日志 |
| 06 | `storage` | DSU 访客 | DSU guest | 只读显示 DSU 状态、独立 userdata、`/data` 空闲；停用/启用重启/擦除（二次确认）；无访客且有 `/data/vela/in/*.img[.gz]` 时显示“安装 GSI”，后台 `gsi_tool install` + 日志/状态轮询 |
| 07 | `tools` | 工具箱 | Toolbox | 8 个瓦片：备份与恢复（分区镜像 + SHA-256 校验写回）/文件管理（只读浏览）/终端（屏幕键盘 + 真机 shell）/USB 连接（ADB·MTP 模式真实切换 + 回读校验）/FBE 诊断/分区修复（只读检查 → 二次确认才写盘）/内核日志；连接卡三行：ADB 与 MTP 打开 USB 浮层，Wi-Fi 读真实状态 |
| 08 | `settings` | 设置 | Settings | 语言切换、时区、**无线网络页**（扫描 / 选网 / 输密码 / 连接 / 忘记，缺件时明说缺什么）、重启设备 + 设备只读信息 |
| 09 | `triage` | 诊断台 | Triage | 只读诊断：结论卡 + 启动链（boot→init_boot→vbmeta→verity→system）+ 发现（最多 3 条 + "其余 N 项正常"）+ 导出报告 |
| 10 | `timeline` | 变更记录 | Change ledger | 回滚池真实可回滚（`/data/vela/backup` 里的原块备份，两次点击写回）+ 改动流水读 `/data/vela/ledger.log`（每次写入/恢复/回滚/修复一行，最新在前，只画放得下的行数） |
| 11 | `plan` | 写入预演 | Write plan | **先看后做**：逐分区写什么/多大/可不可回滚、风险条（够/紧/放不下/增量包/缺分区）、原块备份、预估耗时、确认执行（不可行时按钮是死的） |

### 页面之间的真实链路

- `home` 快捷卡 → 安装 / 启动 / 备份与恢复 / 终端：后两张直接打开工具页对应的浮层（`Act::Tool(0)` / `Act::Tool(2)`），副标题写实测状态（`/data` 是否可用、有没有 shell），不再是"未接入"
- `boot` 的 DSU 卡片 → `storage`（只读详情）
- `install` 开始安装 → `plan` →（可选）→ `progress` → 完成 toast
- `transfer` 下载完成 → 进入安装 → `install`（该包已选中，并带"下载已校验"标记）
- `boot` 点系统卡 = 设为下次启动（当前系统会拒绝并提示）；`切换系统` = 两次点击确认后排队
  `SystemCmd::DsuBootOnce`（目标是 DSU 访客）或 `SystemCmd::BootStock`（目标是原厂），手机侧执行并重启；
  没有 DSU 访客、目标是文件型系统、或不在手机上（预览/wasm）时明确拒绝。离开该页会丢掉待确认状态
- `triage` / `timeline` / `plan` 是子页，底部导航不点亮任何 tab（`usize::MAX`）

### 工具页的八个浮层（都挂在 `tools` 上，`goto()` 离开工具页时自动关掉）

- **文件浏览**：`show_files`，只读；`/data/vela/backup` 与 `/` 起点，点目录进入、点文件只报大小。
- **内核日志**：`show_kernel_log`，`dmesg` 尾部 24 行，点任意处关闭。
- **终端**：`show_terminal`，屏幕键盘（`vela-ui/src/keyboard.rs`，键序 == `Act::TermKey` 下标）+
  真机 shell（`probe::shell_path()` 依次找 busybox/sh/toybox）；命令走 `spawn_shell`/`poll_shell`，
  输出最多留 200 行，宿主预览只会提示"仅在手机上执行"。
- **分区修复**：`show_fsck`，`probe::fsck_targets()` 只读扫 `/dev/block/by-name` 与 `/dev/block/mapper`
  的头部魔数（ext4/f2fs）并对 `/proc/mounts` 判已挂载；**已挂载一律拒绝**（检查和修复都不行）。
  「只读检查」= `e2fsck -fn` / `fsck.f2fs -n`；「修复」要点两次才发 `e2fsck -fy` / `fsck.f2fs -f -a`，
  且手机侧再查一遍是否挂载、路径必须是 `/dev/block/…`。找不到对应检查器时把原因写进 `fsck_error`。
- **备份与恢复**：`show_backup`，两个页签（备份分区 / 恢复备份）+ 分页（`BACKUP_PAGE = 7` 行）。
  - 备份：`probe::backup_parts()` 列出分区并标 `已挂载` / `放不下`（`/data` 剩余空间 − 64 MiB 余量）；
    `spawn_backup` 流式写 `/data/vela/backup/<part>.img.part` → `fsync` → 写 `<part>.sha256` → 原子改名，
    边写边算 SHA-256（`vela_host::sha256`），进度走 `backup_progress()`。
  - 恢复：`probe::backup_files()` 只认 `<part>.img` 且必须带 `.sha256`；`spawn_restore` **先整文件校验
    SHA-256，校验通过才打开块设备写**，镜像比分区大就拒绝。已挂载的分区两边都拒绝。
  - 界面层：备份一次点击即可（只读源），恢复要点两次；没有校验文件的镜像连"确认"都不会进入，
    直接报原因。`/data` 没解密挂载时整个功能拒绝。
- **USB 连接**：`show_usb`，ADB 瓦片、MTP/USB 瓦片和连接卡两行都打开它。`probe::usb_info()`
  从 `/sys/class/android_usb/android0/functions` 或 `/config/usb_gadget/g1/functions` 读出
  这台手机真正支持的功能，只提供能组合的模式（`none` / `adb` / `mtp` / `mtp,adb` …），
  并把光标停在当前模式上。`spawn_usb(mode)` 先 `setprop sys.usb.config`，legacy sysfs 存在时
  直接写 `functions` 并重新 `enable`，再按模式 `ctl.start`/`ctl.stop adbd`；等 1.5 秒后
  **回读 `sys.usb.state` 和 `init.svc.adbd`**，与请求不一致就报"没有生效"，不会假装成功。
  `init_has_service("adbd")` 决定有没有 adbd 服务；没有时如实写进输出行。
- **FBE 解密**：`show_fbe`，只读展示 `vela_host::fbe` 的报告（`fbe_lines` 逐行 + `fbe_error`）。
  真正的解密发生在 `vela-drm` 启动时的一次 `fbe::open_data(Stage::Map)`，结果写进 `data_mounted` /
  `fbe_lines` / `fbe_error`；面板本身不触发任何操作，所以点开只会看到"开机时试过什么、卡在哪一层"。
  链路与三次真机结论见 [`docs/notes/fbe-data-key.md`](notes/fbe-data-key.md)。
- **存储概览**：`show_storage`，点开即扫一次（`app.take_storage_scan()` → `vela_host::storage::scan()`），
  「重新扫描」按钮再扫。数据来源：`/proc/mounts`（按设备路径**末段**匹配，因为 by-name 是指向真实节点的
  符号链接）、`/sys/class/block/<base>/size`（512 字节扇区）、`/sys/block/dm-*/dm/name` 给逻辑卷命名、
  `/dev/block/by-name` 列物理分区（`ALIGN_TO_*` 对齐占位跳过），已用容量走 `statvfs` 的
  `f_blocks - f_bfree`。排序：数据卷 → 逻辑卷 → 分区，**组内已挂载的排前面**再按名字，因为面板只画得下
  `12` 行，标题写 `已显示 / 总数`。

### 变更记录页的回滚池（`timeline`）

- 池子从哪来：`vela-host/src/apply.rs` 写原块时，除了 `<part>.bak` 还会写一个 `<part>.meta`
  边车（`disk=` / `offset=` / `len=` / `sha256=`，摘要算的是**原块**的字节）。备份与恢复浮层
  产出的 `<part>.img` 则带 `.sha256`。两边都进同一个池子。
- `probe::rollback_pool()` 扫 `/data/vela/backup`：`.bak` 必须有 `.meta` 且 `len` 等于文件实际大小，
  否则不列出；`.img` 读同名 `.sha256`。
- 写回：`spawn_rollback(disk, offset, len, path, sha256)` → `rollback_region` 依次拒绝
  设备不存在、设备已挂载、摘要不符、`offset+len` 超出设备大小；**摘要是在打开设备写之前校验的**。
- 界面：分页 `ROLLBACK_PAGE = 6` 行，标签显示「可回滚 / 无校验 / 再点一次」；没有摘要的条目
  连武装都不进，直接报原因。

### 改动流水（`timeline` 下半页）

- 手机侧每完成一次写盘就往 `/data/vela/ledger.log` 追加一行（tab 分隔）：
  `时间 \t 动作 \t 来源 \t 目标 \t 字节 \t 摘要 \t 是否可回滚`。格式与解析都在
  `vela-core/src/ledger.rs`（`ledger_line` / `parse_ledger_line`），所以宿主能单测、手机只负责追加。
- 动作与来源在文件里是**语言无关的键**（`write_image` / `restore` / `rollback` / `fsck_repair` /
  `dsu_install` / `dsu_wipe`；`local` / `backup` / `tool` / `dsu`），文案在 core 里，旧的行也读得懂；
  未知键原样显示，不谎报成"未知"。
- 写盘的一方：`apply_raw_package`（可回滚 = 这次有没有落原块备份）、`restore`、`rollback_region`、
  fsck 修复（成功才记）、DSU 擦除（同步）与 DSU 安装（后台跑完、退出码为 0 时由 `dsu_ledger_poll` 记）。
  追加是尽力而为：`/data` 不在或写满不会把一次已经落盘的写入变成失败。
- 读回：进入变更记录页、回滚/恢复/修复/写入结束时都会重读；最新在前，最多 50 条，
  页面上只画放得下的行数，其余写明"全文在 /data/vela/ledger.log"（文件浏览浮层能直接看）。

### 视觉语言（改样式先看这里）

- 颜色：`vela-core/src/tokens.rs`。薄荷绿 `MINT #3BE3A8` = 正常/可执行，
  琥珀 `AMBER #FFB44D` = 需要注意，红 `RED #FF6B6B` = 阻止/失败，青 `CYAN #56C8FF` = 信息。
  **三重复合编码**：颜色 + 图标 + 文字，色盲也能读。
- 字体：中文 MiSans（Regular/Medium/Semibold），西文与数字 JetBrains Mono（等宽，遥测感）。
  `crates/vela-ui/src/fonts.rs` 负责加载；缺字自动回退到 MiSans（`has_glyph`）。
- 图标：`crates/vela-ui/src/icons.rs`，全部在 0..1 单位格里手写路径，没有图标字体。
- Logo：`crates/vela-ui/src/logo.rs`，6 个方案，`CURRENT = Mark::Sail`（双帆：亮面 + 暗面 + 船底缺口）。
  换一套只改这一行，状态栏/图标/海报/宣传片全跟着换。
- 网格：8pt 节奏；所有尺寸都是 dp，`Canvas` 内部乘 `scale`。

---

## 5. 状态机（`crates/vela-app`）

```
App { st: State, lang: Lang, page: &'static str, install: Option<f32>, verify_ms: f32, export: Option<String> }
```

- **输入**：`Key::{Up,Down,Left,Right,Enter,Lang}`。鼠标点击 → `App::tap(x, y)` 命中 `Hit`；
  键盘/音量键 → `App::key()` 走同一套 `Act`。**焦点模型就是真机音量键模型**（`st.focus` 索引 `hits()`）。
- **动作**：`Act::{Go, SetSource, SetPackage, ToggleVerify, ToggleReboot, StartInstall, RunPlan, SelectSystem,
  SwitchSystem, Rollback, Tool, Setting, ToggleLang, Export, Note, NudgeRootfs, SetRootfsFrac, ApplyRootfs,
  StartFetch, PauseFetch, DropFetch, OpenFetched, TermKey, TermSubmit, CloseTerminal, FsckSelect, FsckCheck,
  FsckRepair, CloseFsck, BackupTab, BackupSelect, BackupPage, BackupRun, CloseBackup,
  UsbSelect, UsbApply, CloseUsb, OpenUsb, RollbackPage,
  CloseStorage, StorageScan, OpenPower, ClosePower, Power}`。
- **时间**：`App::tick(ms)` 推进下载/写入模拟，递减 toast TTL。
- **导出**：`Act::Export` 生成 Markdown 计划（`live::plan_markdown`），wasm 侧 `vela_take_export()` 交给 JS 触发下载。
- **拒绝要带理由**：任何"不能做"都变成 toast，而且说明为什么（例如增量包：`增量包要旧镜像才能重建，先用完整包`）。
- **二次确认只有一处**：写分区与 `fsck -y` 这类不可逆动作要点两次。重启类（`Act::Power`）一击即发——
  重启随时能按电源键回来，为它加一次确认只会让人觉得软件在挡路。`Act::Power` 在宿主上不排队命令，
  面板留着不动，只弹一条说明。

**AI/接手者注意：** 改界面时只碰 `vela-ui/src/screens/*`；改行为只碰 `vela-app/src/lib.rs`；
改数据只碰 `vela-core/src/state.rs`；**不要让 screen 直接算业务**——它们只读 `State`。

---

## 6. 数据模型（`crates/vela-core/src/state.rs`）

| 类型 | 用途 |
|---|---|
| `State` | 一帧界面需要的全部：设备、电量、槽位、包、系统、计划、诊断、流水、检查点、下载、Wi-Fi、焦点、toast… |
| `Package` | 包（名字/类型/大小/是否校验/备注），`is_delta()` 从备注判增量 |
| `Source` | 安装来源（id + 中英文标签 + 提示 + 包列表），共 6 个 |
| `System` | 已装系统（名字/副标题/大小/徽章/备注/等级/是否当前/槽位/是否文件型） |
| `PlanRisk` | `Ok / Tight / NoSpace / Missing / Delta / NoDataSpace`，`blocked()` 决定主按钮是否可点 |
| `PlanStep` | 一步写入（分区、动作、字节、等级、备注、是否可回滚） |
| `TriageCheck` / `Change` / `Checkpoint` / `ChainLink` | 诊断发现 / 改动流水（字段全是 owned，由手机从 `ledger.log` 读回）/ 检查点 / 启动链 |
| `RollbackEntry` | 回滚池一行（名字/盘/偏移/长度/备份路径/sha256/是否整分区镜像） |
| `Fetch` / `FetchState` / `Wifi` | 下载队列与网络状态 |
| `RecipeFile` | 配方文件（名字/路径/步数/是否签名/摘要） |
| `Txt` / `Lang` | 双语字符串（`Cow<'static, str>`，静态与运行时字符串都能装） |

**数据从哪来：** 不是写死在界面里。`crates/vela-app/src/live.rs` 在启动、切来源、换包、切系统、
改大小时调用 `refresh(&mut State)`，用 `vela-host` 从 `fixtures/*.toml` 真的算一遍，再写回 `State`。
所以"界面数字"和 `vela` CLI 的数字永远一致——这份 fixture 是编译进二进制的（`include_str!`）。

---

## 7. 宿主侧能力（`crates/vela-host`）

| 模块 | 能力 | 关键点 |
|---|---|---|
| `device.rs` | 解析设备描述（`key = value` + `[partition name]`） | 支持 `ab`、`virtual_ab`、`avb`、`fbe`、`super_free`、`data_free`、逻辑分区 |
| `sha256.rs` | 流式 SHA-256 | 自己实现，无依赖 |
| `proto.rs` / `payload.rs` | 解析 `payload.bin` | 按 AOSP 真实字段号（见下），能流式读出分区数据 |
| `package.rs` | 识别格式（payload/sparse/boot/ext4/erofs/f2fs/zip/tar.gz/tar.zst/raw/vbmeta） | `vbmeta` 会解析 AVB0 头，读出 flags |
| `plan.rs` | 生成写入计划 + 空间/风险判断 | **super 是共享预算，逐步扣减**（不是逐分区独立比较） |
| `lp.rs` | 解析 `lpdump` 的 liblp 视图 | 逻辑分区、extent、`super` 内物理 offset；VABC 空 extent 识别 |
| `triage.rs` | 6 条只读规则，每条带证据 | `super_space / avb / bootcount / fbe / slots / package` |
| `recipe.rs` | 解析 `recipe.toml`（手写 TOML 子集） | 6 个动作：`require/backup/write/erase/set_slot/reboot`；**未知行报错带行号，绝不静默忽略** |
| `apply.rs` | 真正执行计划（备份 → 写 → 校验 → 失败回滚） | 支持内存盘、镜像文件和 `/dev/block`；原块流式写入 `--backup-dir` 并写 `.meta` 边车（盘/偏移/长度/原块 sha256）；失败按"最新优先"回滚；`plan.blocking()` 一个字节都不写 |
| `fetch.rs` | 断点续传下载 + sha256 | 分块（默认 64 MiB），服务器忽略 Range 会报错而不是写错 |
| `release.rs` | 解析发布清单、比较版本、自更新 | `is_newer()` 数字段比较，支持 `v` 前缀 |

**payload 字段号（踩过坑，记下来）：**

```
PartitionUpdate:      1 name       7 old_partition_info（增量标记）
                      8 new_partition_info（内层 1 = size）   9 InstallOperation[]
InstallOperation:     1 type       2 data_offset   3 data_length   6 dst_extents[]
dst_extent:           1 start      2 len
```

> 曾经把 7/8 弄反，导致一个正常包被识别成"增量包"并被拒绝。**字段号不对，结论就会反。**

---

## 8. CLI（`crates/vela-cli`）

```powershell
vela inspect <package>                 # 这是什么文件？会写什么？
vela plan    <package> [--slot N] [--lpdump FILE]   # 有序步骤、空间检查、逻辑分区 offset
vela apply   <package> [--slot N] [--fail-at BYTES] [--lpdump FILE] [--disk-dir DIR | --real --yes] [--backup-dir DIR]
vela disk-test dtbo_b --yes [--full] [--backup-dir DIR]   # real write: tail 4 KiB or whole partition, then restore
vela make-part <file> --part <name> --size <bytes>        # one-partition test payload
vela restore <partition> --from <backup> --yes            # write a backup file back to a block device
vela triage  [--package <file>]        # 只读诊断，每条带证据
vela recipe  <recipe.toml> [--slot N]  # 配方 → 预演
vela fetch   <url> --to <file>         # 断点续传 + 校验
vela update  [--manifest <toml>]       # 与发布清单比较（自更新）
vela super   <lpdump.txt>              # 逻辑分区与 super 内 offset
vela device                            # 设备摘要
vela demo                              # 内置 fixture 跑一遍 inspect+plan+triage
vela make-sample <file>                # 造一个只有清单的 payload（139 B）
vela make-tiny   <file>                # 造一个带真数据的 payload（224 B）
```

公共参数：`-d/--device <file>`（默认 `fixtures/nezha.toml`）、`-s/--slot N`、`--json`、
`--dry-run`（fetch/update）。**退出码：0 成功 / 1 计划被阻止 / 2 用法或 IO 错误。**

---

## 9. 三条输出通道（同一份渲染器）

| 通道 | 怎么来 | 产物 | 用途 |
|---|---|---|---|
| 浏览器预览 | `docs/index.html`（样式与交互在 `docs/app.css`、`docs/app.js`） | 网页 | 没有真机时先看界面、截图、做宣传物料 |
| 手机真屏 | `vela-app` + `crates/vela-drm`（DRM/KMS，见第 11 节） | 1440×3200 面板 | 最终形态 |
| 打包镜像 | `tools/pack-recovery.py` | recovery 镜像 | `fastboot boot` 临时进入 |

**宣传片与主机端 PNG 渲染工具已移除（2026-12-09）**：`crates/vela-preview`、`crates/vela-film`
以及只服务它们的脚本。要出图或出片，用浏览器预览那套样式截图再合成。

---

## 10. 真机侦查（这台：Xiaomi Mi 11 Pro，代号 mars）

用 `tools/platform-tools/adb.exe`（把 platform-tools 解压到 `tools/` 下即可），全部**只读**。实测值已经写成
`fixtures/mars.toml`——这是仓库里第一个来自硬件的真 fixture。

| 项 | 实测 | 之前 mock 写的 | 结论 |
|---|---|---|---|
| 代号 / 型号 | mars / M2102K1AC | nezha / Xiaomi 17 Ultra | mock 型号是虚构的 |
| SoC | SM8350（lahaina） | SM8850 | — |
| 系统 | Android 13，`V14.0.13.0.TKACNXM` | `OS3.0.7.0.WOACNXM` | — |
| A/B | `ro.build.ab_update=true`，当前 `_a` | 同 | ✅ |
| 解锁/AVB | `verifiedbootstate=orange`，`flash.locked=0`，vbmeta flags `0x3` | avb=false | ✅ 而且**是真的读出来的** |
| 加密 | FBE（`ro.crypto.type=file`） | 同 | ✅ |
| root | 有（第三方 root 框架，root 域） | — | 可以做只读侦查 |
| `boot_a/b` | **192 MiB** | 96 MiB | ❌ mock 差一倍 |
| `init_boot` | **不存在** | 8 MiB | ❌ 这台没有这个分区 |
| `super` | 8,704 MiB，其中**空闲 1.977 GiB** | 41 MiB | ❌ mock 故意做病态 |
| `userdata` | 227,400 MiB，可用 207 GiB | 219.9 GB | 近似 |
| 动态分区 | `virtual_ab_device`（VABC，槽 b 是 `/data` 里的 COW 快照） | 普通 A/B | ❌ 这影响所有"切槽"逻辑 |
| 显示 | **没有 `/dev/graphics/fb0`**，只有 `/dev/dri/card0` + `renderD128` | 假设 fbdev | ❌ 必须走 DRM |

**教学价值：** mock 的"41 MiB 空闲 + boot 96 MiB"看起来很像真的，但它错了三处。
真正的 fixture（`mars.toml`）立刻让三个结论变化：super 不是病态（只是 2 GiB 空闲且是 VABC）、
boot 能放下的东西只有原来以为的一半、切槽不是"改 2 个字节"那么简单。

---

## 11. 真机屏幕输出：进度与阻塞

`crates/vela-drm` 已实现：

- `--probe`：读 connector/mode/CRTC 并打印（只读，已验证代码路径可跑）
- `--frame <png>`：申请 dumb buffer → mmap → 画 → 读回 → 存 PNG（验证显存是真的，不接管屏幕）
- `--run [--seconds N] [--lang zh|en]`：保存原 CRTC → `SETCRTC` 接管 → 音量键翻页 → 退出时恢复

**现在已打通的是 A 路线（stock + root 域）：**

- 在 root 域里 `vela-drm` 能打开 `card0`、`SET_MASTER`、`SETCRTC`；停 `surfaceflinger` 与
  QTI composer 后，1440×3200 面板跑 88 帧、7 个输入设备，退出时恢复 CRTC 并重启两个服务。
- 已打包成 `已移除的 root 模块包`：默认不随开机运行，root 模块页的“操作”按钮或
  `su -c 'sh /data/adb/modules/vela/vela.sh 60'` 按需打开。
- 运行时会探测本机（`vela-drm --device`），不再把 mars 写死；首页/诊断/计划吃同一份 `DeviceSpec`。

**B 路线（替换 init 的独立恢复环境）没有继续：**

- `fastboot boot` 在这台机上只用传入的 kernel/cmdline，不使用改过的 boot ramdisk。
- `vendor_boot_b` 里只有 `first_stage_ramdisk/fstab.*` 和 9 个早期 ko，没有 init，无法替换 PID1。
- 自定义 PID1 没有 Android init 的 vendor 模块加载与 SELinux 第一阶段，等不到 `/dev/dri/card0`；
  `vela5` 里的 `/init.stock` 又是 第三方 init，回退也不等于回原厂 init。
- 如果以后还要做，方向应是**基于 Android init 的早启动 hook**（保留原 init，在 late-init 前插入 Vela），
  而不是继续替换 PID1；任何 boot/vendor_boot 写入前单独确认。

---

## 12. 构建、工具链、验证

### 环境

- Rust stable；Windows 上另需 MSVC BuildTools，交叉编译用 `aarch64-unknown-linux-musl` target
- Python 3.11+（Pillow / fontTools / numpy），用来跑 `tools/*.py`
- Node（`node --check docs/app.js` 做语法检查，CI 里也跑这一条）
- adb / fastboot：任意 platform-tools，加进 `PATH`
- 交叉编译不需要 NDK：`.cargo/config.toml` 里把 `linker` 指向 `rust-lld.exe`，musl target 自带 CRT。

### 常用命令

```powershell
cargo test --workspace --locked   # 281 个测试
python tools/pixdiff.py                    # 手机 vs 主机渲染的像素差异
```

`crates/vela-init`（自定义 PID1）**已删除**（2026-12-09，A 路线早已放弃）；
它在 Windows 宿主上编不过，所以 `cargo test --workspace` 会失败——用上面这条定向命令代替。

### 预览图怎么重生成（改过界面就要做）

README 与 `docs/index.html` 上的图来自真机帧缓冲，不是设计稿。改过任何页面之后：

```bash
# 1. 交叉编译（Windows 宿主）
cargo build -p vela-drm --release --locked --target aarch64-unknown-linux-musl
# 2. 手机上（需要 root）逐页重画并拉回，覆盖 assets/preview
tools/render-previews.sh            # 多台设备时 -s <序列号>
# 3. 语法检查 + 看图有没有跑偏
node --check docs/app.js
```

脚本做四件事：推 `vela-drm` 与四个字体到 `/data/local/tmp` → 用
`--frame` 把 11 页各画一帧到帧缓冲再读回 PNG → 拉回 `.adb-tmp/prev/` →
把 11 张页面图覆盖进 `assets/preview/`。四个浮层的图（`panel_usb` /
`panel_storage` / `panel_fbe` / `panel_power`）只留在 `.adb-tmp/prev/`，不入库。

两条容易踩的：

- **字体不在仓库里**（MiSans 许可不允许改编子集），脚本会依次找
  `assets/fonts/` 与 `../vela/assets/fonts/`；都不在就明确报缺哪一个。
- **`--page` 认 11 个页面，`--show` 认 `usb` / `storage` / `fbe` / `power` 四个浮层。**
  2026-12-11 之前 `--page` 只认 6 个，剩下五个会静默落到首页（抓出来两张一样的图）。

这一步在 Android 里就能跑（`su -c` 下用 `--frame` 走 fbdev），不需要进
recovery、也不需要 `fastboot boot`；只有需要看"recovery 里真实的样子"时才另说。

### 脚本清单（`tools/`）

`rgba2png.py`、
`pixdiff.py`、`rangeserve.py`（带 Range 的测试服务器）、
`bootimage.py` / `cpio.py` / `pack-recovery.py`（recovery 镜像打包）、
`probe-parts.sh` / `probe-super.sh`（手机分区侦查）、`probe-device.py`（把任意 adb 手机读成 Vela TOML 画像）、
`dsu-install.py`（校验并安装 GSI 到 DSU）、
`render-previews.sh`（用真机帧缓冲重画 `assets/preview/*.png`）。

---

## 13. 踩过的坑（照着躲）

1. **绝对不要用 PowerShell 文本命令改 `.rs`。** 五次事故：
   `Set-Content` / `-replace | Set-Content` 会把 UTF-8 变 BOM+CRLF+乱码（`"瀹夎绯荤粺"`、`鈫?`），
   甚至产生不配对引号让编译报 `unknown start of token`。
   一旦发生：`git checkout -- <file>`，然后用 edit/write 工具重做。
2. **不要用 `<` 给原生命令做输入重定向**（PowerShell 报 `RedirectionNotSupported`）：
   用 `cmd /c "\"$adb\" shell sh - < \"$script\""`。
3. **`ls -l` / `/proc/partitions` 的输出有前导空格**，`-split '\s+', 4` 会错位：先 `.Trim()`，或用正则抓 `->`。
4. **字体不入库、也不做子集。** 中文字体由构建者提供（`assets/fonts/MiSans-*.ttf`，
   已被 `.gitignore` 排除）；MiSans 的许可不允许改编，所以仓库不带字体子集工具，
   手机镜像直接嵌入完整字体。界面在"设置 → 设备信息 → 字体"里注明实际加载的字体。
7. **数组/借用**：`Canvas` 不是 `Clone`，`vec![None; n]` 不行；先 `let mut v: Vec<Option<T>> = (0..n).map(|_| None).collect();`。
8. **`Icon` 要从 `vela_core` 导入**，`icons` 模块里的是私有再用。

---

## 14. 路线图（`docs/roadmap.md` 有更细的版本）

已完成：

- P1 界面（11 页 · 中英 · 3 倍图）
- P2 交互原型（焦点模型、动作、状态机、浏览器版、单文件）
- P2.5 宿主侧（设备/包/计划/诊断/配方/下载/自更新 + CLI + 70 测试）
- P2.7 写入器（备份 → 写 → 回滚，写内存盘）
- P2.8 来源与配方进界面、增量包拒绝、来源标记
- P2.9 第二系统空间可调
- P2.10 真机 fixture（mars 实测）
- P2.11 手机 CPU 上渲染（aarch64 静态二进制，像素级一致）
- P2.12 真机只读适配：首页/启动页读 mars 实测与 `/proc`、sysfs；DSU 状态读取；文件型第二系统页改为 DSU 访客
- P2.13 DSU 安装实测：`tools/dsu-install.py` 把 LineageOS 20 arm64_bvN GSI 装进 DSU，单次启动成功，回原厂后状态为 installed/disabled；DSU 页已接入“启用并重启”一步进入 GSI，停用改下次启动；丢弃仍用 `gsi_tool wipe`
- P2.14 安装/传输/变更记录/工具箱/设置改为真实空状态：移除虚构包、下载队列、改动流水、工具假徽章和设置假开关；ADB/MTP/回滚池明确标为未接入
- P2.15 Wi-Fi 只读探测：`cmd wifi status` → SSID/IP/RSSI；传输/工具箱/设置同步；ADB/MTP 仍未接
- P2.16 真实磁盘后端：`FileDisk` / `DiskMap`；`apply --disk-dir` 写镜像、`--real --yes` 打开 `/dev/block/by-name`；原块流式落盘备份并可从备份回滚；镜像文件端到端验证通过
- P2.17 真机最小写入：`vela disk-test dtbo_b --yes` 对非活动槽 `dtbo_b` 最后 4 KiB 写入模式、读回校验、立即恢复；外部 dd+sha256 确认尾部与备份一致
- P2.18 真机整分区写入：`disk-test dtbo_b --yes --full` 完整备份 24 MiB、整分区写模式、读回校验、整分区恢复；外部 dd+sha256 确认与备份一致
- P2.19 真机安装流水线：`make-part` 生成 4 KiB dtbo 测试包 → `plan` → `apply --real --yes` → 写入 dtbo_b → dd+sha256 匹配 → `restore` 回写 4 KiB 备份 → 整分区 sha256 回到原值
- P2.20 boot_b 流水线：先完整备份 192 MiB → 同一 4 KiB 测试包 apply 到 boot_b → dd+sha256 匹配 → restore 4 KiB → 整分区 sha256 与完整备份一致
- P2.21 boot_b 整分区：192 MiB 测试包 apply 到 boot_b → 全分区 sha256 与包内模式一致 → 从 192 MiB 备份整分区 restore → sha256 回到原值
- P2.22 super/liblp 视图与逻辑写入：解析 mars 的 `lpdump`（`fixtures/mars-lpdump.txt`）；`plan/apply --lpdump` 把逻辑分区落到 `super` 的 extent；文件镜像验证 segment 物理 offset 与备份；真机逻辑分区尚未写入
- P2.23 真实 extents 多逻辑分区：按 mars 的 system_a/vendor_a 物理 offset 在 8.5 GiB 镜像里写入 3 个分区；vendor 超出文件末尾时 boot/system 全部回滚；临时镜像已清理
- P2.24 fastboot boot 与自定义 ramdisk：只读解开 `boot_a`（header v3 / kernel 51 MB / ramdisk 40.5 MB）；用第三方打包工具加标记文件重打包；stock 与重打包镜像都通过 `fastboot boot` 临时启动；`boot_a` sha256 未变
- P2.25 Vela init 首次尝试：`vela-init` 挂载 /proc /sys /dev、等待 DRM、运行 vela-drm，失败回退 `/init.stock`；首次启动被 QCOM Apps Watchdog 复位；加入周期喂狗后第二次回到 stock（未确认 Vela 屏幕）；ramdisk 38.7 MB，boot_a 未变
- P2.26 DRM 真机屏幕打通：修复 GETRESOURCES 计数、跳过 Virtual/Writeback connector、补 SET_MASTER/DROP_MASTER（0x641e/0x641f）；root/第三方 root 框架 域下停 SF+composer 后 `--run` 在 1440×3200 面板跑 88 帧、7 个输入设备并正常交还
- P2.27 Vela ramdisk 复测：用修复后 DRM 重打包 vela3.img，fastboot boot 后仍回退 stock；stock boot ramdisk 只有音频 DLKM、无 modules.load/display 模块，显示模块很可能在 vendor_boot，custom init 需要先合并/加载 vendor 模块
- P2.28 fastboot boot 的真相：cmdline 标记 `vela.test=1` 生效，但 boot ramdisk 的 `prop.default` 标记和自定义 init 均未生效；metadata 无 vela-init 日志。结论：该机 `fastboot boot` 没有使用改过的 boot ramdisk；要测 Vela init 必须写 boot_b + set_active b（或改 vendor_boot）
- P2.29 A 路线产品化：root 模块 `已移除的 root 模块包`（on-demand，不随开机运行）；`vela.sh` 停 SF+QTI composer、运行 vela-drm、trap 恢复；真机脚本测试 20s/119 帧并恢复服务；boot_b flash 循环已用 stock 备份恢复
- P2.30 模块安装补齐：zip 增加 `META-INF/com/google/android/update-binary`（有完整 第三方 root 框架 时走 `install_module`，该框架的精简版 时自身解包）与 `updater-script`；该框架的 App 模块页确认 `Vela Recovery UI` 已启用并显示“操作”按钮（当时该机 该框架的完整版 缺 `util_functions.sh`，CLI 报 Incomplete；P2.41 补上后 CLI 已可用）
- P2.31 通用设备画像 + vendor_boot 结论：`tools/probe-device.py` 只读读取属性、`/proc/cmdline`、by-name、`lpdump` 与 `df`，生成与 fixture 同格式的 TOML；mars 上生成的 `super_free=2122289152`、`system_a=794214400`、`boot_a=192M` 与手工 fixture 完全一致。只读拆开 `vendor_boot_b`：header v3，ramdisk 只有 `first_stage_ramdisk/fstab.*` 与 9 个早期 ko（clk/qcom_scm/cqhci/crypto），没有 init；`vela5` 的 `/init.stock` 是 第三方 init，不是原厂 init
- P2.32 画像进运行时：`App` 持有 `DeviceSpec`，`live::init/refresh/apply_runtime` 改成显式传设备；手机侧 `probe::device_spec()` 读 `getprop`、by-name、sysfs、`lpdump`、`statvfs`，`vela-drm --frame/--run` 用真实设备构造 App。真机验证：`vela-drm --device` 输出 `Xiaomi Mi 11 Pro · mars · SM8350`、2 槽、VABC、AVB off、FBE on、123 分区（6 逻辑）、super 2.0 GiB 空闲；`--frame` 渲染的首页也显示这些真值
- P2.33 安装页真实扫描 + 只读预演 + 画像细节：`probe::scan_packages` 扫 `/data/vela/in`，`inspect_path_quick` 不整文件哈希；小文件算 SHA，大文件留到执行前；`App::load_packages` 用真实 facts 生成计划并置 `plan_preview_only`，计划页按钮固定“只读预演 · 不写入”，`Act::RunPlan` 双重拦截。真机用 4 KiB `boot_a.img` 验证：安装页显示 1 个包/SHA/目标 slot，计划页显示 `boot_a`、4 KiB、原块备份 4 KiB、ETA 00:01，按钮只读。画像补充：逻辑分区 fs（`system_a:erofs` 等 6 个）、`boot 0/5`、`vbmeta 0x3`；顺带修正 erofs magic 的第二个字节（0xE0 → 0xE1）
- P2.34 DSU 擦除进 UI：`storage` 页与 `Act::DsuWipe` 二次确认；第一次只武装，第二次才排 `gsi_tool wipe`；离开页面或点启用/停用会取消确认。真机只渲染页面验证按钮（已停用状态显示“启用并重启 / 擦除 DSU”），**没有执行擦除**，现有 LineageOS 访客保留
- P2.35 DSU 安装后端 + UI：扫描 `/data/vela/in/*.img.gz`（兼容 `.img`），无访客时显示“安装 GSI”；`Act::DsuInstall` 排后台任务，`probe::install_dsu` 检查 gzip/raw size、已有访客和 `/data` 空间，用 `setsid sh -c 'gzip -dc ... | gsi_tool install --no-reboot ...'` 写入日志和退出码；运行中每 2 秒读一次完整 DSU 状态，失败时清状态并提示日志。安全预检：用 516 MiB 的假 GSI 在真机上执行 `--dsu-install`，被现有访客拦下（`a DSU guest already exists; wipe it first`），没有启动安装
- P2.36 DSU 真实安装实测：`gsi_tool wipe` 清掉旧访客（原厂未动）→ 2.09 GiB LineageOS 20 GSI 放进 `/data/vela/in` → `vela-drm --dsu-install` 后台跑 40 秒，退出码 0，`gsi_tool status` = `installed / enabled`，`userdata_gsi` 8 GiB；随后 `gsi_tool disable` 恢复为原状态（下次开机仍进原厂），并删除 996 MB 源文件
- P2.37 DSU 启动实测：`gsi_tool enable -s` + 重启后 32 秒进入 LineageOS 20 GSI（`tdgsi_arm64_ab`，`lineage 20.0-20251021-UNOFFICIAL-arm64_bvN`，`sys.boot_completed=1`）；再重启 12 秒回到原厂（`mars` / `V14.0.13.0.TKACNXM`），DSU 自动回到 `installed / disabled`，SurfaceFlinger 和 composer 进程正常
- P2.38 预演接到执行（第一刀）：安装计划改为写入**非活动槽**（`dev.other_slot`），不再指向正在运行的槽；`live::plan_from_package` 只在“单个 raw/boot 镜像、≤64 MiB、非 super、目标是非活动槽物理分区”时置 `plan_apply_allowed`。计划页显示“写入 dtbo_b”并二次确认，`Act::RunPlan` 排 `SystemCmd::ApplyPackage`；`probe::apply_raw_package` 用 `FilePayload` 读真实镜像、`FileDisk` 打开 `/dev/block/by-name/<inactive>`、备份到 `/data/vela/backup`，失败自动回滚。真机用 4 KiB `dtbo_a.img` 验证：写入 `dtbo_b` → 4 KiB 备份 → 从备份 dd 恢复 → 整分区 sha256 回到 `97ebd40c...`；UI 预演截图 [vela-write-plan.png](target/ramdisk/vela-write-plan.png)
- P2.39 后台写入 + 进度：去掉 64 MiB UI 限制，改为 `spawn_apply_worker` 启动自身 `--apply-worker`（`setsid`），worker 用 `CountingPayload` 统计读取字节，写 `/data/vela/logs/apply.progress`；父进程每帧读进度、状态文件，写入期间进“正在写入”进度页，结束后成功/失败提示。真机验证：4 KiB `dtbo_a.img` 后台写 `dtbo_b`，进度 `4096/4096`、`apply.status=0`、日志 `apply ok`，恢复后整分区 sha256 回到 `97ebd40c...`。大镜像不再被 64 MiB 挡住，但仍是单分区 raw/boot、非活动槽物理分区
- P2.40 super/VABC 只读预演：`App` 保存 `probe::super_layout()`，`live::plan_from_package` 使用 `plan::build_with_super`，预演落真实 extent。真机用 payload 包验证：`system_b`/`vendor_b` 在 VABC 槽 b 上显示“设备上没有这个分区”，计划仍只读；没有写 super，也没有为 VABC 生成快照。截图 [vela-vabc-plan.png](target/ramdisk/vela-vabc-plan.png)
- P2.41 标准 root 模块安装验证：该框架的完整版 现在有 `util_functions.sh`，`模块安装命令 已移除的 root 模块包` 成功；模块先暂存 `modules_update`，重启后合并，`/data/adb/modules/vela/vela-drm` 与构建产物同 sha256；App 模块页仍显示 `Vela Recovery UI` 和“操作”按钮。该框架的精简版 仍保留 zip 自带 `update-binary` 兜底
- P2.42 super 写入明确拒绝：`live::plan_from_package` 检测到逻辑分区、`super` 或 VABC 计划时置 `plan_super_locked`；计划页按钮显示“super 写入未开放”，footer 写明“VABC 需要快照语义 · 当前只读”，安装页提示“super 写入未开放 · N 步只读预演”。真机 VABC payload 预演截图 [vela-vabc-locked.png](target/ramdisk/vela-vabc-locked.png)；后端 `apply_raw_package` 本来就只接受单分区物理 raw/boot，未写 super
- P2.43 触摸输入：`Keys` 读取 evdev 的 `ABS_MT_POSITION_X/Y`、`ABS_MT_TRACKING_ID`、`BTN_TOUCH`，按 ioctl 得到的实际范围映射到 360×800，释放时调用 `App::tap`；音量/电源键路径不变。fts 节点 `/dev/input/event4` 实测范围 `0..1439 / 0..3199`；用 `/dev/uinput` 创建虚拟触摸设备（`--uinput-touch`）跑完整 reader 路径，日志 `vela: touch tap 82.6,750.2`，命中安装页导航。`--touch-debug` 可打印节点/范围和映射点；`sendevent` 写 evdev 不注入给读者，不能作为测试手段
- P2.44 Action 不进入修复：标准 `模块安装命令` 后 `action.sh`/`vela.sh` 变成 `644`，Action 的 `exec vela.sh` 权限不足，屏幕不切。已现场 `chmod 755`，并新增 `customize.sh` 在安装时 chmod；重新暂存安装确认 `modules_update/vela/action.sh`、`vela.sh` 都是 `755`。直接执行 `vela.sh 3` 验证 1440×3200、18 帧并正常交还面板
- P2.45 低亮度黑屏修复：黑屏时面板亮度只有 `133/2047`，且 `screen_off_timeout` 只有 15 秒；`vela.sh` 启动时保存亮度和超时，停掉显示服务后把亮度调到 60%、超时临时改为 2 小时，退出 trap 恢复原值。在 100/2047 亮度、15 秒超时下跑 15 秒，脚本正常起 Vela 并恢复亮度和超时。Action 仍使用同一个脚本
- P2.46 立刻全黑定位：运行日志显示 `set master: Invalid argument`；停掉 SF/composer 后没有任何进程持有 `/dev/dri/card0`，但内核仍拒绝 SET_MASTER，属于反复停/起显示服务后的 master 状态泄漏。重启清状态后同一脚本 5 秒运行成功（29 帧、正常交还）。`vela.sh` 现在会等待 SF/composer 真正 stopped，并把 vela 输出追加到 `/data/vela/logs/vela-run.log`
- P2.47 A 路线硬限制：加了 `--save-run-frame` 后确认运行中 framebuffer 是完整首页（PNG 可见），`GETCRTC` 返回 `fb=59 mode_valid=1`；但停 SF/composer 后 `dumpsys` 显示 `mWakefulness=Asleep`、`mScreenState=OFF`，system_server Watchdog 卡在 `SurfaceControl.openTransaction`。原因是 MIUI 的 system_server 在 SF 停止后阻塞并把 display 置 OFF，不是 Vela 渲染/CRTC 问题；继续调亮度或重试无效。下一步需改**早启动 init hook**或 **SurfaceControl overlay app**，不再靠停 SF。当前已恢复原厂显示，未改分区
- P2.48 early-boot hook 实测：`post-fs-data.sh` 在 SF/composer 启动前看到 `/dev/dri/card0`、DSI connected/disabled、亮度 276；用 `/data/vela/next-boot-ui` 开关触发 Vela 15 秒，日志 `crtc after set fb=58 mode_valid=1`、`74 frame(s)`、rc=0，然后继续正常开机。开关一次性消费，普通开机不会跑 UI；没有修改 boot/vendor_boot
- P2.49 early hook 的边界：第三方 root 框架 `post-fs-data.sh` 不会阻塞 Android 启动；SurfaceFlinger 约 12 秒后启动，Vela 仍在跑时被重新接管，画面不可靠。30 秒测试中 Vela 进程在 boot_completed 后仍存活，最后手动 kill 并恢复 SF/composer；显示回到 ON。结论：root 脚本层不足以做稳定的早启动 UI，需要真正的 init hook（改 boot/vendor_boot 或 overlay），或用 SurfaceControl overlay app
- P2.50 root 模块的 rc hook 也不可用：新增 `system/etc/init/vela-probe.rc` + `early-probe.sh`，用 standard `--install-module` 安装并重启；`late-fs.log` 没有生成，说明模块的 system rc 不会在 SF 之前被 init 加载。真正的早启动必须改 boot init（boot_b/vendor_boot）或改走 SurfaceControl overlay；当前 stock 已恢复，未写 boot
- P2.51 recovery 真正显示成功：以本地 `本地测试基座镜像` 的 recovery ramdisk 为测试基座，保留 第三方 recovery recovery 初始化，等 `基座模块加载完成属性` 后停 第三方 recovery、运行 Vela；关键修复是每帧 `msync(ptr, pitch*height, MS_SYNC)` + `DRM_IOCTL_MODE_DIRTYFB`，否则 plane 已是 Vela 的 fb（debugfs fb=59/XR24）但面板仍显示旧黑帧。`fastboot boot` 启动后用户确认屏幕出现 Vela；测试镜像 `target/ramdisk/vela-recovery3.img`，**没有写分区**。该基座仅本地验证，不进公开仓库
- P2.52 工具箱开始接真数据（103 测试全过）：状态栏时间改由 `date`/RTC 探测；DRM 循环每帧调用 `App::tick()`，toast 到期自动消失；新增只读内核日志页（`Act::Tool(6)` → dmesg 弹层，点按任意处关闭）与 ADB/USB 实时状态（`getprop init.svc.adbd`、`sys.usb.config`，连接卡显示运行中/MTU 配置）。其余磁贴继续占位。新测试镜像 `target/ramdisk/vela-recovery5.img`（201 MiB，ramdisk 内含新二进制，sha1 校验一致），**尚未启动验证，未写分区**
- P2.53 recovery 实测与两处修正（106 测试）：recovery5 实机验证——内核日志弹层、toast 自动消失、连接卡 ADB/USB 状态都正常；时间显示 UTC（21:07 vs 本地 05:07），修正为读 `persist.sys.timezone` 后用 `TZ` 调 `date`（zoneinfo 缺失则回退 RTC）；型号显示改由 `vela_core::familiar_model` 统一：内置品牌显示表（Xiaomi/Redmi/POCO/Samsung/Google/OnePlus/OPPO/vivo/iQOO/HONOR/HUAWEI/realme/Motorola/Nokia/Sony/ASUS/Nothing/Lenovo/ZTE/nubia/MEIZU/Black Shark），去重复品牌词，小米额外去掉包装名 `Mi`（`Xiaomi Mi 11 Pro` → `Xiaomi 11 Pro`），未知品牌/内部代号原样保留（如 `SM-S9180`）；fixture 与真机探测共用。Wi-Fi 未读取时文案改为“Wi-Fi 状态未读取”。新镜像 `target/ramdisk/vela-recovery6.img`，**未写分区**
- P2.54 时钟根因与 `/metadata` 方案（108 测试）：recovery7 仍显 UTC。进原版第三方 recovery 诊断确认：`getprop persist.sys.timezone` 为空、`/data` 未解密（只有挂载点）、Android 14 的持久属性在加密区；但 `TZ=Asia/Shanghai date` 在该 recovery 里正常（打包 `tzdata` 可用），且 `/metadata` 未加密、该 recovery 挂载为 rw。改为 Vela 自己的时区文件：读取顺序 `/metadata/vela/timezone` → `persist.sys.timezone` → `persistent_properties`（protobuf，解析在 `vela_host::probe`，含测试）；启动脚本等待 `/data` 最多 12 秒。手工写入 `Asia/Shanghai` 后 recovery8 实机时钟正确（05:3x）。下一步：设置页增加时区选择并写回 `/metadata`；镜像 `target/ramdisk/vela-recovery8.img`，**未写分区**

- P2.55 工具箱接真机（备份与恢复 + USB 连接，121 测试）：`show_backup` 两个页签 + `BACKUP_PAGE = 7` 分页，
  `probe::backup_parts()` 标已挂载/放不下，`spawn_backup` 流式写 `.img.part` → fsync → `.sha256` → 原子改名并边写边算摘要；
  恢复只认带 `.sha256` 的 `<part>.img`，`spawn_restore` 先整文件校验再开块设备，镜像比分区大就拒绝，没有摘要的镜像连"确认"都进不去。
  `show_usb` 由 ADB 瓦片、MTP/USB 瓦片和连接卡两行打开，`probe::usb_info()` 读 legacy sysfs 或 configfs 里这台机真正支持的功能，
  `spawn_usb` 写 `sys.usb.config`/sysfs/`ctl.start|stop adbd` 后等 1.5 秒**回读** `sys.usb.state` 与 `init.svc.adbd`，不一致就报"没有生效"。
  传输页 ADB 卡改读真实 `init.svc.adbd`，点按跳到 USB 浮层。预览新增 `--backup` / `--backup-restore` / `--usb`。
  交叉编译 `aarch64-unknown-linux-musl` 通过；**手机侧未实测**（adb/fastboot 当前不可用）
- P2.56 回滚池端到端：`vela-host/src/apply.rs` 写原块时补一个 `<part>.meta` 边车（`disk`/`offset`/`len`/原块 `sha256`），
  新测试 `a_backup_sidecar_says_where_the_bytes_came_from` 断言摘要算的是原块字节；`probe::rollback_pool()` 扫 `/data/vela/backup`
  （`.bak` 必须有 `.meta` 且 `len` 等于文件大小，`.img` 读 `.sha256`），变更记录页列出区间/大小/校验状态并按 `ROLLBACK_PAGE = 6` 分页；
  `spawn_rollback` 依次拒绝设备不存在、已挂载、摘要不符、越界，**摘要在打开设备写之前校验**，要点两次才写回。
  没有摘要的条目不进入武装态，直接报原因。预览新增 `--rollback`（`target/preview-ledger/timeline-zh.png`）。**手机侧未实测**

- P2.57 改动流水接真后端（126 测试）：`vela-core/src/ledger.rs` 定义 `/data/vela/ledger.log` 的行格式
  （`时间/动作/来源/目标/字节/摘要/可回滚`，动作用语言无关的键，文案在 core）与解析，4 个单测覆盖往返、
  截断行跳过、tab/换行注入、未知键原样显示；`Change` 字段改成 owned，mock 里的虚构流水删除。
  手机侧在 `apply_raw_package`、`restore`、`rollback_region`、fsck 修复、DSU 擦除/安装（后台跑完后由
  `dsu_ledger_poll` 记）成功后各追加一行，追加失败不影响已完成的写入；进入变更记录页与各操作结束时重读，
  最新在前、最多 50 条，页面只画放得下的行数并写明全文位置。预览 `--rollback` 现在用真实解析器填三条流水
  （`target/preview-ledger/timeline-zh.png`）。交叉编译 `aarch64-unknown-linux-musl` 通过；**手机侧未实测**

- P2.58 首页快捷卡接真功能（128 测试）：备份与恢复、终端两张卡从"占位/提示"改成直接打开工具页浮层
  （`Act::Tool(0)` / `Act::Tool(2)` 在非工具页会先 `goto("tools")`），副标题改成实测状态（`/data` 是否可用、
  有没有 shell）；顺手把首页卡片副标题里遗留的第三方 recovery 名称换成自家文案（"镜像 · 校验"），
  源码注释里的同类名称也一并去掉，web/wasm 与 `dist/vela-demo.html` 已重新构建。**手机侧未实测**

- P2.59 启动管理页接真切换（132 测试）：`boot` 的系统卡片从"只读"改成可选（`Act::SelectSystem`，
  当前系统拒绝并提示，其余设为 `st.boot_target`）；`Act::SwitchSystem` 两段式——第一次点只置
  `st.boot_switch_confirm` 并提示"再点一次"，第二次才排队 `SystemCmd::DsuBootOnce`（目标是 DSU 访客）
  或新的 `SystemCmd::BootStock`（目标是原厂，手机侧 `gsi_tool disable` + 重启）；没有 DSU 访客、目标是
  文件型系统、不在手机上（预览/wasm）三种情况明确拒绝。页面把原"当前系统 · 只读"卡换成"下次启动"卡，
  按钮与副标题跟着确认态变；DSU/文件型卡片右上角的小箭头单独进 `storage` 详情。
  同批修掉两处不诚实文案：工具页 MTP 行从一律"未接入"改成"未读取 / 未启用 / 实际配置"，首页控制台
  从装饰性的 `SOCKET OK`、`fbe ready` 改成实测的 ADB 运行状态和 `data rw|locked`。
  预览 [boot-zh.png](target/preview-boot/boot-zh.png)；交叉编译 `aarch64-unknown-linux-musl` 通过。**手机侧未实测**

- P2.60 卡片逐个核对 + 修掉写入路径上的一处假完成（135 测试）：核了工具页 8 个瓦片、3 行连接、
  设置页 4 行、首页 4 张快捷卡。发现真实写入路径上 `App::tick` 的 9 秒计时器会在手机侧写入还在跑、
  或已经失败之后自己跑到 100% 并弹"写入完成 · 可回滚"——现在 `st.apply_running` 期间计时器不推进，
  `finish_apply(false)` 直接清掉计时器，失败提示也从"DSU 命令失败"改成"命令失败"。新增 3 个用例
  （真实写入不被时钟结束、失败不弹完成、成功仍只报一次）。其余核对结论见第 14 节"还没接的功能"。
  交叉编译通过。**手机侧未实测**

- P2.61 配方签名校验（152 测试）：`vela-host/src/sig.rs` 用仓库内自写的 RSA PKCS#1 v1.5 / SHA-256 校验
  （不引外部库），公钥内置、私钥在仓库外；`Recipe::runnable()` 把"能不能执行"变成明确规则；手机侧
  `probe::recipes()` 扫 `/data/vela/recipes` 并验签，`probe::apply_recipe()` 执行前再验一次，逐分区写
  非活动槽物理分区、原块备份到 `/data/vela/backup`、失败自动回滚、每步记一行流水；安装页新增"配方"来源
  （列出文件/步数/验签状态），计划页脚注按验签结果说话，未签名与签名不符一律拒绝执行。
  预览 `--recipes`（[install-zh.png](target/preview-recipe/install-zh.png)、
  [plan-zh.png](target/preview-recipe/plan-zh.png)）；交叉编译 `aarch64-unknown-linux-musl` 通过。
  **手机侧未实测**

- P2.62 传输页下载队列接真后端（167 测试）：`vela-host/src/fetch.rs` 新增 `StreamTransport` /
  `fetch_stream` / `FetchOutcome`（流式、未知大小也能下、可中途停、校验改流式哈希），
  新增 `vela-host/src/http.rs`（自写 HTTP/1.1 客户端：Range、chunked、`total_size` 探测，另有 curl 兜底
  走 TLS）；手机侧 `probe::fetch_queue` / `fetch_command` / `run_fetch_worker` 用队列文件 + 标记文件
  推导状态，命令走 `FetchCmd`；界面加了"添加下载"浮层（复用屏幕键盘，URL + 可选 sha256）、卡片选中、
  暂停/继续/取消、失败原因行；落盘自动重扫安装目录，`OpenFetched` 只接受校验通过的文件。
  新增 9 个回环集成测试（`crates/vela-host/tests/http_stream.rs`）+ 6 个队列用例。
  预览 [transfer-zh.png](target/preview-transfer/transfer-zh.png)、
  [transfer-add-zh.png](target/preview-transfer-add/transfer-zh.png)；交叉编译通过。**手机侧未实测**

- P2.63 Wi-Fi（183 测试）：`vela-host/src/wifi.rs`（扫描结果/状态/地址解析、配置与网络块生成、开放与加密判定）；
  手机侧 `wifi_probe` / `wifi_start` / `wifi_take`（工作线程 + 信箱，不卡界面）；设置页新增无线网络页
  （列表步：状态、扫描、信号条、加密/开放、忘记；密码步：键盘、连接、返回），三处入口统一指向它；
  `WifiCmd::{Scan, Connect, Forget}` 与 `set_wifi_*` 系列把真实状态回填到界面。新增 7 个 Wi-Fi 流程用例。
  预览 `--wifi` / `--wifi-typing`（[settings-zh.png](target/preview-wifi/settings-zh.png)、
  [settings-typing-zh.png](target/preview-wifi-typing/settings-zh.png)）；交叉编译通过。
  **手机侧未实测，且依赖 recovery 里是否有 supplicant / 固件**

- P2.64 super 回填 + 多分区写入（194 测试）：`plan::apply_gate` / `ApplyKind` 把"能不能写"集中到一处并给出原因；
  `payload.rs` 加 `Source` / `PayloadCursor` / `parse_from`，`apply::PackagePayload::from_device` 让整包流式写入；
  `apply.rs` 对短读报错；`probe::apply_package` 取代 `apply_raw_package`（多分区、super 回填、payload 走磁盘）；
  界面把闸门的原话显示在计划页脚注和安装页提示里，死按钮点一下能看原因。新增 11 个用例
  （闸门规则 9 个 + 界面接线 2 个）。交叉编译通过。**手机侧未实测；VABC 设备仍拒绝 super**

- P2.65 B 路线打包工具（自测通过，未上真机）：`tools/bootimage.py` / `tools/cpio.py` /
  `tools/pack-recovery.py`，纯 Python、不依赖 任何第三方打包工具；`--selftest` 用合成的 v3 与 v2
  镜像验证"只换 ramdisk、其余字节不变、原厂 recovery 不再启动"，`--inspect` 在真机 `boot_a.img` 上验证过
  头解析（v3 / 4096 / kernel 51 MB）。真机演练：对非 recovery 的 ramdisk 会明确拒绝并列出顶层内容。
  **需要手机导出原厂 recovery 镜像后才能真正打包；未刷入任何分区**

下一步（按风险从低到高）：

1. **正式 recovery 镜像**：去掉 第三方 recovery 依赖，用自有/原厂 recovery ramdisk + Vela 服务，保留 msync；先 `fastboot boot` 验证
2. **Vela recovery 交互**：开机直接进 Vela、退出重启/回 recovery、菜单和真实数据
3. **第三方 recovery 基座退出公开链路**：只在本地测试使用；公开产物必须原创/许可干净
4. VABC/COW 设计；super 保持拒绝
5. 完整 OTA/zip payload 解包与多分区写入

### 配方签名（已接）

配方从 `/data/vela/recipes/*.toml` 读盘，同名 `.toml.sig` 是分离签名（RSA PKCS#1 v1.5 + SHA-256，
`openssl dgst -sha256 -sign` 生成）。公钥内置在 `vela-host/src/sig.rs`（`RECIPE_MODULUS_HEX`，e=65537），
**私钥不在仓库里**：放在仓库之外自行保管。签名分三种状态显示：已校验 / 签名不符 /
未签名；只有"已校验"能执行，手机侧 `probe::apply_recipe` 打开块设备前会再验一次。
`Recipe::runnable()` 是执行闸：只写非活动槽物理分区、每步原块必备份、拒绝 super、拒绝擦除、
拒绝切槽、拒绝活动槽、拒绝带路径的源文件、镜像比分区大也拒绝。

### 下载队列（已接，但没有网就用不上）

队列是 `/data/vela/queue.tsv`（`url\tsha256\tdest`），状态全部从文件推导：`dest` 落盘即 Done、
`<dest>.part` 是续传点、`.verified` 记落盘文件的 sha256、`.paused` / `.error` 是暂停与失败原因。
后台进程 `--fetch-worker <index>` 一次下一个：能拿到 `Content-Range` 就按 64 MiB 分块，否则一条开放请求
流到底；`vela-host/src/fetch.rs` 的 `fetch_stream` 是流式的（128 KiB 缓冲，不再把整块读进内存），
校验也改成流式哈希。传输方式：有 `curl` 用 curl（能走 https），否则用仓库自写的 `http.rs`
（只支持 `http://`，https 会明确拒绝）。落盘后自动重扫安装目录；只有 sha256 对上的文件才能"进入安装"。
**真机使用仍需 Wi-Fi**（recovery 里没有网）。

### Wi-Fi（已接，但依赖 recovery 里有没有件）

不靠 Android 的 `cmd wifi`（recovery 里多半没有），改成 recovery 自己的做法：
`vela-host/src/wifi.rs` 负责解析 `wpa_cli scan_results` / `status` / `ip addr` 和生成 `wpa_supplicant.conf`；
手机侧 `probe::wifi_probe` 找 `wlan*` 网卡与 `wpa_supplicant` / `wpa_cli` / DHCP 客户端，缺哪一件就把原因写进
`st.wifi.reason`，界面直接显示"这台 recovery 用不了 Wi-Fi：没有 wpa_supplicant"；
`probe::wifi_start` 在工作线程里做扫描 / 连接（写配置 → reconfigure → 等 COMPLETED → DHCP → 读地址）/ 忘记，
结果走进程内信箱，界面循环每 120 帧读一次真实状态。已知网络存在 `/data/vela/wifi/networks.tsv`。
入口有三处：设置页"无线网络"行、传输页 Wi-Fi 卡、工具页连接行。
**真机未实测**：之前在这台手机上试 Wi-Fi 是失败的，是否有 supplicant 与 Wi-Fi 固件要等 adb/fastboot 可用后验证。

### super / VABC 与多分区写入（已接一半，另一半是 VABC 本身）

`vela-host/src/plan.rs` 的 `apply_gate` 是唯一的可写性闸门，规则：
只写非活动槽；分区必须存在且装得下；只允许 `WriteImage` / `WriteFromManifest` 两类步骤；
物理分区与 super 不能混在一个计划里；super 只能**原地回填已有 extent**（不改分区表、不新建、不扩容）；
设备是 VABC（`virtual_ab` 或 lpdump 头带 `virtual_ab_device`）时直接拒绝并说明原因；
AVB 校验开着时也拒绝 super 回填（原地回填没法更新 hashtree）。
`payload.bin` 现在从磁盘流式读（`PackagePayload::from_device`，只有头和 manifest 进内存），
所以整包多分区写入不再受内存限制；`apply.rs` 对"读不到更多字节"改成报错而不是空转。
手机侧 `probe::apply_package` 打开块设备前再跑一次闸门，逐分区备份原块、失败整体回滚、每步记流水。

**这一版仍然不写 VABC**：VABC 的更新要写 COW 快照、设置合并状态、由 bootloader/`snapuserd` 首次启动合并，
等于重做 `update_engine` + `libsnapshot`，而且无法在当前环境验证。**这台手机就是 VABC**
（`fixtures/mars.toml` 里 `virtual_ab = true`，b 槽只以 COW 存在），所以它上面的 super 写入会明确拒绝。

### B 路线打包（工具就绪，缺原厂 recovery 镜像）

工具三件：`tools/bootimage.py`（引导镜像解析与重建：除 ramdisk 大小外，所有字段字节级保留）、
`tools/cpio.py`（newc 读写 + gzip，lz4/zstd 走命令行）、`tools/pack-recovery.py`（打补丁、报告、自测）。

它做的事：往 ramdisk 加 `/vela/vela-drm` 与 `/vela/fonts/*.ttf`；加 `/init.vela.rc`（`on boot` 里
`setenv VELA_FONTS_DIR /vela/fonts` + `start vela`）并在 `init.rc` 里 import；把原厂 recovery 的
`service recovery…` 与 `start recovery` 行注释掉；按原压缩方式重打包，只改 ramdisk 大小字段，清掉过期的 id。

它不做的事：不碰分区（只读一个镜像文件、写一个镜像文件）；v4 头、带 `recovery_dtbo` 的 v1 头直接拒绝；
ramdisk 里没有 `init` / `init.rc`、或已经有 `/vela` 时拒绝并说明；lz4/zstd 没有对应命令行工具时拒绝。

流程（需要手机）：

1. 手机上只读导出原厂 recovery（recovery 里是 root）：
   `dd if=/dev/block/by-name/recovery_a of=/data/local/tmp/recovery.img bs=4M`，再 `adb pull` 到主机。
2. `python tools/pack-recovery.py --inspect recovery.img` 看头；`--dry-run` 看会改什么。
3. 打包：`python tools/pack-recovery.py --base recovery.img --vela target/aarch64-unknown-linux-musl/release/vela-drm --fonts assets/fonts --out target/ramdisk/vela-recovery.img`
4. `fastboot boot vela-recovery.img` 验证。**刷入分区是另一个决定，需要明确同意。**

已知不确定（原厂镜像到手才能确认）：ramdisk 里有没有 `init.rc` 与可注释的 recovery service；压缩方式；
显示模块是否在 `vendor_boot`（之前发现 boot ramdisk 里没有 display 模块）；`fastboot boot` 对 recovery 镜像
是否使用改过的 ramdisk（P2.51 用 第三方 recovery ramdisk 成功过）。

### 还没接的功能

| 功能 | 现在的状态 | 缺什么 |
|---|---|---|
| FBE 解密 | **链路已通**：`vela-host/src/fbe.rs` 走 keymaster `begin`/`update`/`finish` 拿到存储密钥 blob → `exportKey` 拿 68 字节内核材料 → `dm-default-key`（`wrappedkey_v0 sector_size:4096 iv_large_sectors`）→ 偏移 1024 验 f2fs 魔数 → 只读挂载。真机在 Android 运行时验过三次，界面也有只读面板，启动时会自动试一次 | **在 recovery 启动时把它当 `/data` 用**。现在挂到 `/mnt/vela-data`，因为 `fastboot boot` 起的镜像里 Android 的 `/data` 已占着那个路径；另外 `tools/pack-recovery.py` 打出来的 TWRP 底镜像里 **adbd 没起来**，界面是否正常只差屏幕上的一次确认 |
| Wi-Fi | 代码齐全（`vela-host/src/wifi.rs` 只做文本进出：解析 `wpa_cli scan_results` / `status`、生成 `wpa_supplicant.conf`），但**在这台机器的 recovery 里做不到** | 2026-12-11 定案：我们镜像跑的内核是 TWRP 的 `5.4.61-qgki-geacb5f80f`，而 `/vendor/lib/modules/{cnss2,wlan}.ko` 的 vermagic 是原厂 `5.4.233-qgki-gbb70cde46897` ⇒ `insmod` 必失败。把原厂内核换回来也不行：原厂是 GKI，UFS/触摸/无线等 112 个驱动都在 `vendor_boot` 的模块里，裸内核配 TWRP 的 ramdisk 起不来（试了两次镜像，都静默回落到 Android）。**可行的替代**：Wi-Fi 放到 Android 形态下做，设备上 `wlan0` 在、`wpa_supplicant` 在跑，`cmd -w wifi status|start-scan|list-scan-results` 用 shell 权限就能读（2026-12-11 实测），不需要内核工作也不需要 root |
| 写入 / 备份 / 回滚 / 配方 | **已全部真机验过**（2026-12-11）：`disk-test`（尾块与整块）、`apply --real` + 注入失败回滚、`restore` 还原、`never_write` 拒写闸门、界面备份 → 恢复回路、配方执行三种（签名通过 / 签名对不上 / 没有签名） | 无（下载落盘那一半单独列在下一行） |
| 下载队列 | 队列、进度、`.part` 续传的代码都在（`probe::fetch_*` + `/data/vela/in`） | 两件事：①「从网络拉一个包再写进分区」没在真机上跑过；②recovery 里根本没有网络栈（Wi-Fi 见上一行，也没有 `dhcpcd`），所以这条路要么在 Android 形态下跑，要么走 USB 网络（`rndis` 需要手配 IP），得先定方向 |
| 正式 recovery 镜像（B 路线） | 打包工具就绪，且 2026-12-11 真机跑通过：v12 那个镜像里界面能点、`/data` 解成只读挂载、工具箱各面板可用。`--android-version 13:2023-12-01` 是必需参数（缺了 keymaster 就回 `-62`） | 一、`stop recovery` 之后 adbd 必断，`setprop sys.usb.config` + `start adbd` 也拉不回来 ⇒ 产品镜像没有 adb，日志只能靠 `/metadata/vela/vela.log`；二、没刷进分区（这台没有 recovery 分区，而且刷 `boot_a` 是另一个决定），现在只能 `fastboot boot`；三、镜像尺寸要小于 `boot` 分区 201,326,592 B，原厂内核版装不下 |
| 增量 payload | 明确拒绝（要旧镜像才能重建） | 要么实现 `delta_generator` 的对应逻辑，要么继续如实拒绝 |
| 发布流水线 | 清单 + 校验有初版（`vela update`） | 产物打包、签名、自动发布 |
| keymaster 覆盖面 | 只覆盖 HIDL 4.x（Android 13 及以前） | Android 14+ 换成 AIDL keymaster，要另写一套 binder 绑定 |
| 机型适配 | 只做了 `mars`（小米 11 Pro） | 其它机型的 profile 与 `never_write` 名单 |

---

## 15. 接手第一小时

```powershell
cargo test --workspace --locked   # 应该 289 个全绿
```

然后按这个顺序读代码（约 1 小时）：

1. `crates/vela-core/src/state.rs` —— 数据长什么样
2. `crates/vela-ui/src/screens/home.rs` —— 一页是怎么画的（其余页面同构）
3. `crates/vela-app/src/lib.rs` —— 点击/按键怎么变成状态变化
4. `crates/vela-app/src/live.rs` —— 界面数字从哪儿来（host 计算 → State）
5. `crates/vela-host/src/plan.rs` —— "先看后做"的核心：预算扣减与风险
6. `crates/vela-host/src/apply.rs` —— 备份/写入/回滚三个承诺

改东西的规矩：

- 只改数据 → `state.rs`；只改行为 → `vela-app`；只改样式 → `vela-ui/src/{tokens,widgets,screens}`；
- 任何"不能做"的路径都要在界面上说出来（toast/红条/死按钮 + 原因）；
- 新增页面要改 `screens/mod.rs` 的 `PAGES`（以及 `vela-app` 里对应的跳转）。

---

## 16. 许可与合规

- 代码：MIT（`LICENSE`，`Copyright (c) 2026 Vela contributors`）。
- 字体：MiSans（小米，免费商用）与 JetBrains Mono（OFL）——发布时保留 `assets/fonts/` 内的授权说明。
- 依赖只有通用 crate（tiny-skia / fontdue / png / libc），清单与许可见 `THIRD_PARTY.md`。
- 真机操作记录：2026-12-11 之前对那台 Mi 11 Pro 的操作是只读的（`adb shell getprop/ls/cat/lpdump`）。
  2026-12-11 起，为了验证写入链，在**非活动槽**的 `dtbo_b` 上真写过：`disk-test`（尾部 4 KiB 与整 25,165,824 B，
  写完即还原）、`apply --real`（4 KiB，md5 由 `c06ba874…` 变 `5442ca0b…`）、注入失败后的自动回滚、界面备份 → 恢复，
  每步都用 md5 对账，收尾状态与原厂一致；同一轮里 `boot_b` 被误写过一次 4 KiB，已用备份还原，
  `boot_a`/`boot_b` 的 md5 都回到 `ebb8fcdc78e856c44e50f960af78b1e8`。活动槽、super、vbmeta 一律没有碰过。

---

## 17. 一页速查卡

| 想做什么 | 命令 / 位置 |
|---|---|
| 打包手机镜像 | `python tools/pack-recovery.py --base <recovery.img> --vela <vela-drm> --fonts <字体目录> --out <out.img>` |
| 跑测试 | `cargo test --workspace --locked`（289 个） |
| 检查一个分区 | `vela-drm --fsck metadata`（只读）／`--fsck /dev/block/loop0 --fs ext4 --repair`（真写；挂载中直接拒） |
| 导出诊断报告 | 诊断台的「导出报告」，或 `vela-drm --report [路径]`；落在 `logs_dir`（`/data/vela/logs` → `/metadata/vela/logs` → `/tmp/vela-logs`） |
| 看命令 | `cargo run -q -p vela-cli --`（无参数即 usage） |
| 用真机数据算一遍 | `cargo run -q -p vela-cli -- triage -d fixtures\mars.toml` |
| 手机渲染验证 | 第 9 节最后一段的三行命令 |
| 真屏输出（待放行） | `crates/vela-drm`，见第 11 节 |

---

*本文件随代码一起维护。改动大功能时请同步更新第 2、4、7、14 节。*

---

## 附录：README 旧版叙述（归档）

> 归档内容：其中提到的预览工具、画廊与宣传片都已移除；浏览器预览已重做成 `docs/index.html`。

## 在手机上跑同一份渲染器

浏览器只是"没有真机时先看界面"的架子。真正要交付的形态是一个 **aarch64 静态二进制**：
开机进入它、它独占屏幕、音量键操作。这一步已经能跑通一半 —— 渲染器已经能在手机上算像素了。

不需要 NDK：`tiny-skia`、`fontdue`、`ttf-parser` 全是纯 Rust，只用 rust-lld 就能链出静态
aarch64 可执行文件（`.cargo/config.toml` 里那一行 linker）：

```powershell
rustup target add aarch64-unknown-linux-musl
cargo build --release --target aarch64-unknown-linux-musl -p vela-app

adb push target\aarch64-unknown-linux-musl\release\vela-app /data/local/tmp/vela/vela-app
adb push assets\fonts\. /data/local/tmp/vela/fonts/
adb shell 'cd /data/local/tmp/vela && VELA_FONTS_DIR=$PWD/fonts ./vela-app'
```

当时那批数字是 `crates/vela-preview`（已移除）拿 PNG 导出来的，它和现在的 `vela-app` 共用
`vela-ui` 同一块画布；PNG 导出这条路径随之一并去掉，要出图就用 `docs/index.html` 那套样式截图。

在 Mi 11 Pro（mars，SM8350，Android 13）上实测：

| 项目 | 结果 |
|---|---|
| 二进制 | ELF64 aarch64，静态，1.0 MB |
| 渲染 11 页 + 拼版（1080×2400 @3×） | 1.45 s（其中约 0.9 s 是解析 24 MB 字体，每页约 45 ms） |
| 与主机渲染的差异 | 每张 2592000 像素里 **1 个像素差 1 级**（libm 的浮点舍入不同） |

也就是说：**同一份代码，在你的手机 CPU 上算出了同一张图**。`tools/pixdiff.py` 就是干这个比对的。

画到屏幕上这一段已经补上：

1. **DRM 输出** —— 这台设备没有 `/dev/graphics/fb0`，只有 `/dev/dri/card0`；用 dumb buffer + modeset
   在 stock 上真实接管 1440×3200 面板，退出时恢复原 CRTC。
2. **evdev 输入** —— 音量键 / 电源键走 `/dev/input/event*`，和主机预览里的键盘共用一套焦点动作。

这两块已经在真机 root 域里跑通，并打包成 recovery 镜像里的服务；设备画像也已接进运行时，
同一份二进制会在启动时读自己的属性、分区、super 与 /data，而不是写死 mars。

## 界面

十一个页面，中英双语，360×800 dp：

| id | 中文 | English | 内容 |
| --- | --- | --- | --- |
| `home` | 系统状态 | System status | 设备/固件/槽位大卡、温度曲线、四个快捷入口、内置控制台 |
| `install` | 安装系统 | Install system | 六种来源切换（官方包 / GSI / 第三方 ROM / 镜像 / 多系统 rootfs / 配方）、包列表与校验、写入目标、选项、主操作 |
| `progress` | 正在安装 | Installing | 环形进度、速度/剩余/分区计数、实时日志流 |
| `transfer` | 传输 | Transfer | Wi-Fi 状态、下载队列（暂停/续传/校验/落盘）、ADB 接收、四条下载规则 |
| `boot` | 启动管理 | Boot systems | 已装系统列表（官方 / LineageOS / postmarketOS）、下次启动目标、切换与重启、boot.log |
| `storage` | 第二系统空间 | System space | 拖/点/加减三种改法调第二系统的镜像大小，实时显示 /data 占用与剩余，超出就拦住 |
| `tools` | 工具箱 | Toolbox | 备份、文件、终端、ADB、FBE 解密、分区修复、内核日志、USB |
| `settings` | 设置 | Settings | 语言、无线、常亮、锁屏访问、自动关机、重启目标、只读设备信息 |
| `triage` | 诊断台 | Triage | 只读体检：启动链因果图、按严重度排序的结论、每条结论后附原始读数 |
| `timeline` | 变更记录 | Change ledger | 分区级「git log」：每次改动的字节数与哈希、检查点、只回滚差异块 |
| `plan` | 写入预演 | Write plan | 执行前的预算：写哪些分区、多少字节、原块备份多大、哪一步有风险 |

三条主线贯穿全部页面：**只读先于写入**（诊断/预演都不落盘）、**每次写入都可回滚**（原块备份 + 检查点）、
**结论必须带证据**（每条判断后面跟着它读到的原始值）。

### 设计语言

- **暗色仪表盘**：近黑底 `#07080B`，卡片 `#101319`，发丝级描边，22dp 圆角。
- **两种字体分工**：MiSans（中文标题/正文）+ JetBrains Mono（所有遥测数字、日志、标签）。
  标签一律大写英文加字距，中文只出现在标题和用户语言里；Mono 缺字时逐字回退到 MiSans。
- **颜色即语义**：薄荷绿 = 健康/当前，青 = 容量，琥珀 = 需要注意，红 = 失败。
  颜色永远不是唯一编码 —— 同时有图标形状和文字（色盲可用）。
- **读数优先**：等宽数字对齐、`42%`、`912 MiB/s`、`SLOT B` 这类读数比装饰更重要。

## 目录

```
vela/
├─ Cargo.toml                   # workspace
├─ assets/
│  ├─ brand/                    # banner.png / og.png（README 与社交预览）
│  ├─ preview/                  # 11 页截图，README 里用
│  └─ fonts/                    # JetBrains Mono + OFL（中文字体不入库，原因见 README）
├─ crates/
│  ├─ vela-core/                # 与渲染无关的真相：设计令牌、文案、mock 状态
│  │  ├─ tokens.rs              # 调色板、间距、字号
│  │  ├─ i18n.rs                # Lang / pick / Txt（中英成对字符串）
│  │  └─ state.rs               # State：设备、来源与包、系统、日志、诊断、改动、计划、toast
│  ├─ vela-ui/                  # 软件渲染器 + 组件 + 页面
│  │  ├─ canvas.rs / fonts.rs   # tiny-skia 画布（坐标 dp，内部乘 scale）、字重与 CJK 回退
│  │  ├─ icons.rs / logo.rs     # 0..1 方格线稿图标；六种标志
│  │  ├─ action.rs / widgets.rs # 命中区域与动作；状态栏、卡片、chip、进度环、导航、toast
│  │  └─ screens/               # 十一个页面，各自 draw(..) + hits(..)
│  ├─ vela-app/                 # 交互状态机：焦点、跳页、安装流程、toast（纯逻辑，无渲染）
│  ├─ vela-drm/                 # 手机上接管 DRM/KMS：dumb buffer + modeset，退出恢复原 CRTC
│  ├─ vela-io/                  # 边界层：BlockDevice / FrameSink 两个 trait + 内存实现
│  ├─ vela-host/                # 不需要手机的那一半：设备模型、包识别、写入计划、诊断规则
│  └─ vela-cli/                 # vela 命令：inspect / plan / apply / triage / recipe / fetch / update
├─ fixtures/                    # 设备描述（mars.toml / nezha.toml / …）+ 样例包
├─ tools/                       # 打包 recovery、解 boot、设备探测、像素比对（全 Python）
└─ docs/
   ├─ index.html                # 浏览器里的界面预览（11 页，点得动）
   ├─ preview/                  # 预览站的样式与交互（app.css / app.js / fonts）
   ├─ roadmap.md                # 功能路线与「为什么不是堆功能」
   └─ HANDOVER.md               # 本文件
```

渲染器不依赖任何平台 API：`Canvas` 只写进一块 RGBA 缓冲。上设备时把同一块缓冲
交给 fbdev，输入事件换成 evdev 扫描码，页面代码一行不改；同一个 `vela-app` 状态机
同一份逻辑，两种出口：浏览器里那份预览，和手机上的 DRM 面板。

## 构建与预览

需要 Rust（stable）；Windows 上另需 MSVC 链接器。

```powershell
cargo test -q -p vela-core -p vela-ui -p vela-app -p vela-host

# 交叉编译手机端二进制
rustup target add aarch64-unknown-linux-musl
cargo build --release --target aarch64-unknown-linux-musl -p vela-cli
```

界面在浏览器里看：直接打开 `docs/index.html`，或用任意静态服务器指向 `docs/`
（`python -m http.server -d docs 8080`）。逐页的图标、字距、圆角都来自
`crates/vela-core/src/tokens.rs` 与 `crates/vela-ui`，两边改一边就够。

### 宣传片

仓库暂不附带宣传片。要做的话，用 `docs/index.html` 那套样式逐页截图，再用 ffmpeg 合成即可——
成片的颜色、字体、间距和网页预览是同一份。

### 换标志

`crates/vela-ui/src/logo.rs` 里六个 `Mark`：`Sail / Star / Fold / Dial / Vee / Bow`。
当前是 `pub const CURRENT: Mark = Mark::Sail;`（双帆，最初网页里那一版：亮面 + 暗面 + 船底缺口），
改这一行，状态栏、图标、海报、宣传片全跟着换。

字体路径默认读 `assets/fonts`，也可用环境变量 `VELA_FONTS_DIR` 覆盖。

## 不接手机能跑的那一半

界面之外，真正会伤到设备的部分也可以先离线做完 —— 设备用一个文本描述文件代替，
包用文件头识别，写入计划与诊断规则都是纯函数：

```powershell
cargo run -q -p vela-cli -- demo                       # 内置 payload + 内置设备，跑完整条流水线
cargo run -q -p vela-cli -- make-sample fixtures/sample-payload.bin
cargo run -q -p vela-cli -- inspect fixtures/sample-payload.bin
cargo run -q -p vela-cli -- plan fixtures/sample-payload.bin
cargo run -q -p vela-cli -- plan fixtures/sample-payload.bin -d fixtures/nezha-clean.toml
cargo run -q -p vela-cli -- triage -d fixtures/nezha.toml --package fixtures/sample-payload.bin
cargo run -q -p vela-cli -- device -d fixtures/nezha.toml --json
```

| crate | 管什么 |
| --- | --- |
| `vela-host` | `device`（设备模型 + 文本描述解析）、`sha256`（自带实现，流式）、`payload`（60 行 protobuf 走查器解 manifest）、`package`（magic 识别 / sparse 头 / zip 内容）、`plan`（按顺序的写入、共享 super 预算、回滚字节、ETA）、`triage`（六条只读规则，每条都带原始读数） |
| `vela-cli` | 上面这些的命令行外壳；只读，退出码 `0 通过 / 1 计划被阻塞 / 2 用法或 IO` |

两个 fixture 是刻意一对：`fixtures/nezha.toml` 的 super 只剩 41 MiB 且 AVB 关着，
所以 `plan` 会阻塞并给出原因；`fixtures/nezha-clean.toml` 空间充足，同一个包能通过。
诊断规则和写入预演都只依赖这两个文件，因此改规则时不用等设备。

`vela-host` 有 55 个单元测试，覆盖 sha256 的公开向量、protobuf 走查、sparse 展开、
super 预算的累计扣减、槽位命名、配方解析、断点续传的分片计算，以及 fixture 本身能否解析：

```powershell
cargo test -q -p vela-host
```

界面里的数字也来自同一处。`crates/vela-app/src/live.rs` 把 `fixtures/nezha.toml`
**编进二进制**，用 `vela-host` 的规则算诊断结论和空间预算：

- 诊断页的每一条来自 `triage::run`，数字从 `DeviceSpec` 取，不再手写；
- 写入预演算出“放不下 / 接近上限 / 空间足够”，并把主按钮换成不可点的“空间不足 · 先清理”；
- 网页演示里点那个按钮会被拒绝并说明原因，不会假装开始写入。

改 fixture 一行，PNG、网页演示和 CLI 三处同时改变 —— 这是“同一份代码”在数据上也成立。

### 把流程写成文件

`vela-host/src/recipe.rs` 把一次恢复流程读成一个可提交、可审阅、可签名的文本：

```toml
[recipe]
name = "lineage-22.1 on nezha"
summary = "把 LineageOS 装到 slot b，先备份 boot，再切槽"
slot = 1

[[step]]
id = "guard"
action = "require"
codename = "nezha"

[[step]]
id = "boot"
action = "write"
target = "boot_{slot}"
source = "boot_lineage.img"
bytes = "96MiB"
```

```powershell
cargo run -q -p vela-cli -- recipe fixtures/flash-lineage.toml -d fixtures/nezha.toml
```

```
lineage-22.1 on nezha  ·  6 个步骤  ·  slot b
写入预演  lineage-22.1 on nezha → slot b · 2.9 GiB · 00:05
          dry run · 没有写入任何字节
  · 1. boot_b     写入镜像               96 MiB  可回滚 · 已备份原块
  ✗ 2. super      写入镜像              2.8 GiB  空间不足 · 只有 41 MiB · 未备份
原块备份  96 MiB · 回滚 只对备份过的分区可用
! 配方在这个设备上跑不通（卡在 system）
```

六种动作：`require`（机型守卫）、`backup`、`write`、`erase`、`set_slot`、`reboot`。
解析器是手写的 TOML 子集（不引依赖），并且**宁可报错也不猜**：

- 未知 section / key / action 直接报错并给出**行号**，不会静默跳过；
- `id` 必填且唯一（日志和界面都按 id 说话）；
- `reboot` 必须是最后一步；
- `{slot}` 会按目标槽替换，所以一份配方两个槽都能用。

配方和安装包走的是同一个 `Plan` 类型，所以“预演页看到什么”和“配方会做什么”
是同一套计算 —— 差别只在于前者的输入是一个包，后者是一份文件。

安装页的第六个来源就是它：选“配方”只会列出本地配方文件，选中后预演页直接来自
`Recipe::plan`，页脚也会老实写清来源（`配方 fixtures/flash-lineage.toml · 未签名 · 本地手写，先看后做`）。
配方里带 `signed = true` 时界面会写“已附签名 · 尚未接入公钥校验” —— 因为现在确实还没有
公钥在链路里，界面不假装信任。

## 真的开始写：边界层与写入器

到目前为止其余部分都只读。这一块是第一个会改动字节的东西，所以它先立了两个 trait，
而不是先写一套“以后能换掉的 Device”抽象：

```rust
pub trait BlockDevice {
    fn size(&self) -> u64;
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
    fn write_at(&mut self, offset: u64, buf: &[u8]) -> io::Result<()>;
    fn sync(&mut self) -> io::Result<()>;
}

pub trait FrameSink {
    fn size(&self) -> (u32, u32);
    fn present(&mut self, rgba: &[u8]) -> io::Result<()>;
}
```

`crates/vela-io` 里只有这两个 trait 和它们的**内存实现**（`MemoryDisk` / `MemoryFrame`），
没有依赖，也不知道什么是分区表。手机上的实现就是 `open("/dev/block/by-name/…")` 和 fbdev，
换上去不需要动上面任何一层。

`crates/vela-host/src/apply.rs` 是写入器，它对 `Plan` 做三件有承诺的事：

1. **计划被挡住就一个字节都不写** —— 增量包、空间不足、分区不存在，在第一次 write 之前就拒绝；
2. **每个可回滚步骤先备份再写** —— 原块读进备份区，逐块 sha256，写的是哈希过的同一份字节；
3. **任何失败都整体回滚** —— 已完成的步骤按逆序写回原块并 `sync`，然后才返回错误。

`vela apply` 可以现场看这三条：

```text
$ vela apply fixtures/sample-payload.bin -d fixtures/nezha-clean.toml
写入（模拟盘 · 内存）  sample-payload.bin → slot a · 3 个步骤
  ✓ 1. boot             96 MiB  sha256 ab05a5859510  备份 96 MiB
  ✓ 2. system          3.0 GiB  sha256 c914b7e7370a  备份 3.0 GiB
  ✓ 3. vendor          1.0 GiB  sha256 cc26557b507f  备份 1.0 GiB
          全部完成 · 原块备份 4.1 GiB · 每一步都可回滚

$ vela apply fixtures/sample-payload.bin -d fixtures/nezha-clean.toml --fail-at 1048576
写入（模拟盘 · 内存）  sample-payload.bin → slot a · 3 个步骤
  ✗ step 2 (system): injected failure at byte 1048576 — rolled back
          已回滚：盘上的字节和写之前一样
```

默认的“盘”仍是内存盘，大小按计划要写的字节分配（真机 fixture 里 `userdata` 是 512 GiB，
不能真的在笔记本上开这么大）。需要真实 I/O 时用 `--disk-dir <dir>` 写镜像文件，或在手机上
用 `--real --yes` 打开 `/dev/block/by-name/<partition>`；`--backup-dir` 把原块落盘，
失败时从备份逆序回滚。字节从哪来有两种情况，命令会自己说清楚：

```text
$ vela make-tiny fixtures/tiny-payload.bin      # 三个分区，各一个 REPLACE op，共 224 B
$ vela apply fixtures/tiny-payload.bin -d fixtures/nezha-clean.toml
写入（模拟盘 · 内存）  tiny-payload.bin → slot a · 3 个步骤
          数据来源  包内数据（payload.bin 的 op）
  ✓ 1. boot               15 B  sha256 127d87f4409c  备份 15 B
  ✓ 2. system             22 B  sha256 247ee64a97f3  备份 22 B
  ✓ 3. vendor             17 B  sha256 05c731c3bdd3  备份 17 B
```

`tiny-payload.bin` 里的字节就是 `VELA-BOOT-IMAGE` 这些字符串本身，所以上面的 sha256
是**包里的真实字节**的哈希 —— 写入器和 `payload.bin` 的 op 解析已经接上了。

大那个 `sample-payload.bin`（96 MiB + 3.0 GiB + 1.0 GiB）只有清单、没有数据，
用来让预演页的数字像真事；对它执行 `apply` 时写入器拿的是确定性的合成流，
输出里会写 `数据来源  合成流（这个包只有清单，没有数据）`，不会假装字节来自包里。

op 的类型现在只认两种：`REPLACE`（从包里拷）和 `ZERO`（填零）。
`BSDIFF` / `SOURCE_COPY` 这些要旧镜像的类型会直接报错并指出是第几个 op
（`op 1 has type 3: it needs the old image, and this build only writes whole-image ops`），
因为对一个没有旧镜像的设备“猜着修”比拒绝更糟。

## 从网络拿包，也更新自己

官方 OTA 包体动辄 6 GB，手机上的恢复环境不适合边下边算，所以下载放在主机侧：
`crates/vela-host/src/fetch.rs` 用 `curl` 做传输（不引 TLS 依赖），自己管分片、续传和校验。

界面上对应的是第 10 页「传输」：Wi-Fi 状态、下载队列、进度、校验结论，以及四条规则 ——
它把「下载」和「写分区」明确分成两件事：

- 下载只写 `/data` 里的普通文件，**从不下到裸分区**；
- 进度条旁边的结论永远是 `下载中 → 校验中 → sha256 通过`，只有最后一步才算「可以刷」；
- 暂停保留 `.part`，下次从断点续；只有「取消」才真的删掉；
- 「进入安装」把刚校验过的文件交给安装页，走原有的预演流程 —— 下载完成不等于开始写入。

网页演示里这一页会真的跑：点「暂停」进度停住并写「已保留 .part」，点「继续下载」跑到 100%，
校验通过后按钮变成「进入安装」，点了就跳到安装页并选中那个包。

到了安装页，这一行会多一个来源标记：`下载已校验 · 签名校验通过`。
从哪来的写在包名下面，因为「这个包可信吗」有一半是在问「它从哪来的」。

增量包（delta payload）走同一条路，但会被明确挡住：预演页的红条写
`这是增量包，这一版不写它`，主按钮变成不可点的 `增量包 · 只支持完整包`。
原因写在条里 —— 差分包要拿设备上已有的旧镜像来重建，这一版只处理完整包。

```powershell
# 下载 + 校验 + 落盘；有 .part 就续传
cargo run -q -p vela-cli -- fetch https://example.org/ota.zip `
  --to data\in\ota.zip --size 6442450944 --sha256 <hex>

# 只打印计划，不碰网络之外的东西
cargo run -q -p vela-cli -- fetch <url> --to <file> --dry-run
```

三条硬规则：

- **只有校验通过才落盘**：数据先写 `<目标>.part`，sha256 对上了才 `rename` 成正式文件；
  对不上就保留 `.part` 并以退出码 `2` 结束，不会留下一个“看起来下载好了”的坏包。
- **续传按偏移量分片**：`FetchPlan::ranges` 从已有字节开始算，服务端返回长度和请求不一致
  （即忽略 `Range`、回了 200 整包）会被当成错误，而不是悄悄重下或拼错。
- **界面自己不联网**：网页/实机界面只读本地文件；要更新就由主机侧先下载到
  `/data/vela/in`，界面重新 `inspect` 一遍再出计划。这条是设计约束，不是没做。

### 自更新

`fixtures/vela-release.toml` 是一份发布清单（版本号、频道、说明、每个产物的 URL / 大小 / sha256），
`crates/vela-host/src/release.rs` 解析它，`vela update` 拿它和当前版本比对：

```powershell
cargo run -q -p vela-cli -- update --current 0.1.0            # 看有没有新版
cargo run -q -p vela-cli -- update --current 0.1.0 --dry-run  # 只列产物，不下载
```

```
当前  v0.1.0
最新  v0.2.0  · stable 频道
说明  配方来源、计划导出、断点下载与自更新
可更新 · 2 个文件
  img         8 MiB  sha256 000000000000…  https://example.org/vela/0.2.0/vela-recovery.img
  cli         2 MiB  sha256 000000000000…  https://example.org/vela/0.2.0/vela-0.2.0-x86_64-pc-windows-msvc.zip
dry run · 没有下载任何字节
```

版本比较是数字点段比较（`v0.1.0` 和 `0.1.0` 等价），所以仓库上线之后，
发版只是改这份清单 + 上传产物，`vela update` 自己就是更新通道 —— 不需要另一套升级器。
下载复用 `fetch`，因此同样带续传和校验。

## 路线图

1. **阶段一 · UI（已完成）** —— 六页 + 组件库 + 主机预览，纯 mock 数据。
2. **阶段二 · 交互原型（当前）** —— 诊断台/变更记录/写入预演三页、音量键焦点模型、
   确定性动效帧输出。详见 `docs/roadmap.md`。
3. **阶段三 · 设备层** —— fbdev 输出、evdev 输入、按键/触摸焦点、中文字形缓存；
   真机上跑同一套页面，先只读。
4. **阶段四 · 事务写入** —— 原块备份、检查点、差异块回滚、失败自动恢复。
5. **阶段五 · 恢复能力与打包** —— 安装（zip/img/payload）、备份恢复、终端、adb、
   可签名的配方文件，最后与 OEM recovery 打包成可刷入镜像。
6. **阶段六 · 在路上更新** —— 网络下载（已做：`fetch`）、增量 payload、以及仓库上线后的
   自更新通道（已做：`vela update` + 发布清单）。

## 依赖与实现

直接依赖只有 `tiny-skia`（渲染）、`fontdue`（字形）和 `libc`（手机侧系统调用），
传递依赖与字体许可见 `THIRD_PARTY.md`。

## 字体与许可

`assets/fonts/JetBrainsMono-Regular.ttf` 是 JetBrains Mono（SIL OFL 1.1），随包附带
许可文本 `assets/fonts/JetBrainsMono-OFL.txt`。中文字体**不入库**：构建者自行提供
`assets/fonts/MiSans-Regular.ttf`、`MiSans-Medium.ttf`、`MiSans-Semibold.ttf`
（小米 MiSans 的许可要求注明使用、不得改编、不得再分发字体文件，所以本仓库既不携带
这三个文件，也不提供字体子集工具）。界面会在"设置 → 设备信息 → 字体"里写明它实际加载的字体。

代码许可是 **MIT**，见 `LICENSE`（`Copyright (c) 2026 Vela contributors`）。
如果以后需要专利条款，可以改成 MIT/Apache-2.0 双许可。
