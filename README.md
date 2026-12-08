# Vela · 帆座

[![License](https://img.shields.io/github/license/coldreset/vela)](LICENSE)
[![Language](https://img.shields.io/badge/language-Rust-orange)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/platform-Android%20recovery-blue)]()
[![真机验证](https://img.shields.io/badge/真机验证-只读已验%20·%20写入未验-yellow)](#验证状态)

**一个用 Rust 从零写的 Android 恢复环境（recovery）：先把设备状态讲清楚，再动写入。**

Vela 刷进解锁过 Bootloader 的手机后使用。它不做"一键刷机"式的黑箱，
而是把四件事摆在屏幕上：现在在哪个槽位、盘上有什么、上一次改了什么、接下来会发生什么。

## 目录

- [特性](#特性)
- [快速开始](#快速开始)
- [功能一览](#功能一览)
- [验证状态](#验证状态)
- [目录结构](#目录结构)
- [字体与许可](#字体与许可)
- [文档](#文档)
- [参与贡献](#参与贡献)
- [许可证](#许可证)

## 特性

- **只读优先**：每一页读的都是设备的真实数据（槽位、分区、包、流水），不是演示数据。
- **写入有闸门**：只有"非活动槽的物理分区"和"非 VABC 设备的 super 原地回填"允许写；
  写之前先备份原块，失败自动回滚。
- **先看后做**：任何写入都先出预演，再二次确认。
- **做不了就说原因**：加密的 `/data`、VABC 的 super、缺件的 Wi-Fi，界面会写明缺什么，而不是假装成功。
- **一份逻辑，两种出口**：同一套软件渲染器既能在主机上出图，也能在手机的 DRM 面板上跑。
- **不依赖第三方打包工具**：recovery 镜像由仓库自带的 Python 工具打包。

## 快速开始

### 环境要求

- Rust（stable）
- 中文字体：仓库**不携带**中文字体，需要自行把 `MiSans-Regular.ttf`、`MiSans-Medium.ttf`、
  `MiSans-Semibold.ttf` 放到 `assets/fonts/`（原因见[字体与许可](#字体与许可)）

### 构建与测试

```bash
cargo test -q -p vela-core -p vela-ui -p vela-app -p vela-host   # 202 个测试
cargo build --release -p vela-drm --target aarch64-unknown-linux-musl   # 手机二进制
cargo run -q -p vela-cli -- triage -d fixtures/mars.toml         # 不接手机也能跑诊断
```

### 打包到手机

`tools/pack-recovery.py` 把 Vela 打进 recovery ramdisk，由原厂 init 启动。
它只读一个镜像文件、写一个镜像文件，**不碰任何分区**；是否刷入由你决定。

```bash
python tools/pack-recovery.py --inspect recovery.img            # 先看头信息
python tools/pack-recovery.py --base recovery.img \
    --vela target/aarch64-unknown-linux-musl/release/vela-drm \
    --fonts assets/fonts --out vela-recovery.img \
    --start-on property:init.svc.recovery=running --stop-recovery \
    --seclabel u:r:recovery:s0
```

用 `fastboot boot vela-recovery.img` 可以先临时启动验证，不写分区。

## 功能一览

| 页面 | 做什么 |
|---|---|
| 系统状态 | 槽位、电量、温度、存储、快捷入口、实时控制台 |
| 安装系统 | 扫描 `/data/vela/in`，识别格式/大小/SHA，按当前设备出写入预演 |
| 启动管理 | 选下次启动的系统，两次点击切换并重启 |
| DSU 访客 | 安装 / 启用 / 停用 / 擦除 GSI 访客 |
| 工具箱 | 备份与恢复、文件浏览、只读终端、USB 与 ADB、分区修复、内核日志、FBE 诊断 |
| 设置 | 语言、时区、无线网络、重启、设备信息（含实际加载的字体） |
| 诊断台 | 只读诊断与启动链 |
| 变更记录 | 回滚池 + 改动流水 |
| 传输 | 下载队列：续传 `.part`，sha256 对上才算可刷 |
| 配方 | 恢复流程文件；只有签名校验通过的才能执行 |

## 验证状态

开发机是 Xiaomi 11 Pro（mars，2 槽，VABC，AVB 关，FBE 开），2026-12-09 用 `fastboot boot` 启动打包镜像实测。

- **已在真机验证**：界面能起来并操作；文件浏览、内核日志、FBE 诊断、分区只读检查、诊断台、
  变更记录空状态、时区、语言切换、USB 模式切换、只读终端（查看命令可执行，写入命令被拒绝）。
- **本轮未能复验**：安装写入、备份与恢复、回滚、配方执行、下载队列。它们都要往 `/data` 落盘，
  而当前测试镜像里 `/data` 是 FBE 加密、recovery 解不开，界面会如实拒绝。
  项目早期曾在真机上验证过写入与恢复（`dtbo_b` 的 4 KiB 与整分区、`boot_b` 的 4 KiB 与 192 MiB），
  记录在 [`docs/HANDOVER.md`](docs/HANDOVER.md)；那之后代码改动很大，本轮没有重新验证。
- **按设计拒绝**：super / 逻辑分区写入（VABC 设备的逻辑分区只以 COW 快照存在）。
- **依赖环境**：Wi-Fi 需要 recovery 里有无线网卡驱动、`wpa_supplicant`、`wpa_cli` 和 DHCP 客户端；
  没有时，无线网络页会列明缺什么并拒绝扫描。
- **本机限制**：`fastboot boot` 在普通模式下使用传入的 ramdisk，在 recovery 模式下使用设备自己的
  ramdisk，所以正式镜像要作为 recovery 启动，必须写进 boot 分区。

## 目录结构

```
crates/vela-core     与渲染无关的真相：设计令牌、文案、状态
crates/vela-ui       软件渲染器 + 组件 + 页面（命中区域与绘制同源）
crates/vela-app      交互状态机：焦点、跳页、安装流程、写入闸门
crates/vela-io       边界层：BlockDevice / FrameSink
crates/vela-host     设备模型、包识别、写入计划、写入器、诊断、签名校验
crates/vela-drm      手机侧：DRM/KMS 输出与 evdev 输入
crates/vela-cli      命令行：inspect / plan / apply / triage / recipe / fetch / update
tools/               设备探测、recovery 打包、像素比对
docs/                交接文档与路线图
```

## 字体与许可

- `assets/fonts/JetBrainsMono-Regular.ttf` 是 JetBrains Mono（SIL OFL 1.1），随包附带
  [`assets/fonts/JetBrainsMono-OFL.txt`](assets/fonts/JetBrainsMono-OFL.txt)。
- **中文字体不入库**：小米 MiSans 的许可要求注明使用、不得改编、不得再分发字体文件，
  所以本仓库既不携带这三个文件，也不提供字体子集工具；界面会在"设置 → 设备信息 → 字体"里
  写明它实际加载的字体。
- 全部第三方依赖与许可见 [`THIRD_PARTY.md`](THIRD_PARTY.md)。

## 文档

- [`docs/HANDOVER.md`](docs/HANDOVER.md)：整体交接——所有功能、真假分级、真机实测、踩过的坑。
- [`docs/roadmap.md`](docs/roadmap.md)：路线图。

## 参与贡献

欢迎提 Issue 与 Pull Request。改动前请先跑一遍测试：

```bash
cargo test -q -p vela-core -p vela-ui -p vela-app -p vela-host
```

界面遵循两条规矩：数值照实显示；做不了的事要写明原因。

## 许可证

代码以 **MIT** 授权，见 [`LICENSE`](LICENSE)。
