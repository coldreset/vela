<p align="center">
  <img src="assets/brand/banner.png" alt="Vela · 帆座" width="100%">
</p>

<h3 align="center">先把设备状态讲清楚，再动写入。</h3>

<p align="center">
  一个用 <b>Rust</b> 从零写的 Android 恢复环境（recovery）。<br>
  刷进解锁过 Bootloader 的手机后，它把四件事摆在屏幕上：<br>
  <b>在哪个槽位 · 盘上有什么 · 上一次改了什么 · 接下来会发生什么</b>。
</p>

<p align="center">
  <a href="https://github.com/coldreset/vela/actions/workflows/ci.yml"><img src="https://github.com/coldreset/vela/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/coldreset/vela?color=3BE3A8&label=license" alt="License"></a>
  <img src="https://img.shields.io/badge/rust-stable-B7410E?logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/platform-Android%20recovery-56C8FF" alt="Platform">
  <img src="https://img.shields.io/badge/%E7%9C%9F%E6%9C%BA%E9%AA%8C%E8%AF%81-%E5%8F%AA%E8%AF%BB%E5%B7%B2%E9%AA%8C%20%C2%B7%20%E5%86%99%E5%85%A5%E6%9C%AA%E9%AA%8C-FFB44D" alt="真机验证">
</p>

<p align="center">
  <a href="https://coldreset.github.io/vela/"><b>在线预览界面 →</b></a>
  　·　<a href="docs/HANDOVER.md">交接文档</a>
  　·　<a href="docs/roadmap.md">路线图</a>
  　·　<a href="THIRD_PARTY.md">第三方许可</a>
</p>

---

## 长什么样

<p align="center">
  <img src="assets/preview/home.png" width="200" alt="系统状态">
  <img src="assets/preview/install.png" width="200" alt="安装系统">
  <img src="assets/preview/transfer.png" width="200" alt="传输">
</p>
<p align="center">
  <sub><b>系统状态</b>　真机读数，不是演示值　　<b>安装系统</b>　先预演，再写　　<b>传输</b>　续传与校验</sub>
</p>

<p align="center">
  <img src="assets/preview/triage.png" width="200" alt="诊断台">
  <img src="assets/preview/tools.png" width="200" alt="工具箱">
  <img src="assets/preview/timeline.png" width="200" alt="变更记录">
</p>
<p align="center">
  <sub><b>诊断台</b>　只给结论和证据　　<b>工具箱</b>　八个入口，各是一个浮层　　<b>变更记录</b>　写过的都能回滚</sub>
</p>

11 页，360×800 dp，中英双语。上面的图是 2026-12-11 在小米 11 Pro（mars）上由
`vela-drm --frame` 直接画进帧缓冲、再读回来存成 PNG 的原图（1440×3200，缩到 200px 宽）；
数据是这台机器当时的真实读数（37 GiB / 222 GiB、super 剩 2.0 GiB、`vbmeta_a` flags 0x3）。
不是网页模拟，也不是设计稿。其余五页（预演、写入、启动、存储、设置）在 `assets/preview/` 里各有一张。

[能点的互动预览 →](docs/index.html)　·　[随手抓的一页真机原图 →](assets/preview/home.png)

## 它是什么

Vela 不做"一键刷机"式的黑箱。它先读，再问，最后才写：

- **只读优先** — 每一页读的都是设备真实数据（槽位、分区、包、流水），不是演示数据。
- **写入有闸门** — 只允许「非活动槽的物理分区」和「非 VABC 设备的 super 原地回填」；
  写前先备份原块，失败自动回滚。
- **先看后做** — 任何写入都先出预演（逐分区写什么、多大、可不可回滚），再二次确认。
- **做不了就说原因** — 加密的 `/data`、VABC 的 super、缺件的 Wi-Fi，界面写明缺什么，而不是假装成功。
- **一份逻辑，两种出口** — 同一套软件渲染器既能在主机上出图，也能在手机的 DRM 面板上跑。
- **不依赖第三方打包工具** — recovery 镜像由仓库自带的 Python 工具打包。

## 快速开始

**环境**：Rust（stable）；中文字体需自备——仓库**不携带**中文字体，把
`MiSans-Regular.ttf`、`MiSans-Medium.ttf`、`MiSans-Semibold.ttf` 放进 `assets/fonts/`
（原因见[字体与许可](#字体与许可)）。

```bash
# 290 个测试，不接设备
cargo test -q --workspace

# 手机二进制（静态链接 aarch64）
cargo build --release -p vela-drm --target aarch64-unknown-linux-musl

# 不接手机也能跑一遍诊断
cargo run -q -p vela-cli -- triage -d fixtures/mars.toml
```

### 打包成 recovery 镜像

[`tools/pack-recovery.py`](tools/pack-recovery.py) 把 Vela 塞进 recovery ramdisk，由原厂 init 启动。
它只读一个镜像、写一个镜像，**不碰任何分区**；是否刷入由你决定。

```bash
python tools/pack-recovery.py --inspect recovery.img          # 先看头信息

python tools/pack-recovery.py --base recovery.img \
    --vela target/aarch64-unknown-linux-musl/release/vela-drm \
    --fonts assets/fonts --out vela-recovery.img \
    --start-on property:init.svc.recovery=running --stop-recovery \
    --seclabel u:r:recovery:s0 --android-version 13:2023-12-01
```

`--android-version` 改的是 ramdisk 里 `prop.default` 的版本号与安全补丁级别。TWRP 这类 ramdisk 写着
`release=127`、`security_patch=2099-12-31`，keymaster TA 会把它算进密钥绑定，于是解 `/data` 时回
`-62 KEY_REQUIRES_UPGRADE`；填成这台机器 Android 里 `getprop` 的真实值就能解开（详见
[`docs/notes/fbe-data-key.md`](docs/notes/fbe-data-key.md) 第 6.6 节）。

先临时启动验证，不写分区：

```bash
fastboot boot vela-recovery.img
```

> 正式使用时镜像要写进 boot 分区：`fastboot boot` 在普通模式下用传入的 ramdisk，
> 在 recovery 模式下用设备自己的 ramdisk。

## 功能一览

| 页面 | 做什么 |
|---|---|
| 系统状态 | 槽位、电量、温度、存储、快捷入口、实时控制台 |
| 安装系统 | 扫描 `/data/vela/in`，识别格式 / 大小 / SHA，按当前设备出写入预演 |
| 写入预演 | 逐分区：写什么、多大、原块备份、可不可回滚、预估耗时 |
| 正在安装 | 环形进度、速度、剩余时间、分区分项、`install.log` |
| 传输 | 下载队列：续传 `.part`，sha256 对上才算可刷 |
| 启动管理 | 选下次启动的系统（官方槽位 / DSU 访客），两次点击切换 |
| DSU 访客 | 安装 / 启用 / 停用 / 擦除 GSI 访客，独立 userdata |
| 工具箱 | 备份与恢复、文件浏览、只读终端、USB 连接（ADB 与功能组合）、FBE 解密、分区修复、内核日志、存储概览；分区修复同时有一次性入口 `vela-drm --fsck <分区> [--repair]` |
| 诊断台 | 只读诊断：结论 + 启动链 + 最多 3 条发现，报告写成 `logs_dir/triage-<时间>.md`（也有 `vela-drm --report`） |
| 变更记录 | 回滚池（`/data/vela/backup`）+ 改动流水（`ledger.log`） |
| 设置 | 语言、时区、无线网络、电源（重启到系统 / bootloader / recovery，或关机）、设备只读信息 |

写入之外还有「配方」：恢复流程写成一个文件，只有签名校验通过的才能执行。

## 验证状态

开发机是 **Xiaomi 11 Pro**（`mars`，2 槽，VABC，AVB 关，FBE 开）。
2026-12-09 用 `fastboot boot` 启动打包镜像实测；2026-12-10 在同一台机器上打通 `/data` 解密（Android 侧实测，非 recovery）；2026-12-11 在 Android 里用 `vela-drm --frame` 把 11 页全部重画了一遍，README 上的图就是这批；同一天在 recovery 里（原厂 `init` 拉起打包镜像）实测：界面能点、电量读数正确、`/data` 已解密并只读挂载。

| | 内容 |
|---|---|
| ✅ 已验（真机） | 界面能起来并操作；文件浏览、内核日志、分区只读检查、诊断台、变更记录空状态、时区、语言切换、USB 模式切换、只读终端（查看可执行，写入被拒绝）、存储概览（127 个卷，最近挂载的排在前面，`/metadata` 的已用容量读得出来）、电源面板、USB 面板与存储概览面板的渲染 |
| ✅ 已验（真机，/data 解密） | 从 `/metadata` 的五个文件走到 `/dev/block/mapper` 上一个可读 f2fs：推导 appId → keymaster `begin`/`update`/`finish` 拿到存储密钥 blob → `exportKey` 拿 68 字节内核材料 → `dm-default-key` 建映射 → 验偏移 1024 的 f2fs 魔数 → 只读挂载后列出真实目录。机制见 [`docs/notes/fbe-data-key.md`](docs/notes/fbe-data-key.md) |
| ✅ 已验（真机，recovery 里挂 `/data`） | 打包进 TWRP 的 ramdisk、由原厂 `init` 拉起之后，`/proc/mounts` 里 `/dev/block/mapper/vela_data` 挂到 `/data`，f2fs 只读、`norecovery`；系统状态页显示 222 GiB 里已用 37 GiB，FBE 面板写「已解密，只读挂载」。要点是 ramdisk 的版本属性要填对（见上文 `--android-version`），并且 `stop recovery` 必须晚于触摸节点出现——抢在开机 2 秒时接管面板会让触摸、电量、keymaster 一起失败，见 [`docs/notes/fbe-data-key.md`](docs/notes/fbe-data-key.md) 第 6.7 节 |
| ✅ 已验（真机，写入链） | 2026-12-11 在 `dtbo_b` 上跑了六项，每步都用 md5 对照：`disk-test --yes`（尾 4 KiB 写后还原）、`disk-test --yes --full`（整 25,165,824 B 写后还原，sha256 对得上）、`apply --real --yes`（4 KiB 真写，原块进 `/data/vela/backup/00-dtbo.bak`）、`apply --chunk 2048 --fail-at 2048`（第二块注入失败 → `rolled back`，盘上字节与写之前一致）、`restore --from 00-dtbo.bak`、`apply` 到 `never_write` 里的 `boot_b`（被拒，exit 2） |
| ✅ 已验（真机，界面备份 → 恢复的完整回路） | 2026-12-11 在 `dtbo_b` 上从工具箱走完：备份页 > 开始备份 > 落成 `dtbo_b.img`（25,165,824 B）与 `dtbo_b.sha256`；恢复页认它是「可恢复」> 二次确认 > 写回分区。对账：`dtbo_b.img` 的 sha256 与分区 sha256 都是 `97ebd40c…`，分区 md5 仍是 `c06ba874…`（写回的是同一份字节），`/data/vela/ledger.log` 记下 `restore backup dtbo_b`。这一步还定下两件事：备份前要把只读挂着的 `/data` 切成可写（`mount -o remount,rw /data`），报错要整段换行显示而不是截断 |
| ✅ 已验（真机，配方执行） | 2026-12-11 在 recovery 里用 `vela-drm --recipe-worker` 跑同一份配方文件：签名正确的执行成功（`1 steps · 25165824 bytes · backup 25165824`），`dtbo_b` 的 md5 从 `c06ba874…` 变成源镜像的 `f231f7a8…`；签名对不上的回「签名校验失败」；没有 `.sig` 的回「配方没有 `.sig` 签名文件 · 不会执行」，两种都不会碰分区。原块已进 `/data/vela/backup`，写回后 md5 恢复成 `c06ba874…`，`ledger.log` 记下 `write_image recipe dtbo_b 25165824 82b4dd20… 1` |
| ✅ 已验（真机，分区修复与报告导出） | 2026-12-11 在 recovery 里（`fastboot boot` 的调试镜像，adb 可用）跑 `vela-drm --fsck`：`--fsck cust` 对真实但未挂载的 ext4 跑只读检查，exit 0、0.1 s；把 `/metadata` 拷进内存、用 loop 设备挂上、把超级块的空闲块计数改成 0 之后，只读检查报 `Free blocks count wrong (0, counted=2805)`，`--repair` 修完 exit 0，镜像 md5 从 `ad2d2a9d…` 变成 `220e3ed5…`，再检查一次干净。`vela-drm --report` 写出的 `triage-<时间>.md` 与界面同一条路径，内容是真机读数（`固件: 未知` 是因为 recovery 的 prop 描述的是 TWRP，不是整机；`/data 未挂载` 也是如实说）。界面按钮也点过：v20 镜像里点「导出报告」，落成 `/metadata/vela/logs/triage-20261210-2227.md`（780 B——`/data` 是只读挂载时自动退到 `/metadata`），同一时刻 `vela.log` 里留下 `export: … (780 bytes)`，重启回 Android 后两处对得上；文件名的时间戳按 `persist.sys.timezone` 取本地时间，不再像 recovery 的 `date` 那样给 UTC。已知上限：主超级块被毁、且文件系统里没有备用超级块时修不了（这个 16 MiB 的 `metadata` 就没有），只读检查用 exit code 也不一定报得出来 |
| ⏳ 本轮未复验 | 下载队列——写入原语（写、备份、回滚、还原、拒写闸门）、界面备份/恢复与配方执行都已验过，剩下的只有「从网络把一个包拉下来再写」这半段。项目早期在真机上验过 `boot_b` 的 4 KiB 与 192 MiB，记录在 [`docs/HANDOVER.md`](docs/HANDOVER.md) |
| 🚫 按设计拒绝 | super / 逻辑分区写入（VABC 设备的逻辑分区只以 COW 快照存在） |
| 🚫 环境不允许 | Wi-Fi 在这台机器的 recovery 里做不到：我们镜像跑 TWRP 的 `5.4.61` 内核，厂商模块按原厂 `5.4.233` 编（`insmod` 必失败），而换回原厂 GKI 内核又起不来（112 个驱动在 `vendor_boot` 里，两次镜像都静默回落 Android）。无线网络页会写明这一点并拒绝扫描；真要用网络得走 Android 形态。`/data` 解密需要这台机器的 keymaster 服务在跑、`/metadata` 可读 |

## 架构

```
crates/vela-core     与渲染无关的真相：设计令牌、文案、状态
crates/vela-ui       软件渲染器 + 组件 + 页面（命中区域与绘制同源）
crates/vela-app      交互状态机：焦点、跳页、安装流程、写入闸门
crates/vela-io       边界层：BlockDevice / FrameSink
crates/vela-host     设备模型、包识别、写入计划、写入器、诊断、签名校验
crates/vela-drm      手机侧：DRM/KMS 输出与 evdev 输入
crates/vela-cli      命令行：inspect / plan / apply / triage / recipe / fetch / update
tools/               设备探测、recovery 打包、像素比对
docs/                交接文档、路线图、实验笔记、网页版界面预览
profiles/            机型描述（分区表、加密方式、哪些分区永不写）
```

界面遵循两条规矩：**数值照实显示；做不了的事要写明原因。**

## 文档

- [`docs/HANDOVER.md`](docs/HANDOVER.md) — 整体交接：所有功能、真假分级、真机实测、踩过的坑。
- [`docs/roadmap.md`](docs/roadmap.md) — 路线图：三条主线（可撤销 / 可诊断 / 可复现）与阶段表。
- [`docs/fbe-notes.md`](docs/fbe-notes.md) — 机制笔记：`/data` 上叠着哪几层钥匙、失败现象怎么判、什么条件下才解得开。
- [`docs/notes/fbe-data-key.md`](docs/notes/fbe-data-key.md) — 本项目真机跑通的那条解密链：五个密钥文件、appId 推导、keymaster 三步调用、`dm-default-key` 三个 feature、界面怎么显示结果。
- [`docs/notes/hidl-wire.md`](docs/notes/hidl-wire.md) — HIDL over hwbinder 的线格式：令牌、对象表、`hidl_vec`/`hidl_string`、`KeyParameter`、事务码，以及排错用的判据。
- [`docs/notes/device-experiments.md`](docs/notes/device-experiments.md) — 真机实验记录：每次读到的原始数值与由此得出的结论。
- [`docs/porting.md`](docs/porting.md) — 换一台机型要改哪里：profile 的每个键（写错键会直接报错）、照真机读数怎么填、验证到哪一步才算验完。
- [`profiles/mars.profile`](profiles/mars.profile) — 已适配机型（Xiaomi 11 Pro / mars）的机器描述。
- [`docs/index.html`](docs/index.html) — 浏览器版界面预览（11 页，点得动，HTML 复刻）。
- [`THIRD_PARTY.md`](THIRD_PARTY.md) — 全部第三方依赖与许可。

## 参与贡献

欢迎 Issue 与 Pull Request。改完请先跑一遍：

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --target x86_64-unknown-linux-gnu --locked -- -D warnings
cargo test --workspace --locked
```

`main` 是受保护分支：上面三项检查（另有一项隐私扫描）全绿才能合入。发布只认 tag——
推一个 `v*` 标签，`release.yml` 会先重跑这三项，再构建 `aarch64-unknown-linux-musl`
的静态二进制、打 tarball，并把 `SHA256SUMS.txt` 一起附在 Release 里。

## 字体与许可

- `assets/fonts/JetBrainsMono-Regular.ttf` 是 JetBrains Mono（SIL OFL 1.1），随包附带
  [`assets/fonts/JetBrainsMono-OFL.txt`](assets/fonts/JetBrainsMono-OFL.txt)。
- **中文字体不入库**：小米 MiSans 的许可要求注明使用、不得改编、不得再分发字体文件，
  所以仓库既不携带这三个文件，也不提供字体子集工具；「设置 → 设备信息 → 字体」会写明实际加载了什么。

代码以 **MIT** 授权，见 [`LICENSE`](LICENSE)。

<p align="center">
  <sub>VELA · 帆座 — 先把设备状态讲清楚，再动写入。</sub>
</p>
