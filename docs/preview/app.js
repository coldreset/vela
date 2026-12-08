/* Vela web preview.
 *
 * A browser-only rendering of the recovery UI: same 360x800 dp geometry, same
 * design tokens, same page set as crates/vela-ui. It talks to nothing — every
 * number here is sample data — so it can sit in docs/ and be served by GitHub
 * Pages without a build step.
 */

const PAGES = [
  { id: "home",     zh: "系统状态", en: "System status", note: "设备主卡、四个快捷入口，以及一段实时控制台。" },
  { id: "install",  zh: "安装系统", en: "Install system", note: "本地包扫描、格式与 SHA-256，按真实设备出预演。" },
  { id: "plan",     zh: "写入预演", en: "Write plan",    note: "先看后做：逐分区写什么、能不能回滚、空间够不够。" },
  { id: "progress", zh: "正在安装", en: "Installing",    note: "环形进度、速度、分区计数与 install.log。" },
  { id: "transfer", zh: "传输",     en: "Transfer",      note: "下载队列、断点续传、校验通过才允许安装。" },
  { id: "boot",     zh: "启动管理", en: "Boot systems",  note: "两个系统的真实卡片，切换要两次点击。" },
  { id: "storage",  zh: "DSU 访客", en: "DSU guest",     note: "只读显示 DSU 状态与独立 userdata 的占用。" },
  { id: "tools",    zh: "工具箱",   en: "Toolbox",       note: "八个瓦片，点开是各自的浮层（文件、终端、备份……）。" },
  { id: "triage",   zh: "诊断台",   en: "Triage",        note: "只读诊断：结论、启动链、最多三条发现。" },
  { id: "timeline", zh: "变更记录", en: "Change ledger", note: "回滚池 + 每次写入流水，最新在前。" },
  { id: "settings", zh: "设置",     en: "Settings",      note: "语言、时区、无线网络、重启与设备只读信息。" },
];

const st = {
  page: "home",
  armed: "",
  sheet: null,
  toast: null,
  sel: 1,
  pct: 0,
  bootNext: "a",
  log: [
    ["ok", "probe: /dev/block/by-name ok · 41 分区"],
    ["ok", "slot: a (running) · b (bootable)"],
    ["dim", "avb: 未校验 · verity: 未挂载"],
    ["ok", "battery 68% · 36.4 °C · 充电中"],
    ["dim", "ledger: /data/vela/ledger.log · 12 行"],
  ],
};

const PKGS = [
  { name: "dtbo_b.img", size: "8.0 KiB", fmt: "raw · 单分区", part: "dtbo_b", ok: true, sha: "97ebd40c21a4f6e3" },
  { name: "system_b.img", size: "64.0 MiB", fmt: "raw · 单分区", part: "system_b", ok: true, sha: "4c1f0ab9de8821c7" },
  { name: "payload.bin", size: "1.9 GiB", fmt: "payload · VABC", part: "system_b, vendor_b", ok: false, sha: "a71c88e0b40d9f52" },
];

/* ------------------------------------------------------------------ icons */

function icon(name) {
  const p = {
    status: "M4 13h3l2 5 3-11 2 6h6",
    install: "M12 4v10m0 0 4-4m-4 4-4-4M5 19h14",
    boot: "M12 3v9m5-6a7 7 0 1 1-10 0",
    tools: "M4 7h7v7H4zM13 13h7v7h-7z",
    settings: "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM12 2v3m0 14v3M2 12h3m14 0h3",
    disk: "M4 6h16v5H4zM4 13h16v5H4zM7 8.5h.01M7 15.5h.01",
    file: "M7 3h7l4 4v14H7zM14 3v4h4",
    term: "M4 6h16v12H4zM7 10l3 2-3 2",
    usb: "M12 3v10m0 0-3-2m3 2 3-2M6 17h12",
    warn: "M12 4l9 16H3zM12 10v4m0 3h.01",
    check: "M4 12l5 5L20 6",
    backup: "M12 4v10m0 0 4-4m-4 4-4-4M5 19h14",
    box: "M4 8h16v12H4zM4 8l2-4h12l2 4M10 12h4",
    log: "M5 8h14M5 13h9M5 18h6",
    lock: "M7 11V8a5 5 0 0 1 10 0v3M5 11h14v9H5z",
    wrench: "M14 4a4 4 0 0 0 5 5l-9 9H6v-4z",
    wifi: "M2 9a16 16 0 0 1 20 0M6 13a10 10 0 0 1 12 0M10 17a4 4 0 0 1 4 0",
  }[name];
  return '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="' + p + '"/></svg>';
}

/* ---------------------------------------------------------------- helpers */

const esc = (s) => String(s).replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" }[c]));
const row = (k, v) => '<div class="row"><span class="k">' + k + '</span><span class="v">' + v + "</span></div>";
const kv = (k, v) => '<div class="k">' + k + '</div><div class="v">' + v + "</div>";
const head = (no, title, sub) =>
  '<div class="pagehead"><div class="eyebrow">' + no + "</div><h1>" + title + "</h1>" +
  (sub ? "<p>" + sub + "</p>" : "") + "</div>";

/* ----------------------------------------------------------------- pages */

const SCREENS = {
  home() {
    const quick = [
      ["install", "安装系统", "dtbo_b.img 已选 · 8 KiB", "install"],
      ["boot", "启动管理", "A 槽运行中 · DSU 未装", "boot"],
      ["backup", "备份与恢复", "/data 可用 · 2 个备份", "backup"],
      ["term", "终端", "shell 已找到 · 只读", "terminal"],
    ];
    return (
      head("01 / SYSTEM", "系统状态", "小米 11 Pro · mars · A 槽运行中") +
      '<div class="card">' +
        '<div class="label">设备</div>' +
        '<div class="kv">' +
          kv("型号", "Mi 11 Pro") + kv("SOC", "SM8350") + kv("固件", "V14.0.6") +
          kv("槽位", "a · 运行中") + kv("电量", "68% · 充电中") + kv("温度", "36.4 °C") +
          kv("存储", "41.2 GiB 空闲") +
        "</div>" +
      "</div>" +
      '<div class="tiles">' +
        quick.map(([ic, t, s, act]) =>
          '<button class="tile" data-act="' + (act === "backup" || act === "terminal" ? "sheet:" + act : "go:" + act) + '">' +
            icon(ic) + "<span>" + t + '</span><span class="sub">' + s + "</span>" +
          "</button>").join("") +
      "</div>" +
      '<div class="card well">' +
        '<div class="label">控制台 · 实时</div>' +
        '<div class="console">' +
          st.log.map(([k, t]) => '<div class="' + (k === "ok" ? "b" : k) + '">' + esc(t) + "</div>").join("") +
        "</div>" +
      "</div>"
    );
  },

  install() {
    const p = PKGS[st.sel];
    return (
      head("02 / INSTALL", "安装系统", "本地扫描 /data/vela/in · 3 个包") +
      '<div class="card">' +
        '<div class="label">包</div>' +
        PKGS.map((pk, i) =>
          '<div class="row" data-act="sel:' + i + '" style="cursor:pointer;' +
          (i === st.sel ? "color:var(--mint)" : "") + '">' +
          '<span class="k" style="font-family:var(--mono);font-size:12px;' +
          (i === st.sel ? "color:var(--mint)" : "color:var(--muted)") + '">' + pk.name + "</span>" +
          '<span class="v">' + pk.size + "</span></div>").join("") +
      "</div>" +
      '<div class="card">' +
        '<div class="label">' + p.name + "</div>" +
        '<div class="kv">' +
          kv("格式", p.fmt) + kv("大小", p.size) + kv("目标分区", p.part) +
          kv("SHA-256", p.sha + "…") +
        "</div>" +
        '<div class="chips" style="margin-top:12px">' +
          (p.ok ? '<span class="chip ok">可预演</span>' : '<span class="chip bad">super 写入未开放</span>') +
          '<span class="chip info">备份已就绪</span>' +
        "</div>" +
        '<div style="height:14px"></div>' +
        (p.ok
          ? '<button class="btn" data-act="go:plan">预演写入</button>'
          : '<button class="btn" disabled>预演写入（该包不可写）</button>') +
      "</div>"
    );
  },

  plan() {
    const p = PKGS[st.sel];
    const armed = st.armed === "apply";
    return (
      head("11 / PLAN", "写入预演", "先看后做 · 不改设备任何字节") +
      '<div class="card">' +
        '<div class="label">逐分区</div>' +
        row("目标", p.part + " · 非活动槽") +
        row("写入", p.size) +
        row("原块备份", p.size) +
        row("可回滚", '<span style="color:var(--mint)">是</span>') +
        row("预估耗时", "0.4 s") +
      "</div>" +
      '<div class="card">' +
        '<div class="label">风险</div>' +
        '<div class="chips"><span class="chip ok">空间够</span><span class="chip info">差量包未启用</span></div>' +
        '<p class="sub" style="margin:12px 0 0;line-height:1.7">/data 剩余 41.2 GiB，本次写入 8 KiB，余量充足。' +
        "原块会落到 /data/vela/backup，可随时回滚。</p>" +
      "</div>" +
      '<button class="btn ' + (armed ? "arm" : "") + '" data-act="apply">' +
        (armed ? "再点一次确认写入" : "确认执行") +
      "</button>" +
      '<button class="btn ghost" data-act="go:install">返回</button>'
    );
  },

  progress() {
    const p = st.pct;
    const r = 78, c = 2 * Math.PI * r;
    return (
      head("03 / INSTALLING", "正在安装", "dtbo_b · 1/1 分区") +
      '<div class="card" style="display:grid;place-items:center;padding:24px 16px">' +
        '<div class="ring">' +
          '<svg width="190" height="190" viewBox="0 0 190 190">' +
            '<circle cx="95" cy="95" r="' + r + '" stroke="rgba(255,255,255,.07)" stroke-width="9" fill="none"/>' +
            '<circle cx="95" cy="95" r="' + r + '" stroke="#3be3a8" stroke-width="9" fill="none" ' +
              'stroke-linecap="round" stroke-dasharray="' + c + '" ' +
              'stroke-dashoffset="' + (c * (1 - p / 100)) + '" transform="rotate(-90 95 95)"/>' +
            '<text x="95" y="102" text-anchor="middle" fill="#eef2f8" font-family="JetBrains Mono, monospace" ' +
              'font-size="34">' + Math.round(p) + "%</text>" +
          "</svg>" +
        "</div>" +
        '<div class="sub" style="margin-top:8px">' +
          (p >= 100 ? "写入完成 · 校验通过" : "写入 " + (p * 0.08).toFixed(2) + " KiB / 8 KiB · 1.2 MiB/s") +
        "</div>" +
      "</div>" +
      '<div class="card well">' +
        '<div class="label">install.log</div>' +
        '<div class="console">' +
          '<div>open /dev/block/by-name/dtbo_b</div>' +
          '<div>backup 8192 B -> /data/vela/backup/dtbo_b.bak</div>' +
          '<div>read 8192 B from dtbo_b.img</div>' +
          (p > 30 ? '<div class="b">sha256 ok · 97ebd40c21a4f6e3</div>' : "") +
          (p > 60 ? "<div>write 8192 B @ 0</div>" : "") +
          (p > 90 ? '<div class="b">sync ok</div>' : "") +
          (p >= 100 ? '<div class="b">ledger: write_image dtbo_b 8192</div>' : "") +
        "</div>" +
      "</div>" +
      (p >= 100 ? '<button class="btn" data-act="go:home">完成</button>' : "")
    );
  },

  transfer() {
    return (
      head("04 / TRANSFER", "传输", "Wi-Fi 未连接 · 队列 1 项") +
      '<div class="card tap" data-act="sheet:wifi">' +
        '<div class="label">无线网络</div>' +
        row("状态", '<span style="color:var(--amber)">未连接</span>') +
        row("SSID", "—") +
        row("地址", "—") +
      "</div>" +
      '<div class="card">' +
        '<div class="label">下载队列</div>' +
        '<div style="display:grid;gap:10px">' +
          '<div><div style="display:flex;justify-content:space-between;font-size:12px;margin-bottom:8px">' +
            '<span style="font-family:var(--mono);color:var(--muted)">system_b.img</span>' +
            '<span class="sub">42% · 续传 .part</span></div>' +
            '<div class="bar"><i style="width:42%"></i></div></div>' +
        "</div>" +
        '<div class="btnrow" style="margin-top:14px">' +
          '<button class="btn ghost" data-act="toast:已暂停">暂停</button>' +
          '<button class="btn ghost" data-act="toast:已取消">取消</button>' +
        "</div>" +
      "</div>" +
      '<div class="card">' +
        '<div class="label">四条规则</div>' +
        row("来源", "仅 http/https") +
        row("续传", "Range + .part") +
        row("校验", "sha256 通过才进安装") +
        row("落盘", "先写 /data/vela/in") +
      "</div>" +
      '<button class="btn ghost" data-act="toast:先连上 Wi-Fi">添加链接</button>'
    );
  },

  boot() {
    const a = st.bootNext === "a";
    return (
      head("05 / BOOT", "启动管理", "两个系统 · 切换要两次点击") +
      '<div class="card tap hi" data-act="next:a"' +
        (a ? ' style="border-color:rgba(59,227,168,.4)"' : "") + ">" +
        '<div class="label">官方系统 · A 槽</div>' +
        '<div style="display:flex;justify-content:space-between;align-items:baseline">' +
          '<span class="big">MIUI 14</span><span class="chip ok">运行中</span></div>' +
        '<p class="sub" style="margin:10px 0 0">/dev/block/by-name/boot_a · avb 未校验</p>' +
      "</div>" +
      '<div class="card tap" data-act="next:b">' +
        '<div class="label">DSU 访客 · 独立 userdata</div>' +
        '<div style="display:flex;justify-content:space-between;align-items:baseline">' +
          '<span class="big">未安装</span><span class="chip">空闲</span></div>' +
        '<p class="sub" style="margin:10px 0 0">点开可看 GSI 安装与占用</p>' +
      "</div>" +
      '<button class="btn ' + (st.armed === "switch" ? "arm" : "ghost") + '" data-act="switch">' +
        (st.armed === "switch" ? "再点一次确认重启" : "切换系统") +
      "</button>" +
      '<div class="card well"><div class="label">状态日志</div>' +
        '<div class="console"><div>slot a · bootable yes · running</div>' +
        '<div class="b">next boot: ' + (a ? "a" : "b") + "</div>" +
        "<div>gsi_tool: 未安装</div></div></div>"
    );
  },

  storage() {
    return (
      head("06 / DSU", "DSU 访客", "只读 · 停用/擦除要二次确认") +
      '<div class="card"><div class="kv">' +
        kv("DSU 状态", "未安装") + kv("独立 userdata", "0 B") + kv("/data 空闲", "41.2 GiB") +
        kv("gsi_tool", "未找到") + "</div></div>" +
      '<div class="card"><div class="label">安装 GSI</div>' +
        '<p class="sub" style="margin:0 0 12px;line-height:1.7">/data/vela/in 下没有 *.img 或 *.img.gz，' +
        "把 GSI 放进去会自动出现入口。</p>" +
        '<button class="btn" disabled>安装 GSI</button></div>' +
      '<div class="btnrow"><button class="btn ghost" data-act="toast:没有访客可停用">停用</button>' +
        '<button class="btn danger" data-act="toast:没有访客可擦除">擦除</button></div>'
    );
  },

  tools() {
    const tiles = [
      ["box", "备份与恢复", "sheet:backup"],
      ["file", "文件管理", "sheet:files"],
      ["term", "终端", "sheet:terminal"],
      ["usb", "USB 连接", "sheet:usb"],
      ["lock", "FBE 诊断", "sheet:fbe"],
      ["wrench", "分区修复", "sheet:fsck"],
      ["log", "内核日志", "sheet:klog"],
      ["install", "下载队列", "go:transfer"],
    ];
    return (
      head("07 / TOOLS", "工具箱", "八个瓦片 · 点开就是浮层") +
      '<div class="tiles">' +
        tiles.map(([ic, t, act]) =>
          '<button class="tile" data-act="' + act + '">' + icon(ic) + "<span>" + t + "</span></button>").join("") +
      "</div>" +
      '<div class="card"><div class="label">连接</div>' +
        row("ADB", '<span style="color:var(--mint)">已连接</span>') +
        row("MTP", "关") +
        row("Wi-Fi", '<span style="color:var(--amber)">未连接</span>') +
      "</div>"
    );
  },

  triage() {
    return (
      head("09 / TRIAGE", "诊断台", "只读 · 不改任何字节") +
      '<div class="card hi">' +
        '<div class="label">结论</div>' +
        '<div style="display:flex;justify-content:space-between;align-items:baseline">' +
          '<span class="big">1 项需要注意</span><span class="chip warn">只读</span></div>' +
        '<p class="sub" style="margin:10px 0 0;line-height:1.7">启动链完整，/data 为 FBE 加密，' +
        "recovery 拿不到密钥——这是事实，不是故障。</p>" +
      "</div>" +
      '<div class="card"><div class="label">启动链</div>' +
        '<div class="chain">' +
          '<div class="step"><span class="dot"></span>boot · 存在 · 8.0 MiB</div>' +
          '<div class="step"><span class="dot"></span>init_boot · 存在</div>' +
          '<div class="step"><span class="dot"></span>vbmeta · 未上锁</div>' +
          '<div class="step"><span class="dot warn"></span>verity · 未挂载</div>' +
          '<div class="step"><span class="dot"></span>system · A 槽活动</div>' +
        "</div></div>" +
      '<div class="card"><div class="label">发现</div>' +
        '<div class="finding"><span class="dot warn"></span><div>' +
          '<div>FBE 加密 · /data 无法解密</div>' +
          '<p class="sub">恢复模式拿不到密钥，这是既定事实，不是故障。升级 / 明文存储需要另开一台设备验证。</p>' +
        "</div></div>" +
        '<p class="sub" style="margin:12px 0 0">其余 6 项检查通过</p></div>' +
      '<button class="btn ghost" data-act="toast:已导出报告">导出报告</button>'
    );
  },

  timeline() {
    const L = (t, a, r) =>
      '<div class="row"><span class="k mono" style="font-size:11px;color:var(--dim)">' + t + " · " + a + "</span>" +
      '<span class="v mono" style="font-size:11px">' + r + "</span></div>";
    return (
      head("10 / LEDGER", "变更记录", "回滚池 2 项 · 流水 12 行") +
      '<div class="card"><div class="label">回滚池 · /data/vela/backup</div>' +
        '<div class="row"><span class="k mono" style="color:var(--muted)">dtbo_b.bak</span>' +
          '<span class="chip ok">可回滚</span></div>' +
        '<div class="row"><span class="k mono" style="color:var(--muted)">system_b.img</span>' +
          '<span class="chip warn">无校验</span></div>' +
      "</div>" +
      '<div class="card"><div class="label">改动流水 · 最新在前</div>' +
        L("21:07", "write_image", "dtbo_b · 8 KiB") +
        L("21:05", "restore", "dtbo_b · 8 KiB") +
        L("20:58", "fsck_repair", "system_a · 跳过") +
        L("20:41", "rollback", "dtbo_b · 8 KiB") +
        L("20:30", "dsu_install", "userdata · 1.9 GiB") +
      "</div>" +
      '<button class="btn ghost" data-act="toast:已重新读取 ledger">重新读取</button>'
    );
  },

  settings() {
    return (
      head("08 / SETTINGS", "设置", "语言、时区、网络与设备信息") +
      '<div class="card">' +
        row("语言", '<span data-act="toast:Web 预览固定中文">中文</span>') +
        row("时区", "Asia/Shanghai") +
        '<div class="row" data-act="sheet:wifi" style="cursor:pointer"><span class="k">无线网络</span>' +
          '<span class="v">未连接 ›</span></div>' +
      "</div>" +
      '<div class="card"><div class="label">设备 · 只读</div><div class="kv">' +
        kv("型号", "Mi 11 Pro") + kv("代号", "mars") + kv("槽位", "a") + kv("AVB", "未上锁") +
        "</div></div>" +
      '<button class="btn danger" data-act="reboot">重启设备</button>'
    );
  },
};

/* ----------------------------------------------------------------- sheets */

const SHEETS = {
  files() {
    return '<div class="label">文件 · 只读</div>' +
      row("..", "/") + row("data/", "目录") + row("vela/", "目录") +
      row("ledger.log", "1.2 KiB") + row("wifi/networks.tsv", "86 B");
  },
  klog() {
    return '<div class="label">内核日志 · dmesg 尾部</div><div class="console" style="max-height:300px">' +
      "<div>[ 4.112] vela: drm card0 ready</div>" +
      "<div>[ 4.180] vela: fb 1080x2400 @ 60Hz</div>" +
      "<div class=\"r\">[ 5.902] probe: /data 未挂载 (FBE)</div>" +
      "<div>[ 6.001] vela: ui loop start</div></div>" +
      '<p class="sub">点任意处关闭</p>';
  },
  terminal() {
    return '<div class="label">终端 · 只在手机上执行</div><div class="console" style="max-height:240px">' +
      "<div>vela:~# uname -a</div>" +
      "<div class=\"b\">Linux localhost 6.1.25 aarch64</div>" +
      "<div>vela:~# ls /dev/block/by-name | wc -l</div>" +
      "<div class=\"b\">41</div>" +
      "<div>vela:~# _</div></div>";
  },
  fsck() {
    return '<div class="label">分区修复</div>' +
      row("system_a", '<span style="color:var(--mint)">ext4 · 可检查</span>') +
      row("userdata", '<span style="color:var(--red)">已挂载 · 拒绝</span>') +
      '<p class="sub" style="margin:12px 0 0;line-height:1.7">「只读检查」= e2fsck -fn；' +
      "「修复」要点两次才发 e2fsck -fy。</p>" +
      '<div class="btnrow" style="margin-top:14px">' +
      '<button class="btn ghost" data-act="toast:只读检查完成">只读检查</button>' +
      '<button class="btn danger" data-act="toast:已挂载，拒绝修复">修复</button></div>';
  },
  backup() {
    return '<div class="label">备份与恢复</div>' +
      row("dtbo_b", "8 KiB · 已挂载 否") +
      row("system_b", "64 MiB · 放不下") +
      '<p class="sub" style="margin:12px 0 0;line-height:1.7">备份一次点击即可；恢复要先整文件校验 ' +
      "SHA-256，通过才打开块设备写。</p>" +
      '<button class="btn" style="margin-top:14px" data-act="toast:已排队备份 dtbo_b">备份所选分区</button>';
  },
  usb() {
    return '<div class="label">USB 连接 · 只列真实支持</div>' +
      row("当前", "adb") +
      row("可选", "none / adb / mtp / mtp,adb") +
      '<div class="btnrow" style="margin-top:14px">' +
      '<button class="btn ghost" data-act="toast:已切换到 mtp,adb">mtp,adb</button>' +
      '<button class="btn ghost" data-act="toast:已切换到 adb">adb</button></div>';
  },
  fbe() {
    return '<div class="label">FBE 诊断</div>' +
      row("/data", '<span style="color:var(--amber)">加密 · 未挂载</span>') +
      row("密钥", "未找到") +
      '<p class="sub" style="margin:12px 0 0;line-height:1.7">recovery 解不开 /data 是设计事实；' +
      "需要用户凭据或走 DSU 访客。</p>";
  },
  wifi() {
    return '<div class="label">无线网络</div>' +
      row("状态", '<span style="color:var(--amber)">未连接</span>') +
      row("wpa_supplicant", "未找到") +
      row("wpa_cli", "未找到") +
      '<p class="sub" style="margin:12px 0 0;line-height:1.7">这台 recovery 用不了 Wi-Fi：没有 wpa_supplicant。</p>' +
      '<button class="btn" style="margin-top:14px" data-act="toast:缺件，无法扫描">扫描</button>';
  },
};

/* ----------------------------------------------------------------- render */

function screenHtml() {
  const p = PAGES.find((x) => x.id === st.page);
  const body = (SCREENS[st.page] || (() => ""))();
  const navOn = ["home", "install", "boot", "tools", "settings"].includes(st.page);
  const tabs = [
    ["home", "状态", "status"],
    ["install", "安装", "install"],
    ["boot", "启动", "boot"],
    ["tools", "工具", "tools"],
    ["settings", "设置", "settings"],
  ];
  return (
    '<div class="statusbar"><span class="time">' + clock() + '</span>' +
      '<span class="right"><span>5G</span><span class="pill"><i></i></span></span></div>' +
    '<div class="body">' +
      (navOn ? "" : '<div class="subnav"><button class="chip" data-act="go:home">‹ 状态</button></div>') +
      body + "</div>" +
    (navOn
      ? '<nav class="nav">' + tabs.map(([id, label, ic]) =>
          '<button data-act="go:' + id + '"' + (st.page === id ? ' aria-current="true"' : "") + ">" +
          icon(ic) + "<span>" + label + "</span></button>").join("") + "</nav>"
      : "") +
    (st.sheet ? '<div class="sheet" data-act="close"><div class="panel" data-act="stop">' +
      SHEETS[st.sheet]() + "</div></div>" : "") +
    (st.toast ? '<div class="toast">' + esc(st.toast) + "</div>" : "")
  );
}

function clock() {
  const d = new Date();
  return String(d.getHours()).padStart(2, "0") + ":" + String(d.getMinutes()).padStart(2, "0");
}

function render() {
  document.getElementById("screen").innerHTML = screenHtml();
  const idx = PAGES.findIndex((p) => p.id === st.page);
  document.querySelectorAll(".rail button").forEach((b, i) => {
    b.setAttribute("aria-current", i === idx ? "true" : "false");
  });
  document.getElementById("note-title").textContent = PAGES[idx].zh + " · " + PAGES[idx].en;
  document.getElementById("note-body").textContent = PAGES[idx].note;
}

function go(id) {
  st.page = id;
  st.armed = "";
  st.sheet = null;
  if (id === "progress") st.pct = 0;
  if (location.hash.slice(1) !== id) history.replaceState(null, "", "#" + id);
  render();
}

let toastTimer = 0;
function toast(msg) {
  st.toast = msg;
  render();
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { st.toast = null; render(); }, 1600);
}

const ACTIONS = {
  go: (v) => go(v),
  sel: (v) => { st.sel = Number(v); render(); },
  apply: () => {
    if (st.armed !== "apply") { st.armed = "apply"; render(); toast("再点一次确认"); return; }
    st.armed = "";
    go("progress");
    runInstall();
  },
  switch: () => {
    if (st.armed !== "switch") { st.armed = "switch"; render(); return; }
    st.armed = "";
    toast("已排队 DsuBootOnce · 预览不会真的重启");
    render();
  },
  next: (v) => { st.bootNext = v; toast("下次启动：" + (v === "a" ? "官方 A 槽" : "DSU 访客")); },
  reboot: () => {
    if (st.armed !== "reboot") { st.armed = "reboot"; toast("再点一次确认重启"); return; }
    st.armed = "";
    toast("预览不重启设备");
  },
  sheet: (v) => { st.sheet = v; render(); },
  close: () => { st.sheet = null; render(); },
  stop: (e) => {},
  toast: (v) => toast(v),
};

let timer = 0;
function runInstall() {
  clearInterval(timer);
  timer = setInterval(() => {
    if (st.page !== "progress") { clearInterval(timer); return; }
    st.pct = Math.min(100, st.pct + 4);
    render();
    if (st.pct >= 100) {
      clearInterval(timer);
      setTimeout(() => { toast("安装完成 · 校验通过"); }, 300);
    }
  }, 90);
}

/* ------------------------------------------------------------------- boot */

function init() {
  const rail = document.getElementById("rail-list");
  rail.innerHTML = PAGES.map((p, i) =>
    '<li><button data-act="go:' + p.id + '"><span class="n">' + String(i + 1).padStart(2, "0") +
    "</span><span>" + p.zh + "</span></button></li>").join("");

  const deep = location.hash.slice(1);
  if (PAGES.some((p) => p.id === deep)) st.page = deep;
  if (new URLSearchParams(location.search).has("solo")) document.body.classList.add("solo");
  if (st.page === "progress") st.pct = 62;

  document.addEventListener("click", (e) => {
    const el = e.target.closest("[data-act]");
    if (!el) return;
    const [name, val] = el.dataset.act.split(":");
    if (name === "stop") { e.stopPropagation(); return; }
    if (name === "close" && e.target !== el) return;
    if (ACTIONS[name]) { e.preventDefault(); ACTIONS[name](val, e); }
  });

  setInterval(() => {
    const t = document.querySelector(".statusbar .time");
    if (t) t.textContent = clock();
  }, 20000);

  render();
}

document.addEventListener("DOMContentLoaded", init);
