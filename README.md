# NetPulse

> 一款独立、轻量化、高颜值的 Windows 11/10 原生任务栏系统与网络监控软件。  
> 基于开源项目 [Ray-lea/Argus](https://github.com/Ray-lea/Argus) 进行二次开发，保留其成熟的 Rust + GPUI Kit + Win32 / NT Native 底层采集与原生渲染技术栈（**零 Electron / 零 WebView**）。

---

## 核心特性

### 1. 任务栏横向无边框模块化显示
- 默认模块顺序：`CPU | CPU温度 | 内存 | GPU | 显存 | 磁盘 | 实时网速`（可选扩展：`电池`）。
- **硬件监控三层结构**：上层彩色项目名称、中层等宽数字（`tnum`）+ 清晰小号单位、下层 2–3 DIP 细圆角平滑进度条。
- **实时网速双排结构**：上排翡翠绿上传、下排海洋蓝下载；左侧柔色半透明无描边圆角箭头底板（左对齐），右侧等宽速率数值（右对齐），下方 2 DIP 动态进度条；**全站禁用折线图**。
- **120Hz+ 高刷新率自适应动画**：自动探测所在显示器的实际刷新率（支持 60Hz / 120Hz / 144Hz / 165Hz / 240Hz），动画过渡期间以显示器原生高刷率驱动指数阻尼平滑插值（无闪烁、无弹跳），数值静止后自动降低轮询频率以节省 CPU。
- **零空白占位**：隐藏或重排任意模块后自动重算组件物理宽度。

### 2. 任务栏固定、防误触与极端场景恢复
- 独立线程 Win32 分层子窗口嵌入 `Shell_TrayWnd`（非普通桌面置顶浮窗），默认停靠在系统托盘左侧。
- **位置锁定**与**鼠标穿透（`WS_EX_TRANSPARENT`）**作为独立设置，**默认双开**；穿透开启后可通过系统托盘菜单随时打开主窗口、查看历史、进入设置或一键切换穿透/锁定状态。
- 永不抢占前台窗口焦点（`WS_EX_NOACTIVATE`），自动适配 Explorer 重启恢复（`TaskbarCreated`）、系统休眠唤醒、DPI 缩放、任务栏自动隐藏及全屏游戏自动隐藏让位。

### 3. 真实硬件采集与智能网络监控
- 直接复用 Argus 的 NT 原生 API / D3DKMT / NVML / Vendor GPU / PDH RAPL / 电池 IOCTL 采集。
- 支持 **4 种网卡选择模式**：自动识别当前联网网卡（默认）、监控选中物理网卡、手动指定网卡、单独监控虚拟网卡。
- **Clash TUN / VPN / Hyper-V / WSL 防重复累计**：自动识别虚拟网卡与物理网卡，默认追踪物理出口网卡，避免同一流量被双倍统计。
- **防虚假速率峰值**：针对网卡断开重连、休眠唤醒、计数器重置/回绕、超物理链路速率跳变进行严格过滤。
- 支持独立异步 ICMP 延迟与丢包率监测、上传/下载独立自动量程与固定量程。

### 4. SQLite 本地分级历史统计
- 纯本地运行，不依赖服务器、账号或云服务。
- **四级分级聚合**（SQLite WAL 模式 + 按分钟单事务批量写入）：
  - 秒级：内存环形缓冲最近 5 分钟（零写盘）
  - 分钟级：默认保留 30 天
  - 小时级：默认保留 365 天
  - 每日 / 每月汇总：永久保存
- 支持今日、昨日、最近 7 天、本周、本月、本年、全部历史、自定义日期范围，以及按日/月/年与按网卡流量占比查询。
- 明确记录实际运行会话覆盖时长，未运行期间不编造数据；支持 UTF-8 BOM CSV 导出、在线热备份与恢复、历史清理。

---

## 本地构建方法（Windows x64 MSVC）

环境要求：Windows 11 / 10 x64、Rust（`stable-x86_64-pc-windows-msvc`）、Visual Studio Build Tools（MSVC）。

```bat
:: 仅编译检查
scripts\build-local.bat check

:: 运行单元测试
scripts\build-local.bat test

:: 本地构建 Release EXE (输出 dist\NetPulse.exe)
scripts\build-local.bat release

:: 本地构建绿色便携版 (输出 dist\NetPulse-Portable-x64.zip)
scripts\build-local.bat portable
```

### 绿色便携模式说明
在 `NetPulse.exe` 同级目录放置 `portable.flag` 文件时，程序自动将 `settings.json` 与 `netpulse_history.db` 存储在同级 `./data/` 目录中；否则存储在 `%LOCALAPPDATA%\NetPulse\`。

---

## 兼容性限制说明

1. **CPU 温度**：受 Windows 安全架构限制，标准用户权限无法直接读取 CPU MSR/SMU 寄存器，且 Argus 已验证读取 ACPI Thermal Zone 可能导致部分笔记本锁频。绿色便携/标准权限运行时 CPU 温度将诚实显示 `N/A`（或在偏好设置中自动隐藏），绝不虚构或归零。
2. **部分存储控制器磁盘温度**：为防止 Intel RST / VMD 第三方存储驱动出现已知系统冻结或蓝屏问题，磁盘温度仅对 Microsoft 原生驱动（`stornvme`、`storahci`、`atapi`）启用，其余控制器显示 `N/A`。
3. **Windows 10 材质降级**：Windows 10 原生不支持 Win11 Mica 云母材质，主窗口将自动平滑降级为主题纯色/半透明背景。

---

## 开源致谢与许可证

本项目基于开源项目 **[Ray-lea/Argus](https://github.com/Ray-lea/Argus)**（v0.7.0）进行二次开发，严格遵守原仓库的 **[GNU Affero General Public License v3.0 or later (AGPL-3.0-or-later)](LICENSE)** 开源许可证。  
完整的第三方依赖版权声明见 [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt)。
