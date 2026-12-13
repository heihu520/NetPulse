<div align="center">

# NetPulse

**轻量、原生、高颜值的 Windows 11 / 10 任务栏系统与网络监控工具**

[![Release](https://img.shields.io/github/v/release/heihu520/NetPulse?style=flat-square&color=10E88A)](https://github.com/heihu520/NetPulse/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%2011%20%2F%2010%20x64-0EA5E9?style=flat-square)](https://github.com/heihu520/NetPulse/releases)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-F97316?style=flat-square)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-GPUI%20Kit%20%2B%20Win32%20DWM-A855F7?style=flat-square)](https://github.com/heihu520/NetPulse)
[![Community](https://img.shields.io/badge/Community-LINUX%20DO-38BDF8?style=flat-square)](https://linux.do)
[![License](https://img.shields.io/badge/License-AGPL--3.0--or--later-64748B?style=flat-square)](LICENSE)

**简体中文** | [English](README.en.md)

</div>

---

> **100% 原生 Rust + GPUI Kit + Win32 / DWM / DirectComposition 构建** — **零 Electron / 零 WebView / 零内核驱动**。  
> 基于开源项目 [Ray-lea/Argus](https://github.com/Ray-lea/Argus) 的原生系统采集核心进行深度二次开发，专注于精致的任务栏嵌入式实时监控、永久本地历史档案与极客体验。

---

## 📸 真实运行截图

### 任务栏原生嵌入效果（Win11 左侧停靠 · 紧凑等宽对齐）
<p align="center">
  <img src="docs/screenshots/taskbar-live.png" alt="NetPulse Windows 11 任务栏实时嵌入效果" width="760" />
</p>

### 硬件监控（双显卡智能追踪 · 核显共享显存与功耗）
<p align="center">
  <img src="docs/screenshots/hardware-monitor.jpg" alt="NetPulse 硬件监控页面" width="820" />
</p>

### 季度全指标热力图与历史统计
<p align="center">
  <img src="docs/screenshots/history-heatmap.jpg" alt="NetPulse 历史统计与季度热力图" width="820" />
</p>

### 热力图多指标独立色彩自定义（100 刻度精调滑块）
<p align="center">
  <img src="docs/screenshots/history-custom-color.jpg" alt="NetPulse 自定义热力图色彩" width="820" />
</p>

### 浅色云母（Mica Alt）任务栏实时预览
<p align="center">
  <img src="docs/screenshots/taskbar-preview-light.png" alt="NetPulse 浅色云母任务栏预览" width="780" />
</p>

---

## ✨ 核心特性

### 1. 任务栏原生嵌入与 10 套显示风格
- **真正嵌入 `Shell_TrayWnd`**：独立线程 Win32 分层子窗口（非普通置顶浮窗），默认停靠任务栏左侧，支持自由切换左/右停靠与像素级水平偏移调节；永不抢焦点（`WS_EX_NOACTIVATE`），自动适配 DPI 缩放、Explorer 重启恢复、系统休眠唤醒及全屏游戏自动隐藏。
- **10 套独立显示风格 × 8 套解耦配色系统**：
  - 风格：`精密分段弧 C2`、`极简线条`、`水平能量条`、`精密刻度`、`珍珠圆点`、`实时趋势`、`极光渐变`、`柔和胶囊`、`单色商务`、`连续微弧`。
  - 配色：`经典多彩`、`冰川蓝`、`藕荷紫`、`樱花粉`、`翡翠绿`、`琥珀金`、`钛金灰`、`海盐青`，全面自适应深色/浅色/跟随系统模式。
  - **切换主题零位移**：所有风格共享同一套严格光学对齐布局引擎（等宽数字 `tnum`、顶部齐/底部齐/中心轴一致）。
- **120Hz 丝滑动画与防误触**：支持 60Hz–240Hz 显示器自适应指数阻尼平滑插值；提供 `智能防误触` / `完全穿透` / `自由交互` 三种模式与独立位置锁。
- **浮起拖拽自由排序**：在「偏好设置 → 显示与模块」中按住 `⋮⋮` 即可拖起磨砂卡片全窗口跟随指针，120Hz FLIP 邻居让位 + 落位回弹。

### 2. Windows 11 原生高透材质与精致交互
- **原生 DWM 玻璃材质**：支持 `自动推荐`（浅色 Mica Alt 采样壁纸不发灰、深色高对比亚克力）、`云母柔光`、`实时高斯亚克力模糊`、`纯色` 四种材质，并配备 **100 刻度通透度精调滑块**，主窗口、托盘快捷面板与流量悬浮窗 1:1 材质同步。
- **双击任务栏网络区**：瞬间弹出 28 天热力图流量悬浮统计窗；悬停系统托盘图标可弹出防遮挡且完全鼠标穿透的轻量实时概览卡。

### 3. 真实硬件采集与智能网络监控
- **双显卡笔记本智能追踪**：自动模式实时追踪当前活跃显卡（日常桌面跟踪 Intel/AMD 核显，游戏/3D/CUDA 自动无缝切换独显），自动计算核显共享显存并补全 Intel RAPL 功耗；支持在硬件页与设置页手动锁定主监控显卡；底层原生 Win32 PnP D0/D3 门控，绝不误唤醒休眠独显。
- **进程级实时网速排行（「谁在偷跑流量？」）**：零内核驱动原生采样，自动合并多进程应用，实时展示 Top 8 联网进程的上下行速率、活跃连接数与刻度能量条（隐藏至托盘时 0% 后台开销）。
- **防虚拟网卡重复统计**：智能识别 Clash TUN / VPN / Hyper-V / WSL 虚拟网卡，支持 `自动主网卡` / `选中物理网卡` / `手动单卡` / `仅虚拟网卡` 四种模式，并内置休眠跳变与回绕异常过滤。
- **每日 / 每月流量配额告警**：支持分别设置日配额（0–200 GB）与月配额（0–2000 GB），达到 80% 预警任务栏亮琥珀色并提示，达到 100% 亮绯红色告警。

### 4. SQLite 本地永久历史与可视化分析
- **四级分级存储（SQLite WAL 模式）**：秒级内存环（5 分钟零写盘）→ 分钟级（30 天）→ 小时级（365 天）→ **每日 / 每月汇总永久保留**。
- **全指标交互式可视化**：
  - **流量与硬件趋势柱状图**：支持总流量、上传/下载双色堆叠、CPU、内存、温度 5 大指标及近 7/14/30 期悬停查看。
  - **季度全指标热力图**：GitHub 风格季度热力图，支持流量/上传/下载/CPU/内存/GPU/温度 7 大维度切换及多指标独立 HSL 色彩自定义。
  - **全量历史明细台账**：按日、按月（完整自然月）、按年（完整自然年）精确聚合统计并标注汇总天数。
- **数据安全与云同步**：支持 UTF-8 BOM CSV 导出、SQLite 在线热备份与恢复、以及 **WebDAV 多设备云同步**（凭据通过 Windows DPAPI 本机加密存储）。

### 5. 成就勋章系统 & 高清 PNG 个人战报
- **6 大类 · 27 枚真实数据勋章**（含 **5 枚隐藏福利彩蛋**）：覆盖流量里程碑、极速带宽、常伴守望、硬件极限、网络品质与探索彩蛋；隐藏彩蛋未解锁前完全保密仅给趣味线索，达成新目标时触发 **120Hz 物理粒子撒花庆典弹窗**。
- **个人装机与流量战报 PNG 导出**：一键离线渲染 `1200 × 760` SDF 抗锯齿毛玻璃极光战报图（含心电脉冲 Logo、历史总流量、核心硬件清单、金属勋章陈列与 100 格微刻度总进度条）。

### 6. 一键自更新与绿色便携
- 内置 GitHub Releases 检查与一键无感热更新（支持自定义镜像加速前缀）。
- **绿色便携模式**：在 `NetPulse.exe` 同级目录放置空文件 `portable.flag` 时，自动将配置与 SQLite 数据库存放在同级 `./data/` 目录；否则存储在 `%LOCALAPPDATA%\NetPulse\`。

---

## 📦 快速下载与使用

前往 **[GitHub Releases](https://github.com/heihu520/NetPulse/releases/latest)** 下载最新版本：
- **`NetPulse.exe`**：单文件直接运行版。
- **`NetPulse-Portable-x64.zip`**：绿色便携版（内含 `portable.flag`，解压即用，U 盘可随身带走历史数据）。

---

## 🛠️ 本地源码构建（Windows x64 MSVC）

本仓库包含完整项目源码（`crates/netpulse-core`、`crates/netpulse-history`、`crates/netpulse-ui`、`crates/argus-core` 等）。

**环境要求**：Windows 11 / 10 x64、Rust（`stable-x86_64-pc-windows-msvc`，Rust 1.88+）、Visual Studio Build Tools（MSVC）。

```bat
:: 仅编译检查
scripts\build-local.bat check

:: 运行单元测试
scripts\build-local.bat test

:: 本地构建 Release 可执行文件 (输出 dist\NetPulse.exe)
scripts\build-local.bat release

:: 本地构建绿色便携压缩包 (输出 dist\NetPulse-Portable-x64.zip)
scripts\build-local.bat portable
```

---

## ℹ️ 硬件兼容性说明

1. **部分核显/独显传感器**：Intel 核显与 CPU 共享硅片封装，Windows 驱动不提供独立 GPU 温度（通常与 CPU 封装温度一致）；部分轻薄本入门独显（如 MX450）主板无板载功耗采样芯片，NVML 功耗读数会诚实显示 `N/A`，绝不伪造数值。
2. **部分存储控制器磁盘温度**：为规避部分第三方 Intel RST / VMD 驱动已知冻结风险，磁盘温度仅对 Microsoft 原生存储驱动（`stornvme`、`storahci`、`atapi`）启用。
3. **Windows 10 材质兼容**：Windows 10 不支持 Win11 Mica 云母材质，主窗口会自动平滑降级为亚克力/半透明或纯色主题。

---

## 🙏 开源致谢（Acknowledgments）

NetPulse 的诞生与持续演进离不开以下优秀开源项目与社区的启发和基石：

- **[Ray-lea/Argus](https://github.com/Ray-lea/Argus)**：本项目基于 Argus 的 Rust + GPUI Kit + Windows NT Native / D3DKMT / NVML / PDH 硬件与进程采集核心进行二次开发，并深受其现代毛玻璃 UI 审美与工程实践启发，特此致以诚挚感谢！
- **[Zed Industries — GPUI](https://github.com/zed-industries/zed)** 与 **gpui-kit**：提供了极致流畅的 GPU 加速原生桌面渲染引擎。
- **[microsoft/windows-rs](https://github.com/microsoft/windows-rs)**：提供了安全、完备的 Win32 / DWM / WDK / IP Helper Rust 绑定。
- **[rusqlite](https://github.com/rusqlite/rusqlite)** & **SQLite**：为 NetPulse 的四级本地永久历史档案与成就系统提供可靠基石。
- **Rust 开源生态**：`chrono`、`serde`、`png`、`rfd` 等众多优秀 crate 的维护者们。
- **[LINUX DO 社区](https://linux.do)**：感谢 LINUX DO 开源社区与佬友们的交流、反馈与支持！

---

## 📄 开源许可证

本项目严格遵守 **[GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE)** 开源许可证。  
完整的第三方依赖与版权声明请参阅 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt)。
