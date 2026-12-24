# RBU — Rust 批量卸载工具（简体中文版）

这是 [RBU — Rust Bulk Uninstaller](https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller) 的简体中文版，基于上游源码汉化而来，功能与上游保持一致。

RBU 是 Bulk Crap Uninstaller 的 Rust 重写版，面向 Windows 10/11（x64 与 Arm64）：批量卸载软件、清理残留、保持电脑干净。它是自包含的原生程序（无 .NET 运行时、无 WebView2、无后台服务、无遥测），包含 Fluent 风格的 egui 桌面应用和可脚本化的 CLI，共用同一引擎。

## 中文版改动

- GUI 界面文案全部简体中文化（按钮、菜单、对话框、危险操作提示等）。
- CLI 帮助与输出中文化（命令名和参数名保持英文，与上游兼容）。
- 中文字体支持：启动时自动加载系统字体（Windows 依次尝试微软雅黑 `msyh.ttc`、黑体、宋体；Linux 尝试 Noto Sans CJK），中文不会显示为方框。

## 构建

需要 Rust 工具链（见 `Cargo.toml` 的 `rust-version`）。在 Windows 上：

```powershell
cargo build --release -p rbu-gui   # 图形界面
cargo build --release -p rbu-cli   # 命令行
```

产物在 `target\release\` 下。

## 协议与致谢

本项目与上游相同，采用 MIT 或 Apache-2.0 双协议（见 `LICENSE-MIT`、`LICENSE-APACHE`）。原作者与上游项目：[5wi5wi/RBU-Rust-Bulk-Uninstaller](https://github.com/5wi5wi/RBU-Rust-Bulk-Uninstaller)。英文原版说明见 [README.md](README.md)。
