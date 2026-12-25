#!/usr/bin/env bash
# 一键测试：核心逻辑（Linux 可跑部分）+ Windows 目标编译检查 + 静态检查。
# Windows 专属代码（rbu-win32、GUI 运行）无法在 Linux 执行，靠假实现单测
# 与 windows-gnu 目标的 check（含测试代码）覆盖，边界见 docs/testing.md。
set -u
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
fail=0
run() { echo "== $*"; "$@" || fail=1; }

# 残留搜索 / 从目录卸载 / 强制卸载 / 安全评分
run cargo test -p rbu-core --lib -- junk::registry junk::model junk::paths::tests::compact_and_locallow \
  junk::paths::tests::wer_and_prefetch directory force:: safety::registry
# 残留扫描+清理集成（假注册表/临时目录）
run cargo test -p rbu-core --test junk
# 应用内更新版本解析与资产匹配（3 个用例假设 Windows 路径语义，Linux 跳过）
run cargo test -p rbu-core --lib -- update:: \
  --skip machine_roots_need_elevation \
  --skip scope_comparison_ignores_case_and_rejects_siblings \
  --skip builds_system32_wusa_commands
# CLI 输出与转义：Linux 上因 windows-future 无法编译，靠下方 windows-gnu
# check（含测试代码）+ 静态转义扫描覆盖，Windows 上 cargo test -p rbu-cli 全跑
# Windows 目标编译（含 GUI/CLI 测试代码；需要 mingw 或 zig cc 包装器）
if [ -n "${CC_x86_64_pc_windows_gnu:-}" ] || command -v x86_64-w64-mingw32-gcc >/dev/null; then
  run cargo check -p rbu-gui -p rbu-cli --tests --target x86_64-pc-windows-gnu
else
  echo "== skip windows-gnu check (no mingw/zig cc; set CC_x86_64_pc_windows_gnu)"
fi
# 安装包脚本静态检查：postinstall 启动必须 shellexec（兼容管理员标志 740）
grep -q "postinstall skipifsilent shellexec" installer/rbu.iss || { echo "iss shellexec flag missing"; fail=1; }
# 双重转义回归：源码里不应出现字面 \\t \\n 输出
if grep -rnF -e '\\t' -e '\\n' crates/rbu-cli/src crates/rbu-gui/src/ui >/dev/null; then
  echo "possible double-escaped output found"; fail=1
fi
exit $fail
