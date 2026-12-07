# NetPulse 产品与技术架构设计方案

> **项目定位**：基于开源项目 [Ray-lea/Argus](https://github.com/Ray-lea/Argus) 二次开发的独立、轻量化、高颜值 Windows 11/10 原生任务栏系统与网络监控工具。  
> **技术栈**：Rust (Edition 2024) + GPUI Kit (`gpui-pre` / `gpui-pre-windows`) + Win32 / NT Native API + DirectWrite + SQLite  
> **开源协议**：沿用 Argus 的 `AGPL-3.0-or-later`（保留原项目版权声明、许可证及第三方声明）。

---

## 1. Argus 源码分析与复用策略

在阅读并分析 `Ray-lea/Argus`（基线 `v0.7.0` / commit `ab8e2d11`）源码后，确认其为纯 Rust 原生架构（零 Electron / 零 WebView），已具备极其成熟的任务栏嵌入、DirectWrite 文本渲染、NT/D3DKMT 硬件采集及特权传感器服务能力。NetPulse 将**最大化复用底层采集与宿主能力，聚焦重塑任务栏视觉、网络统计、SQLite 分级历史与轻量化主界面**。

### 1.1 系统总体架构

```mermaid
flowchart TB
    subgraph Collection["采集与服务层 (复用 + 增强 argus-core / argus-service)"]
        Sys["CPU / 内存 / 电池\n(NT Native / PDH / IOCTL)"]
        Gpu["GPU / 显存\n(D3DKMT + NVML + D3 电源门控)"]
        Disk["磁盘使用率 / 速度 / 温度\n(微软自带驱动白名单防蓝屏)"]
        Net["网络采集增强\n(GetIfTable2 + 虚拟网卡去重 + 防峰值 + 异步 ICMP)"]
        Svc["可选特权服务 (argus-service)\nPawnIO 固定模块读取 CPU 温度/MSR"]
    end

    subgraph Storage["数据调度与历史层 (新增 netpulse-history)"]
        Bus["采样调度器\n(独立线程 / 按需采集 / 休眠感知)"]
        MemRing["内存环形缓冲\n秒级 · 最近 5 分钟"]
        Sqlite["SQLite WAL 批量写入\n分钟(30天) / 小时(365天) / 日月(永久)"]
    end

    subgraph Presentation["原生呈现层 (src-gpui)"]
        Taskbar["任务栏组件 (独立线程)\nShell_TrayWnd 分层子窗口\nDirectWrite 等宽数字 + 细进度条\n位置锁定 & 鼠标穿透"]
        Tray["系统托盘 (shell/tray.rs)\n穿透状态总入口菜单"]
        MainWin["GPUI 主窗口 (Mica 云母)\n总览 / 硬件 / 网络 / 历史 / 设置\n(全站禁用折线图)"]
    end

    Sys & Gpu & Disk & Net & Svc --> Bus
    Bus --> MemRing
    Bus -->|"30-60s 批量事务刷盘"| Sqlite
    Bus -->|"无锁快照推送"| Taskbar
    Bus -->|"按需订阅"| MainWin
    Sqlite -->|"聚合查询 / CSV / 备份"| MainWin
    Tray -->|"打开主窗 / 切换锁定与穿透"| MainWin
    Tray --> Taskbar
```

### 1.2 Argus 模块复用与改造矩阵

| 能力域 | Argus 现有模块 | 策略 | NetPulse 改造与增量说明 |
| :--- | :--- | :--- | :--- |
| **核心硬件采集** | `crates/argus-core/src/hardware/{cpu,memory,gpu,disk,battery,nvml,vendor_gpu,sensors}.rs` | **直接复用** | 完整保留 NT/D3DKMT/NVML 采集、Intel RST/VMD 磁盘防蓝屏驱动白名单、混合显卡 D3 断电门控、禁用危险 ACPI Thermal Zone 等成熟安全机制；增加按需采集开关（隐藏模块暂停高频采集）。 |
| **CPU 温度/功耗** | `crates/argus-service` (PawnIO) + `hardware/kernel_sensors.rs` + PDH RAPL | **直接复用** | 功耗优先通过无特权 RAPL 获取；CPU 温度经可选特权服务 PawnIO 读取；未安装或不可用时诚实展示 `N/A` 或自动隐藏。 |
| **网络采集** | `crates/argus-core/src/hardware/net.rs` | **深度增强** | 复用 `GetIfTable2` 与 `GetAdaptersAddresses`；新增 4 种网卡选择模式、Clash TUN/VPN/Hyper-V/WSL 去重防双算、计数器重置/休眠防峰值、异步 ICMP 延迟与丢包率采集、上传/下载量程管理。 |
| **任务栏嵌入** | `src-gpui/src/shell/taskbar.rs` + `taskbar/classic.rs` | **复用 + 增强** | 复用独立线程消息循环、`Shell_TrayWnd` / `Shell_SecondaryTrayWnd` 子窗口嵌入、`MSTaskSwWClass` 缩短、Explorer 重启重建、多屏/DPI 适配；新增**位置锁定**与**鼠标穿透（`WS_EX_TRANSPARENT`）**独立开关、任务栏自动隐藏/全屏让位增强、Acrylic 材质支持。 |
| **任务栏渲染** | `src-gpui/src/shell/taskbar_draw.rs` + `argus-view-logic/src/taskbar_layout.rs` | **视觉重构** | 复用 DirectWrite 亚像素等宽数字渲染与 `PaintScratch` 零分配缓冲；重构布局为 NetPulse 专属的 7 模块横向无边框三层结构 + 独立双排实时网速（含柔色箭头底板与 2–3 DIP 平滑插值进度条）。 |
| **系统托盘与宿主** | `shell/tray.rs`, `instance.rs`, `autostart.rs`, `shell.rs` | **直接复用** | 复用托盘图标、单实例锁、开机自启、Win11 原生 Mica 材质与系统深浅主题监听；扩展托盘右键菜单，作为开启鼠标穿透后的核心交互入口。 |
| **历史数据存储** | `crates/argus-core/src/history/` (ARGH v3/v4 二进制) | **替换为 SQLite** | Argus 原历史记录偏向每进程回放；NetPulse 新增 `crates/netpulse-history`（SQLite WAL），精准实现 4 级分级聚合、按网卡流量、硬件均值/峰值、覆盖区间记录、CSV 导出与备份恢复。 |
| **主窗口 UI** | `src-gpui/src/frontend/` | **裁剪 + 重构** | 裁剪 Argus 任务管理器（进程/句柄/服务/启动项）以降低资源占用；重构为 5 个无折线图模块化页面（总览、硬件监控、网络监控、历史统计、偏好设置）。 |
| **构建与发布** | `scripts/`, `packaging/windows/`, `.github/workflows/` | **复用改造** | 复用 MSVC 构建链与 NSIS 打包体系，适配 NetPulse 绿色便携版 ZIP + 安装版 EXE + GitHub Actions 自动构建。 |

---

## 2. 任务栏布局与视觉设计规范

### 2.1 横向模块化结构

任务栏组件默认停靠在系统托盘区域左侧，采用紧凑的横向模块化排布，模块之间**仅通过留白区分，不绘制外围描边、卡片边框或厚重阴影**：

```text
┌─────────────────────────────────────────────────────────────────────────────────────────────┐
│  CPU     │  CPU温度  │  内存     │  GPU     │  显存     │  磁盘     │  [↑]     1.24 MB/s    │
│  24%     │  56°C    │  62%     │  18%     │  41%     │  3%      │  ━━━━━━━━━━░░░░░░░░░  │
│  ━━━░░░  │  ━━━━░░  │  ━━━━░░  │  ━━░░░░  │  ━━━░░░  │  ━░░░░░  │  [↓]    18.60 MB/s    │
│          │          │          │          │          │          │  ━━━━━━━━━━━━━━━░░░░░  │
└─────────────────────────────────────────────────────────────────────────────────────────────┘
  (注：虚线仅示意模块逻辑边界，实际渲染中无任何分割线与外框，仅靠可调模块间距留白区分)
```

1. **硬件监控模块（CPU / CPU温度 / 内存 / GPU / 显存 / 磁盘 / 可选电池）**：统一采用**三层结构**：
   - **上层**：彩色监控项目名称（轻量字重，支持自定义配色）。
   - **中层**：主要数值 + 单位。数字强制启用 DirectWrite `tnum`（等宽数字），单位字号比主数值小 20%–25% 且保持高可读性，基线对齐避免抖动。
   - **下层**：2–3 DIP 高度的细圆角进度条（底层 12%–15% 同色/中性轨道，前景为项目强调色，支持 180ms 缓动插值）。
2. **实时网络模块**：采用**独立双排结构**（禁用折线图）：
   - **第一排（上传）**：左侧翡翠绿色半透明圆角底板（无描边）+ 向上箭头；右侧等宽上传速率数值（右对齐）；数值下方紧贴 2 DIP 细圆角动态进度条。
   - **第二排（下载）**：左侧海洋蓝色半透明圆角底板（无描边）+ 向下箭头；右侧等宽下载速率数值（右对齐）；数值下方紧贴 2 DIP 细圆角动态进度条。
   - 零流量时进度条平滑归零；两排箭头严格左对齐，数值严格右对齐。
3. **动态宽度重算**：任意模块隐藏或调整顺序时，立即在 `taskbar_layout` 中重新测量并紧缩窗口物理宽度，**零空白占位**；当任务栏剩余空间不足时，复用 Argus 的空间测量机制按优先级优雅折叠，绝不遮挡任务栏按钮与通知区域。

### 2.2 Fluent Design 材质与色彩体系

| 监控项目 | 浅色模式默认色 | 深色模式提亮建议色 | 说明 |
| :--- | :--- | :--- | :--- |
| **CPU** | `#279AC7` | `#4EC3F0` | 天空蓝，深色模式提高明度以保证对比度 |
| **CPU 温度** | `#38B5BF` | `#5CD8E2` | 青碧色；超过高温阈值（如 85°C）可平滑过渡至警示色 |
| **内存** | `#947BD5` | `#B49DF2` | 柔和紫 |
| **GPU** | `#58A86E` | `#74C98B` | 森林绿 |
| **显存** | `#DC83A8` | `#F29FC1` | 玫瑰粉 |
| **磁盘** | `#D5A348` | `#EFC168` | 琥珀金 |
| **上传速率** | `#218675` | `#39B39E` | 翡翠绿（箭头底板取同色 14%–18% 透明度） |
| **下载速率** | `#247BA5` | `#46A4D4` | 海洋蓝（箭头底板取同色 14%–18% 透明度） |

**原生毛玻璃与安全降级策略**：
- **主窗口**：Windows 11 Build 22621+ 启用原生 **Mica**（`DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_MAINWINDOW`）或用户可选 **Acrylic**（`DWMSBT_TRANSIENTWINDOW`）；Windows 10 / 早期 Win11 降级为 `SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND)`；若系统关闭透明效果或不支持，则平滑降级为高质感半透明/不透明主题底色。
- **任务栏组件**：
  - **模式 A（默认，原生融入）**：采用 `WS_EX_LAYERED` 预乘 BGRA 透明子窗口嵌入 `Shell_TrayWnd`，天然透出 Windows 11/10 任务栏自身的原生 Acrylic 毛玻璃材质，零接缝、零边框、稳定性最高。
  - **模式 B（独立 Acrylic 底板，可调节透明度）**：当用户调高独立毛玻璃底板透明度时，优先在支持 DWM Acrylic 的独立托管层启用 `ACCENT_ENABLE_ACRYLICBLURBEHIND`；若系统版本或任务栏子窗口约束不支持，自动回退至原生融入模式或可控半透明降级，**绝不以牺牲任务栏稳定性或造成 Explorer 闪烁为代价强行注入**。

---

## 3. 任务栏固定、防误触与极端场景适配

### 3.1 位置锁定与鼠标穿透（独立开关，默认双开）

| 设置项 | 默认值 | Win32 实现机制 | 交互表现 |
| :--- | :--- | :--- | :--- |
| **锁定组件位置** | **开启** | 禁用拖动热区与位置写入；固定锚定在托盘左侧（支持用户微调偏移量并持久化至 `settings.json`） | 防止误拖动导致布局错位 |
| **鼠标穿透** | **开启** | 窗口样式附加 `WS_EX_TRANSPARENT`，且 `WM_NCHITTEST` 返回 `HTTRANSPARENT` | 鼠标点击、右键、滚轮完全穿透至底层任务栏，零误触 |
| **禁止抢占焦点** | **强制常开** | `WS_EX_NOACTIVATE \| WS_EX_NOPARENTNOTIFY` + 独立线程消息循环 | 永不打断全屏游戏、输入法或当前前台窗口焦点 |

> **穿透开启后的管理入口**：当鼠标穿透开启时，用户通过**系统托盘图标**（左键打开主窗口，右键弹出菜单）快速访问：打开主窗口、查看历史统计、偏好设置、一键切换「鼠标穿透」、一键切换「锁定位置」、暂停/恢复监控、退出程序。

### 3.2 极端系统场景恢复机制

- **Explorer 重启恢复**：主宿主监听注册消息 `RegisterWindowMessageW("TaskbarCreated")`，同时任务栏线程保持 500ms 轻量心跳检测 `IsWindow(parent_hwnd)`；Explorer 重启后自动重新查找 `Shell_TrayWnd` / `Shell_SecondaryTrayWnd` 并重建子窗口与托盘图标。
- **系统重启与休眠恢复**：位置、锁定状态、穿透状态持久化存储；监听 `WM_POWERBROADCAST`（`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`），唤醒后重校验任务栏几何位置并重置网络采样基线。
- **任务栏自动隐藏**：检测 `SHAppBarMessage(ABM_GETSTATE)` 的 `ABS_AUTOHIDE` 状态及任务栏矩形是否在屏幕可见区外，任务栏收起时自动隐藏组件，唤出时同步显现。
- **多显示器与 DPI 缩放**：支持主显示器、指定显示器或全屏多任务栏同步显示；响应 `WM_DPICHANGED` 与 `WM_DISPLAYCHANGE`，实时重建 DirectWrite 缩放参数与物理像素缓冲区。
- **全屏应用与游戏场景**：通过 `SHQueryUserNotificationState`（`QUNS_RUNNING_D3D_FULL_SCREEN` / `QUNS_BUSY`）与前景窗口全屏检测，在全屏应用覆盖任务栏时自动暂停任务栏重绘并让位，降低游戏期间的 CPU/GPU 干扰。

---

## 4. 硬件监控与网络监控逻辑设计

### 4.1 硬件监控指标与安全边界

| 模块 | 采集指标 | 技术来源（复用 Argus） | 缺失与降级处理 |
| :--- | :--- | :--- | :--- |
| **CPU** | 使用率、当前频率、温度、功耗 | NT `NtQuerySystemInformation` + PDH 实际频率 + PDH RAPL 功耗 + PawnIO 温度 | 无特权服务或不支持的 CPU 温度/功耗显示 `N/A`（可选自动隐藏），绝不虚构或显示 `0` |
| **内存** | 使用率、已用、总容量、可用 | `GlobalMemoryStatusEx` | 标准用户全支持 |
| **GPU** | 使用率、温度、核心频率、功耗 | D3DKMT 节点/适配器性能 + NVML/AMD ADL/Intel IGCL + **D3 断电门控** | 混合显卡独显休眠时跳过驱动查询防唤醒；无数据项显示 `N/A`；支持多显卡选择 |
| **显存** | 使用率、已用、总容量 | D3DKMT Segment Residency | 核显共享显存与独显专用显存清晰区分 |
| **磁盘** | 温度、使用率、剩余容量、读写速率 | PDH/IOCTL 性能 + `GetDiskFreeSpaceExW` + `StorageDeviceTemperatureProperty` | **严格仅对微软自带驱动（`stornvme`/`storahci`/`atapi`）查温度**，防止第三方 Intel RST/VMD 驱动蓝屏；空闲机械盘不唤醒停转 |
| **网络** | 实时上传/下载、当前网卡、延迟、丢包率、今日流量 | `GetIfTable2` + `GetAdaptersAddresses` + 异步 `IcmpSendEcho` | 见 4.2 节防重与防峰值机制 |
| **电池（可选）** | 当前电量、充放电状态、功率 | `IOCTL_BATTERY_QUERY_STATUS` (SetupDi) | 台式机无电池时自动隐藏该模块 |

### 4.2 网络监控核心算法（防重复统计 & 防虚假峰值）

1. **四种网卡选择模式**：
   - **自动识别当前联网网卡（默认）**：通过 `GetBestInterfaceEx` 查询默认路由（如 `1.1.1.1` / `0.0.0.0`）对应的物理出口接口 LUID；若检测到默认路由指向虚拟网卡（如 Clash TUN / VPN），则默认追踪**底层实际承载流量的活跃物理网卡**（或提供「仅统计 TUN 虚拟网卡」显式切换），确保物理网卡与虚拟网卡**绝不叠加求和**。
   - **监控所有选中的物理网卡**：仅汇总用户勾选的 `hardware == true` 物理适配器。
   - **手动选择指定网卡**：锁定单一接口 LUID。
   - **单独监控虚拟网卡**：允许高级用户专门观察 Clash TUN / WireGuard / WSL / Hyper-V 虚拟交换机流量。
2. **虚拟网卡识别规则**：综合 `MIB_IF_ROW2.InterfaceAndOperStatusFlags` 的 `HardwareInterface` / `FilterInterface` 标志、接口类型（`IF_TYPE_TUNNEL = 131`、`IF_TYPE_PROP_VIRTUAL = 53`）及驱动描述特征（Wintun / TAP / Clash / Tailscale / vEthernet / Hyper-V / WSL），在 UI 中明确标注「物理」或「虚拟」徽章。
3. **防虚假速率峰值（Sanity Filter）**：
   - 使用单调时钟 `Instant` 计算真实采样间隔 $\Delta t$。
   - 若发生**休眠唤醒**、**网卡重连/LUID 变更**、**计数器回绕或归零**（`curr < prev`）、或 $\Delta t < 0.1\text{s}$ / $\Delta t > 5 \times \text{interval}$，则丢弃该拍差值并重置基线，速率记为 `0` 且不写入历史峰值。
   - 若单拍计算速率超过网卡标称链路速率 `link_speed / 8` 的 1.5 倍（且 `link_speed > 0`），判定为驱动计数器跳变并丢弃。
4. **单位与进度条量程**：
   - 速率自动切换 `B/s`、`KB/s`、`MB/s`、`GB/s`（支持设置切换 `B/s` 与 `bps`）。
   - 上传与下载**独立计算进度条比例**：
     - **自动量程**：维护滑动窗口（如最近 60 秒）的最大值并应用指数衰减平滑（最低保底阈值如 `128 KB/s`，避免微小背景流量占满进度条）；零流量时强制归零。
     - **手动固定量程**：用户分别设定上传/下载上限（如上行 50 Mbps、下行 500 Mbps）。
5. **网络延迟与丢包率**：
   - 独立后台线程每 2–5 秒（可配）通过 Windows 原生 `IcmpSendEcho` 向用户配置的目标（默认可配置如网关或公共 DNS，不硬编码隐私外联，支持关闭）发送探测包，基于最近 20 次样本滑动计算平均延迟与丢包率。

---

## 5. 历史数据统计与 SQLite 分级存储架构

### 5.1 四级分级聚合策略

| 层级 | 存储介质 | 粒度 | 默认保留 | 写入策略 | 用途 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **L0 秒级** | 内存 `VecDeque` | 1 秒（随采集频率） | 最近 5 分钟 | 纯内存环形覆盖，零写盘 | 实时速率平滑、即时波动参考 |
| **L1 分钟级** | SQLite `metrics_minute` / `nic_minute` | 1 分钟 | 30 天（可调） | 内存累积，每 60 秒或优雅退出时单事务批量刷盘 | 今日 / 昨日 / 精细区间查询 |
| **L2 小时级** | SQLite `metrics_hour` / `nic_hour` | 1 小时 | 365 天（可调） | 跨小时自动从分钟级归并写入 | 最近 7 天 / 本周 / 本月查询 |
| **L3 日/月级** | SQLite `metrics_daily` / `metrics_monthly` 等 | 1 天 / 1 月 | 永久保存 | 跨日/跨月增量累加更新 | 本年 / 全部历史 / 自定义长区间查询 |

### 5.2 核心表结构设计（SQLite WAL 模式）

- `coverage_sessions(id, start_ts_utc, end_ts_utc, boot_ts_utc, tz_offset_sec)`：记录程序实际运行区间。**程序未运行期间不插入零值或伪造记录**，查询页面顶部明确展示“当前区间数据覆盖率 / 有效采集时长”。
- `hw_minute / hw_hour / hw_daily / hw_monthly`：按桶时间戳（UTC 秒）及本地日期键（`YYYY-MM-DD` / `YYYY-MM`）存储 `sample_count` 及各硬件指标（CPU 使用率/温度、内存使用率、GPU 使用率/温度、显存占用率、磁盘温度）的 `avg` 与 `max`（缺省为 `NULL`，不污染均值）。
- `nic_minute / nic_hour / nic_daily / nic_monthly`：按 `(bucket_ts, nic_guid)` 存储 `nic_name`、`tx_bytes`、`rx_bytes`、`avg_tx_bps`、`avg_rx_bps`、`max_tx_bps`、`max_rx_bps`、`sample_count`。

### 5.3 边界与数据安全保障

- **跨日/跨月与时区/系统时间变化**：底层桶以 UTC 时间戳存储，同时保留本地时间归属与会话记录；遇到系统时间回拨或跨时区移动时，通过单调时钟保护采集步长，避免负时长或重复累计。
- **防数据丢失**：启用 `PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;`，捕获 `WM_QUERYENDSESSION` / `WM_ENDSESSION` / `Ctrl+C` 等退出事件，确保内存中未刷盘的当前分钟数据立即落盘。
- **维护与导出**：支持自定义数据库目录（迁移时校验写权限与完整性）、一键导出指定区间与维度的 **UTF-8 BOM CSV**（Excel 直接打开无乱码）、基于 SQLite Online Backup API 的热备份与校验恢复、按时间清理历史数据。

---

## 6. 主窗口、偏好设置与交互设计

### 6.1 主窗口信息架构（全站无折线图）

主窗口采用 Windows 11 圆角 Mica 毛玻璃窗口 + 左侧紧凑导航栏 + 右侧自适应模块化卡片流：

1. **总览（Overview）**：
   - 顶部双排核心数字卡：实时上传/下载速率、今日累计流量、当前网卡与延迟/丢包状态。
   - 中部硬件状态网格（自适应 2–3 列）：CPU、CPU温度、内存、GPU、显存、磁盘（及可选电池）卡片，每张卡片包含主数值、细圆角进度条及关键副指标（频率、已用/总量、功耗）。
2. **硬件监控（Hardware）**：
   - 按设备分类展示完整实时参数（CPU 频率/温度/功耗、内存已用/可用/总量、多显卡切换与显存详情、多磁盘温度/剩余容量/实时读写速度、电池充放电功率）。
   - 缺失传感器清晰标注 `N/A` 并附原因提示（如“需启用传感器服务”或“驱动不支持”）。
3. **网络监控（Network）**：
   - 当前活跃网卡详情卡片（名称、物理/虚拟标签、IPv4/IPv6、MAC、链路速率、延迟、丢包率）。
   - 全部适配器列表：支持横向占比条对比各网卡实时流量与今日累计流量，快速切换监控模式。
4. **历史统计（History）**：
   - 顶部快捷时间范围切换：`今日 | 昨日 | 最近7天 | 本周 | 本月 | 本年 | 全部历史 | 自定义日期范围`。
   - 数据覆盖范围提示条（明确标注有效监测时长与未运行空窗）。
   - **网络历史区**：累计上传、累计下载、总流量、平均/最高速率数字卡片 + 按网卡横向占比条 + 按日/月/年明细列表。
   - **硬件历史区**：CPU/内存/GPU/显存/磁盘的「平均值 vs 峰值」双层对比进度条卡片 + 分时段统计表格。
   - **严格禁用折线图**，全部采用数字卡片、横向进度条、占比条与虚拟化列表。
5. **偏好设置（Settings）**：采用分组设置页，严格覆盖需求第 10 节全部配置项：
   - **显示设置**：模块显隐开关、拖拽排序、字号、模块宽度与间距、各项目浅/深色自定义配色、毛玻璃透明度、系统主题跟随（浅色/深色/跟随系统）。
   - **任务栏设置**：固定位置与微调、锁定位置开关、鼠标穿透开关、目标显示器选择、多屏显示开关、自动隐藏与全屏让位适配。
   - **监控设置**：采集频率（默认 1s，支持 0.5s–5s）、网卡选择模式与列表、默认显卡/磁盘选择、温度单位（°C / °F）、网速单位（B/s / bps）、自动/固定量程配置、延迟探测目标。
   - **历史设置**：分钟/小时数据保留天数、数据库存储位置与迁移、CSV 导出、备份与恢复、清理历史数据。
   - **系统设置**：开机自启动、启动后最小化到托盘、系统托盘显示、单实例运行提示、可选传感器服务状态、恢复默认设置。

---

## 7. 性能、兼容性与分阶段开发计划

### 7.1 低资源占用与性能目标

- **线程解耦**：采集线程、SQLite 异步写盘线程、任务栏 Win32 渲染线程、GPUI 主窗口线程完全隔离，UI 线程永不阻塞。
- **按需采集**：用户隐藏 GPU 或磁盘模块且主窗口未打开时，跳过对应高开销查询（如 NVML/磁盘温度 IOCTL）。
- **空闲目标**：主窗口隐藏、仅任务栏运行时，稳态 CPU 占用 < 0.5%–1%，常驻内存显著低于 Electron 应用（目标 25–45 MB 级，复用 Argus 隐藏堆压缩机制）。

### 7.2 已知系统兼容性限制（透明披露）

1. **CPU 温度**：受 Windows 安全模型限制，标准用户无法直接读取 CPU MSR/SMU 寄存器；需启用随附的可选特权传感器服务（PawnIO），无管理员权限或绿色便携模式下将显示 `N/A` 或自动隐藏。
2. **部分存储控制器磁盘温度**：使用 Intel RST / VMD 第三方存储驱动的硬盘，为避免已知驱动蓝屏/卡死风险，主动跳过温度探测并显示 `N/A`。
3. **Windows 10 毛玻璃材质**：Windows 10 原生不支持 Mica 材质，主窗口将自动降级为 Acrylic 或主题纯色背景。

### 7.3 分阶段实施路线图

| 阶段 | 核心交付内容 | 验收重点 |
| :--- | :--- | :--- |
| **Phase 1：仓库初始化与底座裁剪** | 基于 Argus 建立 NetPulse Rust Workspace，保留 `argus-core`/`argus-service`/`src-gpui` 骨架，遵守 AGPL-3.0 声明与构建脚本。 | `cargo check` 与 Windows x64 构建跑通。 |
| **Phase 2：任务栏核心重塑** | 实现 7 模块三层布局 + 双排网速（DirectWrite 等宽 + 2–3 DIP 平滑进度条）、动态宽度重算、独立位置锁定与鼠标穿透、Explorer/DPI/全屏恢复、托盘控制菜单。 | 任务栏视觉对齐规范，无边框零抖动，穿透与锁定稳定。 |
| **Phase 3：网络增强与 SQLite 历史** | 实现 4 种网卡模式、虚拟网卡去重、防峰值算法、异步 ICMP；完成 `netpulse-history` 四级聚合、WAL 批量写入、CSV 导出与备份恢复。 | 休眠/断网无假峰值，跨日/重装不丢数据，零伪造缺口。 |
| **Phase 4：主窗口与偏好设置** | 构建无折线图 5 大导航页（Mica 材质、自适应卡片、占比条、历史表格）及完整偏好设置与实时生效联动。 | 浅/深色切换流畅，无截断跳动，所有设置持久化生效。 |
| **Phase 5：打包、CI 与验收交付** | 产出 Release x64 EXE、绿色便携版 ZIP、可选 NSIS 安装版、GitHub Actions 工作流、中文 README、许可证说明、功能测试记录与更新日志。 | 完整交付物齐备，资源占用与稳定性达标。 |
