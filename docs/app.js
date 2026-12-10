/* Vela 界面预览（浏览器复刻）
   版式对齐 2026-12-11 真机截图（1440×3200 / 4x → 360×800 dp）。
   所有数字都是样例：这里不会写入、重启、擦除任何东西。 */

(() => {
  "use strict";

  /* ---------- 图标 ---------- */

  const P = {
    home: '<path d="M3.4 10.6 12 3.6l8.6 7v9.2a.6.6 0 0 1-.6.6h-5v-5.4h-6V20h-5a.6.6 0 0 1-.6-.6z"/>',
    install: '<path d="M12 3.8v9.4M8.2 9.6 12 13.4l3.8-3.8M4.6 16.4v2.2c0 .9.7 1.6 1.6 1.6h11.6c.9 0 1.6-.7 1.6-1.6v-2.2"/>',
    boot: '<path d="M4.6 7.6 12 12.6l7.4-5M4.6 12.4 12 17.4l7.4-5"/>',
    tools: '<path d="M3.2 8.2h17.6v10.2a1.4 1.4 0 0 1-1.4 1.4H4.6a1.4 1.4 0 0 1-1.4-1.4zM3.2 8.2 5.4 4.6h13.2l2.2 3.6M8.6 12.4h6.8"/>',
    settings: '<path d="M4 7h9M17 7h3M4 17h3M11 17h9M4 12h14M20 12h.01"/><circle cx="15" cy="7" r="2.1"/><circle cx="9" cy="17" r="2.1"/>',
    shield: '<path d="M12 3.4 5.2 6v6c0 4 2.9 7.2 6.8 8.6 3.9-1.4 6.8-4.6 6.8-8.6V6z"/><path d="M9.4 12.1l1.9 1.9 3.4-3.6"/>',
    clock: '<circle cx="12" cy="12" r="8.2"/><path d="M12 7.6V12l3.2 2"/>',
    wifi: '<path d="M4.2 9.4a12 12 0 0 1 15.6 0M7 12.6a8 8 0 0 1 10 0M9.8 15.8a4 4 0 0 1 4.4 0"/><circle cx="12" cy="19" r=".9" fill="currentColor" stroke="none"/>',
    wifiOff: '<path d="M4.2 9.4a12 12 0 0 1 15.6 0M7 12.6a8 8 0 0 1 10 0M9.8 15.8a4 4 0 0 1 4.4 0"/><path d="M4 20 20 4"/>',
    lang: '<circle cx="12" cy="12" r="8.4"/><path d="M12 3.6v16.8M4.4 8.2h15.2M4.4 15.8h15.2"/>',
    restart: '<path d="M4.4 12a7.6 7.6 0 1 0 2.6-5.7"/><path d="M4.2 4.6v4.2h4.2"/>',
    folder: '<path d="M3.4 7.4c0-.9.7-1.6 1.6-1.6h3.4l1.8 2h8.8c.9 0 1.6.7 1.6 1.6v8.6c0 .9-.7 1.6-1.6 1.6H5c-.9 0-1.6-.7-1.6-1.6z"/>',
    terminal: '<path d="M4.6 5.4h14.8c.7 0 1.2.5 1.2 1.2v10.8c0 .7-.5 1.2-1.2 1.2H4.6c-.7 0-1.2-.5-1.2-1.2V6.6c0-.7.5-1.2 1.2-1.2z"/><path d="M7.4 10.2 9.8 12l-2.4 1.8M12.4 14h3.6"/>',
    link: '<path d="M8.6 12.6a3.4 3.4 0 0 1 0-4.8l1.8-1.8a3.4 3.4 0 0 1 4.8 4.8l-.9.9M15.4 11.4a3.4 3.4 0 0 1 0 4.8l-1.8 1.8a3.4 3.4 0 0 1-4.8-4.8l.9-.9"/>',
    usb: '<path d="M12 3.4v10.2M8.4 6.6 12 3.4l3.6 3.2"/><path d="M8.6 10.4a3.4 3.4 0 1 0 6.8 0"/><path d="M12 13.8v5.2M10 17h4"/>',
    wrench: '<path d="M14.6 4.6a4.4 4.4 0 0 0-4.2 7.6l-6 6a1.5 1.5 0 0 0 2.1 2.1l6-6a4.4 4.4 0 0 0 5.6-6.2l-2.6 2.6-2.4-.6-.6-2.4z"/>',
    chip: '<rect x="6.4" y="6.4" width="11.2" height="11.2" rx="2.2"/><path d="M9.6 9.6h4.8v4.8H9.6zM12 3.4v3M12 17.6v3M3.4 12h3M17.6 12h3"/>',
    upload: '<path d="M12 20V9.4M8.2 13 12 9.2l3.8 3.8M4.6 6.6V4.4c0-.9.7-1.6 1.6-1.6h11.6c.9 0 1.6.7 1.6 1.6v2.2"/>',
    arrow: '<path d="M4.6 12h14.2M13.4 6.6 18.8 12l-5.4 5.4"/>',
    chev: '<path d="M9.4 6.2 15.2 12l-5.8 5.8"/>',
    check: '<path d="M4.8 12.4 9.6 17.2 19.2 7"/>',
    signal: '<path d="M5.4 19v-4M9.8 19v-7M14.2 19v-10M18.6 19V6"/>',
  };

  const ic = (name, cls = "") =>
    `<svg viewBox="0 0 24 24" class="${cls}" fill="none" stroke="currentColor" stroke-width="1.6"
      stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${P[name] || ""}</svg>`;

  const MARK = `<svg class="mark" viewBox="0 0 100 100" aria-hidden="true">
      <polygon points="50,12.5 87.5,83.3 50,64.2" fill="#3BE3A8"/>
      <polygon points="50,12.5 12.5,83.3 50,64.2" fill="#3BE3A8" opacity=".42"/></svg>`;

  /* ---------- 页面元数据 ---------- */

  const PAGES = [
    { id: "home", n: "01", zh: "系统状态", en: "home", title: "系统状态 · System status",
      note: "设备主卡、四个快捷入口，以及一段实时控制台。", body: "先读、再讲、最后才写：这一页只说这台机器现在是什么状态。" },
    { id: "install", n: "02", zh: "安装系统", en: "install", title: "安装系统 · Install system",
      note: "扫描本机的包，选中之后才看得到预演。", body: "包只从 /data 扫描，先只读列出；选中一个才会生成计划。" },
    { id: "plan", n: "03", zh: "写入预演", en: "plan", title: "写入预演 · Write plan",
      note: "逐分区写多少、多大、可不可回滚，都在这里说清楚。", body: "预演不写任何字节。确认执行才会进到安装。" },
    { id: "progress", n: "04", zh: "正在安装", en: "progress", title: "正在安装 · Installing",
      note: "环形进度加实时日志，写到哪一步都看得见。", body: "进度和日志来自同一条读数，不编造百分比。" },
    { id: "transfer", n: "05", zh: "传输", en: "transfer", title: "传输 · Transfer",
      note: "无线网络、下载队列、ADB 接收，都在这一页。", body: "文件只落到 /data；界面不自己联网。" },
    { id: "boot", n: "06", zh: "启动管理", en: "boot", title: "启动管理 · Boot slots",
      note: "槽位、下次启动，以及一份 boot.log。", body: "切换系统要点两次：第一次是选中，第二次才落盘。" },
    { id: "storage", n: "07", zh: "DSU 访客", en: "storage", title: "DSU 访客 · DSU guest",
      note: "访客系统的状态；这里只读，不建分区。", body: "DSU 的 userdata 归 gsi_tool 管，Vela 只读状态。" },
    { id: "tools", n: "08", zh: "工具箱", en: "tools", title: "工具箱 · Toolbox",
      note: "八个瓦片，每个点开是一个浮层。", body: "备份、文件、终端、USB 连接、FBE 解密、分区修复、内核日志、存储概览。" },
    { id: "triage", n: "09", zh: "诊断台", en: "triage", title: "诊断台 · Triage",
      note: "只给结论和证据，不猜、不写。", body: "每条结论下面都挂原始读数，能自己对一遍。" },
    { id: "timeline", n: "10", zh: "变更记录", en: "timeline", title: "变更记录 · Change ledger",
      note: "写过的都能回滚，改过的都有一行记录。", body: "回滚池和 ledger.log 是同一批事实的两种看法。" },
    { id: "settings", n: "11", zh: "设置", en: "settings", title: "设置 · Settings",
      note: "语言、无线网络、时区，和设备只读信息。", body: "设备信息一律只读；重启一击即发。" },
  ];

  const NAV = [
    { id: "home", zh: "首页", icon: "home" },
    { id: "install", zh: "安装", icon: "install" },
    { id: "boot", zh: "启动", icon: "boot" },
    { id: "tools", zh: "工具", icon: "tools" },
    { id: "settings", zh: "设置", icon: "settings" },
  ];

  /* ---------- 小部件 ---------- */

  const bar = (clock = "03:14") => `
    <div class="bar">
      ${MARK}
      <span class="name">VELA</span>
      <span class="env">恢复环境</span>
      <span class="sp"></span>
      <span class="pct">100%</span>
      <span class="batt"></span>
      <span class="time">${clock}</span>
    </div>`;

  const head = (kicker, title) => `
    <div class="head">
      <div class="kicker">${kicker}</div>
      <h1 class="h1">${title}</h1>
    </div>`;

  const subRow = (l, r) => `<div class="sub-row"><span class="l">${l}</span><span class="r">${r}</span></div>`;

  const row = (k, v, opt = {}) => `
    <div class="row">
      ${opt.icon ? ic(opt.icon, "ic" + (opt.tint ? " " + opt.tint : "")) : ""}
      <span class="k">${k}</span>
      <span class="v ${opt.cls || ""}">${v}</span>
      ${opt.chev ? ic("chev", "chev") : ""}
    </div>`;

  /* ---------- 11 页 ---------- */

  const SCREENS = {};

  SCREENS.home = () => `
    ${head("DEVICE · STATUS", "系统状态")}
    <div class="card hero">
      <div class="hero-top">
        <div>
          <span class="chip mint"><i class="dot"></i>SLOT A</span>
          <div class="hero-name">Xiaomi 11 Pro</div>
          <div class="hero-meta">mars · lahaina · 7</div>
        </div>
        <div style="display:flex;flex-direction:column;align-items:flex-end;gap:9px">
          <span class="chip mint"><i class="dot"></i>运行中</span>
          <svg class="spark" viewBox="0 0 96 34" fill="none">
            <path d="M2 26 14 16l10 8 10-11 9 6 11-9 10 12 9-7 9 5" stroke="#FFB44D" stroke-width="1.6" stroke-linejoin="round" opacity=".9"/>
            <circle cx="93" cy="20" r="2" fill="#FFB44D"/>
          </svg>
        </div>
      </div>
      <div class="stats">
        <div class="stat"><div class="k">电量</div><div class="v mint">100%</div></div>
        <div class="stat"><div class="k">温度</div><div class="v amber">32.0°C</div></div>
        <div class="stat"><div class="k">存储</div><div class="v">0 GiB</div></div>
      </div>
      <div class="bar-line"><i style="width:2%"></i></div>
      <div class="bar-cap"><span>2%</span><span>5 GiB</span></div>
    </div>

    ${subRow("快捷操作", "04")}
    <div class="grid2">
      <div class="tilecard" data-act="go" data-arg="install">
        <div class="ic" style="background:rgba(59,227,168,.12);color:var(--mint)">${ic("install")}</div>
        <span class="corner">0 个包</span>
        <div class="nm">安装系统</div><div class="ds">ZIP · GSI · ROM · 多系统</div>
      </div>
      <div class="tilecard" data-act="go" data-arg="boot">
        <div class="ic" style="background:rgba(59,227,168,.12);color:var(--mint)">${ic("boot")}</div>
        <span class="corner">2 个系统</span>
        <div class="nm">多系统启动</div><div class="ds">一键切换 · journal</div>
      </div>
      <div class="tilecard" data-act="sheet" data-arg="backup">
        <div class="ic" style="background:rgba(255,180,77,.13);color:var(--amber)">${ic("upload")}</div>
        <span class="corner">需 /data</span>
        <div class="nm">备份与恢复</div><div class="ds">镜像 · 校验</div>
      </div>
      <div class="tilecard" data-act="sheet" data-arg="terminal">
        <div class="ic" style="background:rgba(59,227,168,.12);color:var(--mint)">${ic("terminal")}</div>
        <span class="corner">sh</span>
        <div class="nm">终端</div><div class="ds">只读 shell</div>
      </div>
    </div>

    ${subRow("控制台", "LIVE")}
    <div class="console">
      <div class="ch"><span>${ic("terminal")}</span>vela:~#<span class="right">● ADB 运行中</span></div>
      <span class="ln"><span class="p">$</span>vela status --json</span>
      <span class="ln ok"><span class="p d">✓</span>slot a · avb off · 100% · 32.0°C</span>
      <span class="ln warn"><span class="p d">!</span>data locked · uptime 00:03</span>
      <span class="ln dim" style="text-align:right">0 / 10 GiB</span>
      <span class="ln"><span class="p">$</span><i class="caret"></i></span>
    </div>
    <div class="btn-row">
      <button class="btn ghost sm" data-act="go" data-arg="triage">诊断台 ${ic("chev")}</button>
      <button class="btn ghost sm" data-act="go" data-arg="timeline">变更记录 ${ic("chev")}</button>
    </div>`;

  SCREENS.install = () => `
    ${head("INSTALL · SOURCE", "安装系统")}
    <div class="card tight" style="padding:5px">
      <div style="display:flex;gap:4px">
        <button class="btn sm" style="flex:1;border-radius:14px" data-act="toast" data-arg="扫描到 0 个包">本地</button>
        <button class="btn ghost sm" style="flex:1;border-radius:14px" data-act="toast" data-arg="配方要先从传输页下载">配方</button>
      </div>
    </div>
    <div style="display:flex;align-items:center;margin:9px 2px">
      <span style="font-family:var(--mono);font-size:9px;color:var(--faint)">扫描本机包 · 当前只读预演</span>
      <button class="btn ghost sm" style="margin-left:auto;width:auto;padding:0 12px;height:28px;font-size:11px"
        data-act="toast" data-arg="下载队列在传输页">下载包</button>
    </div>
    <div class="card" style="padding:0">
      <div class="empty">
        ${ic("folder", "ic")}
        <div>
          <div class="t">没有可安装的包</div>
          <div class="d">把包放到 /data/vela/in 后重新打开 Vela<br>（当前只读扫描）</div>
        </div>
      </div>
    </div>`;

  SCREENS.plan = () => `
    ${head("INSTALL · PLAN", "写入预演")}
    <div class="card">
      <div class="tile-row">
        <div class="tile cy">${ic("install")}</div>
        <div style="flex:1">
          <div class="big">0 个分区 · 0 B</div>
          <div class="t-sub">未写入任何字节 · 先看完再做</div>
        </div>
        <span class="chip cyan"><i class="dot"></i>预演</span>
      </div>
    </div>
    ${subRow("写入内容", "按顺序")}
    <div class="finding ok" style="background:rgba(59,227,168,.05)">
      <span class="dot"></span>
      <div>
        <div class="t">空间足够</div>
        <div class="d">目标分区可直接覆盖，不占 super 空间</div>
      </div>
    </div>
    <div class="card">
      <div style="display:flex;gap:14px">
        <div style="flex:1">
          <div class="t-sub" style="font-size:8.5px">原块备份</div>
          <div style="font-family:var(--mono);font-size:16px;margin:3px 0 6px">0 B</div>
          <div class="t-sub dim">✓ sha256 逐块校验</div>
        </div>
        <div style="flex:1">
          <div class="t-sub" style="font-size:8.5px">预计耗时</div>
          <div style="font-family:var(--mono);font-size:16px;margin:3px 0 6px">00:00</div>
          <div class="t-sub dim">◇ 新建文件 · 失败即停止</div>
        </div>
      </div>
    </div>
    <div class="btn-row">
      <button class="btn" style="flex:1.6" data-act="go" data-arg="progress">确认执行 ${ic("check")}</button>
      <button class="btn ghost" style="flex:1" data-act="toast" data-arg="计划写到 /data/vela/logs/plan-&lt;时间&gt;.md（只读时退到 /metadata）">导出 ${ic("install")}</button>
    </div>
    <div class="foot">计划生成于 09:41 · 4 个引用包 · 可签名</div>`;

  SCREENS.progress = () => `
    ${head("INSTALL · RUNNING", "正在安装")}
    <div class="card">
      <div style="display:flex;align-items:center;font-family:var(--mono);font-size:9px;color:var(--dim)">
        <span style="letter-spacing:1px">SUPER_B</span>
        <span style="margin-left:auto;color:var(--faint)">912 MiB/s</span>
      </div>
      <div class="ring-wrap">
        <svg width="196" height="196" viewBox="0 0 212 212">
          <circle cx="106" cy="106" r="88" stroke="#1b2027" stroke-width="11" fill="none"/>
          <circle id="ring-arc" cx="106" cy="106" r="88" stroke="#3BE3A8" stroke-width="11" fill="none"
            stroke-linecap="round" stroke-dasharray="552.9" stroke-dashoffset="320.7"
            transform="rotate(-90 106 106)" style="transition:stroke-dashoffset .9s linear"/>
        </svg>
        <div class="center">
          <div class="pct" id="ring-pct">42%</div>
          <div class="of">2.3 GiB / 6.0 GiB</div>
          <div class="to">写入 super_b</div>
        </div>
      </div>
    </div>
    <div style="display:flex;gap:8px;margin:10px 2px">
      <div style="flex:1">
        <div class="t-sub" style="font-size:8.5px">速度</div>
        <div style="font-family:var(--mono);font-size:13px;color:var(--mint);margin-top:2px">912 MiB/s</div>
      </div>
      <div style="flex:1">
        <div class="t-sub" style="font-size:8.5px">剩余</div>
        <div style="font-family:var(--mono);font-size:13px;margin-top:2px">00:42</div>
      </div>
      <div style="flex:1">
        <div class="t-sub" style="font-size:8.5px">分区</div>
        <div style="font-family:var(--mono);font-size:13px;color:var(--cyan);margin-top:2px">6 / 14</div>
      </div>
    </div>
    <div class="console">
      <div class="ch"><span>${ic("terminal")}</span>install.log<span class="right">● 实时</span></div>
      <span class="ln"><span class="p">$</span>vela install --slot b --verify sha256</span>
      <span class="ln dim"><span class="p d">·</span>解析安装包 6.0 GiB / 14 个分区</span>
      <span class="ln ok"><span class="p d">✓</span>sha256 校验通过</span>
      <span class="ln dim"><span class="p d">·</span>写入 boot_b 100.0 MiB</span>
      <span class="ln dim"><span class="p d">·</span>写入 super_b 2.8 GiB · 952 MiB/s</span>
      <span class="ln warn"><span class="p d">!</span>super_b 空闲 41 MiB，已跳过 vbmmeta</span>
      <span class="ln dim"><span class="p d">·</span>写入 userdata 1.9 GiB</span>
      <span class="ln ok"><span class="p d">✓</span>product_b 写入完成 · 校验通过</span>
      <span class="ln dim"><span class="p d">·</span>同步缓存缓冲 · 等待落盘</span>
      <span class="ln"><span class="p">$</span><i class="caret"></i></span>
    </div>`;

  SCREENS.transfer = () => `
    ${head("NETWORK · TRANSFER", "传输")}
    <div class="card tight" style="margin-bottom:10px">
      <div style="display:flex;align-items:center;gap:10px;padding:4px 2px">
        ${ic("wifi", "ic")}
        <div style="flex:1"><span class="t-sub dim">_</span></div>
        <span style="font-size:10.5px;color:var(--faint)">未开启</span>
        ${ic("signal", "ic")}
      </div>
    </div>
    ${subRow("传输队列", "0")}
    <div class="card" style="padding:0;margin-bottom:9px">
      <div class="empty">
        ${ic("install", "ic")}
        <div>
          <div class="t">没有下载任务</div>
          <div class="d">点下面的按钮加一个链接；文件只落到 /data</div>
        </div>
      </div>
    </div>
    <button class="btn ghost" style="margin-bottom:9px" data-act="toast" data-arg="先开无线网络，再加链接">添加下载 ${ic("install")}</button>
    <div class="card tight" style="margin-bottom:9px">
      <div style="display:flex;align-items:center;gap:10px">
        ${ic("link", "ic mint")}
        <div style="flex:1">
          <div style="font-size:12.5px">ADB 接收</div>
          <div class="t-sub dim">主机推送落到 /data/vela/in</div>
        </div>
        <span style="font-size:10.5px;color:var(--mint)">运行中</span>
      </div>
    </div>
    <div class="card">
      <div class="t-sub dim" style="margin-bottom:6px">规则</div>
      <div style="font-size:11px;line-height:1.95;color:var(--muted)">
        只写 /data，从不下到裸分区<br>
        sha256 对上才算「可以刷」<br>
        中断保留 .part，下次从这里续<br>
        界面不自己联网：先下载，再审阅计划
      </div>
    </div>`;

  SCREENS.boot = () => `
    ${head("BOOT · SYSTEMS", "启动管理")}
    ${subRow("系统", "2 · DSU —")}
    <div class="card" style="border-color:rgba(59,227,168,.28)">
      <div class="tile-row">
        <div class="tile" style="width:42px;height:42px;font-size:17px">A</div>
        <div style="flex:1">
          <div class="t-title">官方系统</div>
          <div class="t-sub">7 · slot a</div>
          <div class="t-sub dim">只读 · 未改动</div>
        </div>
        <div style="display:flex;flex-direction:column;gap:6px;align-items:flex-end">
          <span class="chip mint"><i class="dot"></i>当前</span>
          <span style="font-family:var(--mono);font-size:9px;color:var(--faint)">—</span>
        </div>
      </div>
    </div>
    <div class="card" data-act="go" data-arg="storage" style="cursor:pointer">
      <div class="tile-row">
        <div class="tile mu" style="width:42px;height:42px;font-size:17px">D</div>
        <div style="flex:1">
          <div class="t-title">DSU 访客</div>
          <div class="t-sub">gsi_tool · 未检测</div>
          <div class="t-sub dim">运行在手机上才能读取</div>
        </div>
        <div style="display:flex;flex-direction:column;gap:6px;align-items:flex-end">
          <span style="font-size:10px;color:var(--faint)">待机</span>
          <span style="display:flex;align-items:center;gap:4px;font-family:var(--mono);font-size:9px;color:var(--faint)">— ${ic("chev", "chev")}</span>
        </div>
      </div>
    </div>
    ${subRow("下次启动", "REBOOT")}
    <div class="card">
      <div style="display:flex;align-items:center;gap:10px">
        <div style="flex:1">
          <div class="t-sub" style="color:var(--mint)">正在运行</div>
          <div class="t-title" style="margin-top:4px">官方系统</div>
          <div class="t-sub dim">当前运行 · 只读状态 · 无倒计时</div>
        </div>
        <button class="tile cy" style="width:44px;height:44px;border-radius:22px;border:0;cursor:pointer"
          data-act="toast" data-arg="下次启动已经是官方系统">${ic("arrow")}</button>
      </div>
    </div>
    <div class="btn-row" style="margin-bottom:9px">
      <button class="btn ghost sm" style="height:38px" data-act="switch">切换系统 ${ic("boot")}</button>
      <button class="btn ghost sm" style="height:38px" data-act="sheet" data-arg="reboot">重启 ${ic("restart")}</button>
    </div>
    <div class="console">
      <div class="ch"><span>${ic("terminal")}</span>boot.log<span class="right">日志</span></div>
      <span class="ln"><span class="p">$</span>gsi_tool status</span>
      <span class="ln dim"><span class="p d">·</span>DSU — · gsi_tool</span>
      <span class="ln dim"><span class="p d">·</span>slot a · avb off · fbe on</span>
      <span class="ln dim"><span class="p d">·</span>super 空闲 2.0 GiB · /data 空闲 5.1 GiB</span>
      <span class="ln"><span class="p">$</span><i class="caret"></i></span>
    </div>`;

  SCREENS.storage = () => `
    ${head("DSU · GUEST", "DSU 访客")}
    <div class="card">
      <div class="tile-row" style="align-items:flex-start">
        <div class="tile" style="width:42px;height:42px">${ic("boot")}</div>
        <div style="flex:1">
          <div class="t-sub" style="color:var(--dim)">Android 动态系统更新</div>
          <div class="hero-name" style="font-size:19px;margin:2px 0 0">DSU 访客</div>
        </div>
        <span class="chip cyan"><i class="dot"></i>未检测</span>
      </div>
      <div style="font-size:11px;color:var(--dim);margin-top:9px;line-height:1.7">
        访客系统与原厂系统互相独立，原厂数据不被读取。
      </div>
    </div>
    <div class="card">
      ${row("状态", "未检测")}
      ${row("存储", "独立 userdata · 在 /data 里")}
      ${row("切换", "Vela 设置下次启动 · 手动重启")}
      ${row("原厂", "不受影响 · 未改动")}
    </div>
    <div class="foot">/data 5.1 GiB · DSU 的 userdata 由 gsi_tool 管理</div>
    <button class="btn ghost" data-act="go" data-arg="boot" style="margin-bottom:6px">返回启动管理 ${ic("arrow")}</button>
    <div style="font-size:10px;color:var(--faint);text-align:center;padding-bottom:4px">这里只读 · 不创建、调整或删除分区</div>`;

  SCREENS.tools = () => {
    const tiles = [
      ["backup", "备份与恢复", "镜像 + 校验", "upload", ""],
      ["files", "文件管理", "只读浏览", "folder", "cy"],
      ["terminal", "终端", "只读 shell", "terminal", "am"],
      ["usb", "USB 连接", "ADB · 功能组合", "usb", "cy"],
      ["fbe", "FBE 解密", "加密诊断", "shield", "bl"],
      ["fsck", "分区修复", "先只读检查", "wrench", "am"],
      ["klog", "内核日志", "只读 dmesg", "chip", ""],
      ["storage", "存储概览", "容量 · 挂载点", "chip", ""],
    ];
    return `
    ${head("TOOLS · UTILITIES", "工具箱")}
    <div style="display:flex;align-items:baseline;margin:4px 2px 8px">
      <span style="font-size:11px;color:var(--dim)">全部工具</span>
      <span style="margin-left:auto;font-family:var(--mono);font-size:9px;color:var(--faint)">08</span>
    </div>
    <div class="grid2">
      ${tiles.map(([id, nm, ds, icon, tint]) => `
        <div class="tilecard" data-act="sheet" data-arg="${id}">
          <div class="ic tile ${tint}">${ic(icon)}</div>
          <div class="nm">${nm}</div><div class="ds">${ds}</div>
        </div>`).join("")}
    </div>
    ${subRow("连接", "RADIO")}
    <div class="card">
      ${row("ADB", "运行中", { icon: "link", cls: "mint" })}
      ${row("MTP", "adb", { icon: "usb", cls: "" })}
      ${row("Wi-Fi", "已关闭", { icon: "wifiOff", cls: "faint" })}
    </div>`;
  };

  SCREENS.triage = () => `
    ${head("TRIAGE · READ ONLY", "诊断台")}
    <div class="card" style="border-color:rgba(255,180,77,.22)">
      <div class="tile-row">
        <div class="tile am" style="width:42px;height:42px">${ic("shield")}</div>
        <div style="flex:1">
          <div class="big" style="font-size:17px">发现 2 个问题</div>
          <div class="t-sub">只读诊断 · 未写入任何字节</div>
        </div>
        <span class="chip amber"><i class="dot"></i>只读</span>
      </div>
    </div>
    <div class="card">
      <div style="display:flex;align-items:baseline;margin-bottom:4px">
        <span class="t-sub" style="color:var(--faint);letter-spacing:1.6px">BOOT CHAIN</span>
        <span style="margin-left:auto;font-size:10px;color:var(--faint)">按下电源后的顺序</span>
      </div>
      <div class="chain">
        ${[["boot", "已签名"], ["init_boot", "Magisk"], ["vbmmeta", "校验关闭", true], ["verity", "已映射"], ["system", "可挂载"]]
        .map(([n, v, w]) => `<div class="st"><span class="dot ${w ? "warn" : ""}"></span>
          <span class="nm">${n}</span><span class="vs ${w ? "warn" : ""}">${v}</span></div>`).join("")}
      </div>
    </div>
    ${subRow("诊断结果", "3")}
    <div class="finding">
      <span class="dot"></span>
      <div>
        <div class="t">动态分区空间不足</div>
        <div class="d">super 只剩 2.0 GiB，下次整包更新会失败。</div>
        <div class="ev">super · 空闲 2.0 GiB / 8.5 GiB · 预留 2%</div>
      </div>
    </div>
    <div class="finding">
      <span class="dot"></span>
      <div>
        <div class="t">AVB 校验已关闭</div>
        <div class="d">为写入 Magisk 补丁关闭了 AVB，OTA 前必须恢复。</div>
        <div class="ev">vbmmeta_a · flags 0x3 · disable-verity</div>
      </div>
    </div>
    <div class="finding ok">
      <span class="dot"></span>
      <div>
        <div class="t">其余 3 项正常</div>
        <div class="d">槽位、开机计数与加密都在预期状态，没有需要动手的地方。</div>
        <div class="ev">bootcount · fbe · slots · 只读</div>
      </div>
    </div>
    <div style="display:flex;align-items:center;margin-top:2px">
      <button class="btn ghost sm" style="width:auto;padding:0 16px" data-act="toast" data-arg="报告写到 /data/vela/logs/triage-&lt;时间&gt;.md（只读时退到 /metadata）">导出报告</button>
      <span style="margin-left:auto;font-family:var(--mono);font-size:9px;color:var(--faint)">4.2 KB · markdown</span>
    </div>
    <div class="foot">结论来自原始读数，不做猜测<br>读取 123 项 · 0.4 s</div>`;

  SCREENS.timeline = () => `
    ${head("LEDGER · CHANGES", "变更记录")}
    <div class="card">
      <div style="display:flex;align-items:baseline">
        <span style="font-size:11px;color:var(--dim)">回滚池</span>
        <span style="margin-left:auto;font-family:var(--mono);font-size:9px;color:var(--faint)">空</span>
      </div>
      <div class="bar-line" style="margin-top:9px"><i style="width:0%"></i></div>
      <div class="bar-cap"><span>0 份 · 0 B · 0 份带校验</span></div>
    </div>
    ${subRow("可回滚的块", "0")}
    <div class="card" style="padding:0;margin-bottom:9px">
      <div class="empty">
        ${ic("clock", "ic")}
        <div>
          <div class="t">回滚池是空的</div>
          <div class="d">每次写入前，原块会先落到 /data/vela/backup</div>
        </div>
      </div>
    </div>
    ${subRow("改动", "0")}
    <div class="card" style="padding:0">
      <div class="empty">
        ${ic("clock", "ic")}
        <div>
          <div class="t">这台设备还没有被 Vela 改过</div>
          <div class="d">每次写入、恢复、回滚和修复都会记一行到<br>/data/vela/ledger.log</div>
        </div>
      </div>
    </div>`;

  SCREENS.settings = () => `
    ${head("SETTINGS · SYSTEM", "设置")}
    ${subRow("首选项", "")}
    <div class="card" style="padding:4px 12px">
      ${row("语言 / Language", "中文 / English", { icon: "lang", chev: true })}
      ${row("无线网络", "未读取", { icon: "wifi", chev: true })}
      ${row("时区", "上海", { icon: "clock", chev: true })}
      <div class="row" data-act="sheet" data-arg="power" style="cursor:pointer">
        ${ic("restart", "ic")}<span class="k">重启设备</span>
        <span class="v">系统 · 引导器 · 关机</span>${ic("chev", "chev")}
      </div>
    </div>
    ${subRow("设备信息", "READ ONLY")}
    <div class="card">
      ${row("型号", "Xiaomi 11 Pro")}
      ${row("FIRMWARE", "7")}
      ${row("SOC", "lahaina")}
      ${row("VELA", "0.1.0 · rust · aarch64")}
    </div>
    <div class="foot" style="text-align:center;padding-bottom:8px">mars · slot a · vela 0.1.0</div>`;

  /* ---------- 浮层 ---------- */

  const SHEETS = {
    backup: { t: "备份与恢复", rows: [
      ["分区备份", "只读镜像 → /data/vela/backup"], ["校验", "sha256 逐块"], ["恢复", "从回滚池挑一份"]] },
    files: { t: "文件管理", rows: [
      ["浏览", "只读，不改权限"], ["路径", "/data/vela、/sdcard"], ["落盘", "需要 /data 可读"]] },
    terminal: { t: "终端", rows: [
      ["模式", "只读 shell"], ["白名单", "status / ls / dmesg / getprop"], ["提示符", "vela:~#"]] },
    fbe: { t: "FBE 解密", note: "密钥从 /metadata 的五个文件推出 appId，经 keymaster 三步拿到，再由 dm-default-key 建只读映射。", rows: [
      ["已做", "解出密钥 → 映射 → 只读挂载"], ["材料", "68 字节 · 每次开机不同"], ["只在", "recovery 里跑，Android 运行时不碰"]] },
    fsck: { t: "分区修复", rows: [
      ["顺序", "先只读检查，再问要不要修"], ["可修", "ext4 / f2fs"], ["跳过", "已挂载的分区"]] },
    klog: { t: "内核日志", rows: [
      ["来源", "dmesg"], ["行数", "最近 2000 行"], ["导出", "/data/vela/kmsg.log"]] },
    usb: { t: "USB 连接", note: "只列这台手机支持的功能组合；切完立刻回读 sysfs 与 init.svc.adbd，没生效就直说。", rows: [
      ["当前", "mtp,adb · adbd 运行中"], ["可选", "none / adb / mtp / mtp,adb"], ["回读", "sys.usb.state 与 init.svc.adbd"]] },
    storage: { t: "存储概览", note: "127 个卷里只画得下 12 行，已挂载的排在前面。", rows: [
      ["userdata", "222.1 GiB · 未挂载"], ["/metadata", "472 KiB / 16 MiB · ext4"], ["排序", "数据卷 → 逻辑卷 → 分区"]] },
    power: { t: "电源", note: "重启一击即发，不做二次确认；只有写分区和 fsck -y 才要点两次。", rows: [
      ["重启到系统", "Android"], ["重启到 bootloader", "fastboot"], ["重启到 recovery", "Vela"], ["关机", "整机断电"]] },
    reboot: { t: "重启设备", note: "重启不会写任何分区。下次启动按 boot 页里选的那个系统走。", rows: [
      ["当前", "官方系统 · slot a"], ["自定义", "重启后回到当前槽位"], ["取消", "点右上角 ×"]] },
    wifi: { t: "无线网络", note: "这版镜像里没有网络栈：没有 wpa_supplicant、没有 dhcpcd，/sys/class/net 里连 wlan0 都没有。", rows: [
      ["恢复环境", "不能联网（缺件）"], ["Android 侧", "用手机自己的 Wi-Fi 下载"], ["用途", "下载包；导出报告写本地盘"]] },
  };

  /* ---------- 渲染 ---------- */

  const $screen = document.getElementById("screen");
  const $rail = document.getElementById("rail-list");
  const $title = document.getElementById("note-title");
  const $body = document.getElementById("note-body");

  let current = "home";

  const navHtml = () => `
    <nav class="nav">
      ${NAV.map((t) => `
        <button data-act="go" data-arg="${t.id}" class="${t.id === current ? "on" : ""}">
          <span class="bubble">${ic(t.icon)}</span>${t.zh}
        </button>`).join("")}
    </nav>`;

  const sheetHtml = (id) => {
    const s = SHEETS[id];
    if (!s) return "";
    return `
      <div class="sheet-mask" data-act="close"></div>
      <div class="sheet" id="sheet">
        <div class="sh"><span class="t">${s.t}</span>
          <button class="x" data-act="close">×</button></div>
        <div class="rows">
          ${s.rows.map(([k, v]) => `<div class="row"><span class="k">${k}</span><span class="v">${v}</span></div>`).join("")}
        </div>
        ${s.note ? `<p class="note">${s.note}</p>` : ""}
      </div>`;
  };

  function render(id) {
    current = id;
    const page = PAGES.find((p) => p.id === id) || PAGES[0];
    $screen.innerHTML = `
      ${bar()}
      <div class="body">
        ${SCREENS[id]()}
      </div>
      ${navHtml()}
      <div class="toast" id="toast"></div>`;
    $title.textContent = page.title;
    $body.textContent = page.note + " " + page.body;
    $rail.querySelectorAll("button").forEach((b) => b.classList.toggle("on", b.dataset.arg === id));
    if (id === "progress") animateRing();
    document.title = `Vela · ${page.title}`;
  }

  function animateRing() {
    const arc = document.getElementById("ring-arc");
    const pct = document.getElementById("ring-pct");
    if (!arc) return;
    const C = 552.9;
    let v = 42;
    const tick = setInterval(() => {
      v += 2;
      if (v >= 100) { v = 100; clearInterval(tick); toast("安装完成 · 14 / 14 分区"); }
      arc.style.strokeDashoffset = String(C * (1 - v / 100));
      pct.textContent = v + "%";
    }, 90);
  }

  let toastTimer = 0;
  function toast(msg) {
    const el = document.getElementById("toast");
    if (!el) return;
    el.textContent = msg;
    el.classList.add("on");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.remove("on"), 1900);
  }

  function openSheet(id) {
    document.querySelectorAll(".sheet, .sheet-mask").forEach((n) => n.remove());
    $screen.insertAdjacentHTML("beforeend", sheetHtml(id));
    requestAnimationFrame(() => {
      $screen.querySelector(".sheet-mask")?.classList.add("on");
      $screen.querySelector("#sheet")?.classList.add("on");
    });
  }

  function closeSheet() {
    $screen.querySelectorAll(".sheet").forEach((s) => s.classList.remove("on"));
    $screen.querySelectorAll(".sheet-mask").forEach((m) => m.classList.remove("on"));
    setTimeout(() => {
      $screen.querySelectorAll(".sheet, .sheet-mask").forEach((n) => n.remove());
    }, 240);
  }

  /* ---------- 事件 ---------- */

  let switchArmed = false;

  $screen.addEventListener("click", (e) => {
    const t = e.target.closest("[data-act]");
    if (!t) return;
    const act = t.dataset.act;
    const arg = t.dataset.arg || "";
    if (act === "go") { closeSheet(); render(arg); return; }
    if (act === "toast") { toast(arg); return; }
    if (act === "sheet") { openSheet(arg); return; }
    if (act === "close") { closeSheet(); return; }
    if (act === "switch") {
      if (!switchArmed) {
        switchArmed = true;
        toast("再点一次才切换：官方系统 A 槽 / DSU 访客");
        setTimeout(() => { switchArmed = false; }, 3000);
      } else {
        switchArmed = false;
        toast("已记下：下次启动切到官方系统 A 槽");
      }
    }
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") closeSheet();
  });

  $rail.innerHTML = PAGES.map((p) => `
    <li><button data-arg="${p.id}" data-act="go">
      <span class="n">${p.n}</span><span>${p.zh}</span><span class="en">${p.en}</span>
    </button></li>`).join("");
  $rail.addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (b) render(b.dataset.arg);
  });

  if (new URLSearchParams(location.search).has("solo")) document.body.classList.add("solo");

  const fromHash = location.hash.replace("#", "");
  render(PAGES.some((p) => p.id === fromHash) ? fromHash : "home");
})();
