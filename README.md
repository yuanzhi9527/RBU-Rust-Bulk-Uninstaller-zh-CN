<div align="center">
  <img src="https://raw.githubusercontent.com/5wi5wi/RBU-Rust-Bulk-Uninstaller/main/assets/rbu-icon.svg" alt="RBU 图标" width="112">
  <h1>RBU — Rust 批量卸载工具（简体中文版）</h1>
  <p><strong>批量卸载 Windows 软件、清理残留、保持电脑干净。</strong></p>
  <p>
    <a href="https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/latest"><img src="https://img.shields.io/badge/下载-最新发布版-2ea44f?style=for-the-badge&logo=github&logoColor=white" alt="下载最新发布版"></a>
    <a href="https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller#readme"><img src="https://img.shields.io/badge/English-README-0969da?style=for-the-badge" alt="English README"></a>
    <a href="https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller"><img src="https://img.shields.io/badge/上游-5wi5wi%2FRBU-6e5494?style=for-the-badge&logo=github&logoColor=white" alt="上游项目"></a>
  </p>
  <p>Bulk Crap Uninstaller（BCU）的 Rust 重写版，面向 Windows 10/11（x64）。本仓库是其简体中文汉化版。</p>
</div>

---

## 这是什么

RBU 是 [Bulk Crap Uninstaller](https://github.com/Klocman/Bulk-Crap-Uninstaller) 的独立 Rust 重写版。它是自包含的原生程序（无 .NET 运行时、无 WebView2、无后台服务、无遥测），包含 Fluent 风格的 egui 桌面应用（`rbu-gui.exe`）和可脚本化的命令行工具（`rbu.exe`），共用同一引擎。

> [!NOTE]
> RBU 受 BCU 启发，但与 Klocman 及 BCU 项目无隶属或背书关系。

### 与上游的关系

本仓库基于上游 [5wi5wi/RBU-Rust-Bulk-Uninstaller](https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller) v0.7.0 源码汉化，功能与上游保持一致，改动仅限于：

- **GUI 界面文案全部简体中文化**（按钮、菜单、对话框、危险操作提示等）。
- **CLI 帮助与输出中文化**（命令名和参数名保持英文，与上游兼容，脚本不受影响）。
- **中文字体支持**：启动时自动加载系统 CJK 字体（Windows 依次尝试黑体 `simhei.ttf`、微软雅黑 `msyh.ttc`、宋体；Linux 尝试 Noto Sans CJK），中文不会显示为方框。
- **中文安装包与发布**：Inno Setup 安装程序、中文发布说明。
- **从目录卸载**（中文版新增，参考 BCU）：绿色软件没有已安装条目时，点工具栏「从目录卸载」选文件夹，或把文件夹/exe 拖进来，删除该目录（进回收站）并扫描快捷方式、AppData、注册表、启动项残留。

上游更新后，本仓库会跟进汉化；上游的功能问题请先到上游仓库反馈，汉化问题在本仓库提 Issue。

## 功能亮点

- **14 个来源并行发现**：注册表（HKLM/HKCU 32/64 位）、MSI、Microsoft Store/MSIX、Winget、Scoop、Chocolatey、Steam、Epic、GOG、EA App、Ubisoft Connect、孤立/便携应用文件夹，以及可选的 Windows 可选功能与可移除的 Windows 更新。
- **从目录卸载绿色软件**：无已安装条目的便携程序也能删目录+清残留，系统/共享目录会被拒绝。
- **批量与强制卸载**：交互式卸载程序优先于静默式，支持可选的非 MSI 并行执行（MSI 串行），卸载程序损坏时可强制卸载；取消、重试、终止卡死进程都有明确入口。
- **安全的残留与注册表清理**（参考 BCU 增强）：按可信度评分（`VeryGood` 到 `Bad`）扫描安装目录、AppData/LocalLow/VirtualStore、Program Files 残留文件夹、快捷方式、注册表应用键（含 VirtualStore 与按安装路径证明的键）、卸载键、MSI 安装记录、COM 注册、事件日志来源、启动项注册表值、防火墙规则、兼容性标志、Installer Folders 记录、已注册应用、计划任务、服务、WER 错误报告、Prefetch、残留卸载程序文件；名称匹配支持去分隔符变体（如 `AcmeEditor`）。COM/Prefetch/RunOnce 等不确定项默认不勾选；删除注册表前自动导出 `.reg` 备份并在删除前复验指向，文件默认进回收站。测试环境见 `docs/testing.md`，一键运行 `bash scripts/test-all.sh`。
- **启动项管理、磁盘占用树图、检查器侧边栏**、深色/浅色/跟随系统主题。
- **标签与预设**：本地标签（安全、臃肿、谨慎）、可复用的 `.rbul` 预设、只读导入 BCU 的 `.bcul` 列表。
- **默认非提权运行**：只在卸载全用户应用、改 HKLM 或创建还原点时才请求管理员权限。

## 下载

到 [Releases](https://github.com/yuanzhi9527/RBU-Rust-Bulk-Uninstaller-zh-CN/releases/latest) 下载最新版，两种包任选其一：

| 文件 | 说明 |
| --- | --- |
| `rbu-zh-CN-<版本>-x86_64-setup.exe` | **安装版（推荐）**：Inno Setup 安装程序 |
| `rbu-zh-CN-<版本>-x86_64.zip` | **便携版**：解压即用 |
| `SHA256SUMS.txt` | 上述文件的 SHA-256 校验和 |

### 安装版 vs 便携版

- **安装版**：可选安装目录（默认当前用户目录，无需管理员权限，也可选为所有用户安装）；可选开始菜单快捷方式、桌面快捷方式；可选把 `rbu` 命令行加入 PATH。卸载走 Windows「设置 → 应用 → 已安装的应用」里的正常卸载项（程序自带卸载程序），卸载时会询问是否一并删除保存的用户数据。适合长期使用。
- **便携版**：解压后直接运行 `rbu-gui.exe` 或 `rbu.exe`，不写注册表、不建快捷方式。适合放 U 盘、临时使用，或不想在系统里留安装记录的场景。删除时直接删掉解压目录即可。

### 未签名提示（SmartScreen）

安装包与程序均未做代码签名，首次运行 Windows SmartScreen 可能弹出「Windows 已保护你的电脑」：点「更多信息」→「仍要运行」即可。这是未签名开源软件的常见提示。不放心的话，先用 `SHA256SUMS.txt` 核对下载文件的 SHA-256 哈希再运行：

```powershell
Get-FileHash .\rbu-zh-CN-0.7.0-x86_64-setup.exe -Algorithm SHA256
```

## 使用

### 图形界面

运行 `rbu-gui.exe`。用侧边栏搜索、筛选、分组或给应用打标签，跨多次搜索勾选要卸载的软件，点「卸载」（或「静默卸载」/「强制卸载」）。

| 快捷键 | 动作 |
| --- | --- |
| `Ctrl+F` | 聚焦搜索 |
| `F5` | 重新扫描应用 |
| `Ctrl+A` | 选中当前可见行 |
| `Delete` | 打开所选应用的卸载向导 |
| `Esc` | 取消目标窗口 / 关闭当前弹窗 |

### 命令行

运行 `rbu --help` 或 `rbu <命令> --help` 查看全部选项（命令与参数为英文，帮助文本为中文）。

```powershell
# 列出并筛选已安装应用
rbu list --source winget --filter git

# 预览卸载，不做任何改动
rbu uninstall "winget:Git.Git" --dry-run

# 静默卸载 + 创建还原点 + 清理残留
rbu uninstall "winget:Git.Git" --quiet --restore-point --remove-junk good

# 维护工具
rbu scan-junk "winget:Git.Git"
rbu dead-registry --dry-run
rbu startup list
rbu self-clean --dry-run
rbu update --check
```

### 卸载 RBU 本身

- **安装版**：Windows「设置 → 应用 → 已安装的应用」里找到 RBU 卸载；想静默卸载并清除全部用户数据，可运行卸载程序时加 `/VERYSILENT /PURGEDATA`。
- **便携版**：删除解压目录；`rbu self-clean --dry-run` 可预览要清理的缓存，`rbu self-clean --all --yes` 清除全部保存的用户数据。

## 从源码构建

需要 Rust 工具链（版本见 `Cargo.toml` 的 `rust-version`）。在 Windows 上：

```powershell
cargo build --release -p rbu-gui   # 图形界面
cargo build --release -p rbu-cli   # 命令行
```

产物在 `target\release\` 下。打包便携版 zip 与安装包（需先安装 [Inno Setup 6](https://jrsoftware.org/isdl.php)）：

```powershell
./scripts/package.ps1          # 便携版 zip
./scripts/build-installer.ps1  # Inno Setup 安装包
```

GitHub Actions 的 `build-windows.yml` 会在推送 main / v* tag 时自动构建便携版 zip 与安装版 exe；提交信息带 `[release]` 时按 workflow 里的 `RELEASE_TAG` 创建中文 Release。

## 贡献者

- [yuanzhi9527](https://github.com/yuanzhi9527) — 仓库维护者
- Muse（Meta AI）— 简体中文化、安装包与发布流程

## 致谢与许可证

- 上游项目与原作者：[5wi5wi/RBU-Rust-Bulk-Uninstaller](https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller)，本汉化版在其基础上完成，感谢上游的全部工作。
- 灵感来源：[Bulk Crap Uninstaller](https://github.com/Klocman/Bulk-Crap-Uninstaller)（Klocman）。
- 许可证：与上游相同，MIT 或 Apache-2.0 双协议，任选其一（见 [LICENSE-MIT](LICENSE-MIT)、[LICENSE-APACHE](LICENSE-APACHE)）。
- 英文原版说明见上游仓库的 [README](https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller#readme)；本仓库的中文说明同步保存在 [README.zh-CN.md](README.zh-CN.md)。
