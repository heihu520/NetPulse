# NetPulse 功能测试与本地构建验证记录

**测试日期**：2026-12-07  
**构建环境**：Windows x64 本地原生 MSVC (`rustc 1.99.1`, `stable-x86_64-pc-windows-msvc`) + WSL2 交叉核对

---

## 1. 单元测试记录

### 1.1 `netpulse-history`（SQLite WAL 分级历史引擎）
| 测试用例 | 覆盖场景 | 结果 |
| :--- | :--- | :--- |
| `tiered_aggregation_cross_day_and_missing_sensors` | UTC+8 跨日滚动、分钟/小时/日/月四级自动归并、按网卡累计、缺失传感器保持 `None`（不写 0）、会话覆盖时长统计 | PASS |
| `retention_prune_preserves_daily_rollups` | 过期分钟/小时表自动清理、永久日/月汇总完整保留 | PASS |
| `csv_export_and_online_backup_restore` | UTF-8 BOM CSV 导出、SQLite Online Backup API 热备份、清空后校验恢复 | PASS |
| `memory_ring_respects_capacity_and_peaks` | 内存 L0 秒级环形缓冲容量上限与滑动窗口峰值计算 | PASS |

### 1.2 `netpulse-core`（网络去重、防峰值、任务栏布局与动画）
| 测试用例 | 覆盖场景 | 结果 |
| :--- | :--- | :--- |
| `clash_tun_does_not_double_count_with_physical_nic` | Clash Wintun 作为默认路由时自动识别物理出口网卡，避免物理 + 虚拟双倍累计 | PASS |
| `sleep_resume_and_counter_reset_never_produce_fake_spikes` | 休眠恢复与网卡计数器重置/回绕时丢弃异常拍，零虚假峰值 | PASS |
| `settings_roundtrip_and_on_demand_collectors` | 设置 JSON 持久化、默认锁定位置与鼠标穿透开启、隐藏模块自动停用对应高频采集器 | PASS |
| `smooth_value_converges_without_overshoot` | 指数阻尼平滑插值在多步迭代下严格单调收敛、无过冲弹跳 | PASS |
| `latency_window_computes_avg_and_loss` | 滑动窗口计算平均 ICMP 延迟与丢包率 | PASS |
| `format_speed_switches_units_cleanly` | `B/s` / `KB/s` / `MB/s` / `GB/s` 自动切换与格式化 | PASS |
| `taskbar_layout_recalculates_width_without_gaps_and_handles_na` | 隐藏模块自动紧缩总宽度零空白占位、缺失传感器显示 `N/A`、零流量强制进度条归零 | PASS |

---

## 2. 本地 Windows MSVC 原生构建验证

- `cargo check -p netpulse --target-dir target-win`：通过（0 errors）。
- `cargo test -p netpulse-core -p netpulse-history --target-dir target-win`：Windows 原生测试全量通过。
- `cargo build --release -p netpulse --bin NetPulse --target-dir target-win`：本地产出 `dist/NetPulse.exe` 与绿色便携包 `dist/NetPulse-Portable-x64.zip`。
