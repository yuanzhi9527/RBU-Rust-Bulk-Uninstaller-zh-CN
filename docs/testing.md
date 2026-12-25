# 测试环境

一键运行：`bash scripts/test-all.sh`（Linux/macOS；Windows 上直接 `cargo test --workspace` 跑全量）。

## 构成

- **核心逻辑**（rbu-core）：假文件系统/临时目录 + 模拟注册表，覆盖卸载队列、强制卸载、从目录卸载、残留扫描与清理全流程。
- **GUI 无头渲染**（rbu-gui 测试代码）：egui `Context::run_ui` 渲染列表/详情等界面并断言文案与布局；Linux 上因 windows-future 依赖无法运行，靠 windows-gnu 目标 `cargo check --tests` 保证编译，Windows CI/实机运行。
- **CLI**（rbu-cli）：子命令输出格式与转义回归。
- **静态检查**：安装包 `installer/rbu.iss` 关键标志（shellexec）、双重转义扫描。

## 覆盖矩阵

| 功能 | 测试方式 | Linux 结果 |
|---|---|---|
| 应用扫描/列表/筛选/搜索/排序 | rbu-core/rbu-gui 单测（假数据） | core 通过；gui 仅编译检查 |
| 卸载队列（静默/交互、还原点失败继续、NSIS `_?=`、失败/取消） | runner/quirks 单测（假进程） | 通过（个别路径分隔符用例为 Windows 专属，Linux 失败属既有） |
| 740 提权 | rbu-win32 逻辑 + windows-gnu 编译 | 仅编译检查，实机验证 |
| 从目录卸载（合成条目、保护路径、回收站假实现、残留联动） | directory 单测 + junk 集成 | 通过 |
| 强制卸载（置信度、安全拦截、用户数据豁免） | force/safety 单测 | 通过 |
| 残留搜索（AppData/LocalLow/VirtualStore、Program Files、快捷方式、启动项值、防火墙、兼容性标志、Installer Folders、已注册应用、MSI、COM、事件日志、WER、Prefetch、卸载程序文件、服务、计划任务、注册表键） | junk::registry/paths 单测 + tests/junk.rs 集成（扫描→清理删值） | 通过 |
| 启动项（列举、禁用移入 `.rbu-disabled` 子目录、启用移回、旧后缀迁移） | rbu-win32 单测 | 仅编译检查（Windows 专属） |
| 垃圾/注册表清理等工具页 | rbu-core junk/dead_registry 单测 | 通过 |
| 应用内更新（版本解析比较、资产匹配、校验） | update 单测 | 通过 |
| CLI 子命令输出/转义 | rbu-cli 单测 + 脚本静态扫描 | 通过 |
| GUI 列表+详情布局（960/1280/1600 宽）、浮动细滚动条贴边、列宽拖拽持久化（仅表头可拖、手动范围 28–1200px、名称列可拖、双击复位）、完成页窄窗口关闭按钮可见、向导状态、中文文案 | egui 无头渲染测试 | 仅编译检查，Windows 运行 |
| 安装包脚本 iss 标志 | 脚本 grep 静态检查 | 通过 |

## 边界（不假装全覆盖）

- rbu-win32 的真实注册表/服务/回收站/UAC 行为只能在 Windows 实机验证；Linux 上以假实现覆盖逻辑层。
- GUI 像素级布局与拖拽手感需实机确认；无头测试只断言文案存在、不溢出、不崩溃。
- rbu-core 全量单测在 Linux 有既有失败（Windows 路径分隔符假设），与本次改动无关；Windows CI 为准。
