//! Command-line definitions.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use rbu_core::{AppSource, ConfidenceLevel};

#[derive(Debug, Parser)]
#[command(
    name = "rbu",
    version,
    about = "RBU - Rust 批量卸载工具命令行界面"
)]
pub struct Cli {
    /// 发现应用时验证卸载程序签名。
    ///
    /// 可选：不加此标志时 `certificate_status` 字段保持
    /// `unchecked`，且发现过程跳过 WinVerifyTrust 验证。
    #[arg(long, global = true)]
    pub verify_signatures: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// 列出发现的应用。
    List(ListArgs),
    /// 按 ID 或包含 ID 的文件卸载应用。
    Uninstall(UninstallArgs),
    /// 扫描某个应用的残留。
    #[command(name = "scan-junk")]
    ScanJunk(ScanJunkArgs),
    /// 列出或更改启动项。
    Startup(StartupArgs),
    /// 将应用导出为 JSON 或 CSV。
    Export(ExportArgs),
    /// 列出失效的卸载注册表项，备份后删除。
    #[command(name = "dead-registry")]
    DeadRegistry(DeadRegistryArgs),
    /// 扫描无主的 Program Files 文件夹并删除所选文件夹。
    #[command(name = "program-files")]
    ProgramFiles(ProgramFilesArgs),
    /// 创建 Windows 系统还原点。
    #[command(name = "restore-point")]
    RestorePoint(RestorePointArgs),
    /// 检查 RBU 新版本，或应用更新。
    Update(UpdateArgs),
    /// 删除 RBU 自身的缓存、临时文件或全部已保存用户数据。
    #[command(name = "self-clean")]
    SelfClean(SelfCleanArgs),
}

/// Field `--sort` orders the application list by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    Name,
    Size,
    Date,
    Publisher,
}

#[derive(Debug, Args)]
pub struct ListArgs {
    #[arg(long, value_parser = parse_source, value_name = "来源")]
    pub source: Option<AppSource>,
    /// Show only apps installed on this drive (D, d, D:, or D:\).
    #[arg(long, value_parser = parse_drive, value_name = "LETTER")]
    pub drive: Option<char>,
    #[arg(long, value_name = "QUERY")]
    pub filter: Option<String>,
    /// 包含隐藏的系统组件。
    #[arg(long, alias = "include-system")]
    pub all: bool,
    /// 包含 Windows 可选功能（默认隐藏）。
    #[arg(long)]
    pub include_features: bool,
    /// 包含可卸载的 Windows 更新（默认隐藏）。
    #[arg(long)]
    pub include_updates: bool,
    /// 仅显示卸载命令已不存在的注册表项。
    #[arg(long)]
    pub dead_only: bool,
    /// 仅显示卸载程序签名缺失或无效的应用。
    ///
    /// 需要 `--verify-signatures`，否则状态保持
    /// 未检查，无法如实过滤。
    #[arg(long)]
    pub unsigned_only: bool,
    /// 按名称、大小、日期或发布者排序。
    #[arg(long, value_parser = parse_sort, value_name = "字段")]
    pub sort: Option<SortField>,
    /// 反转 `--sort` 顺序。不带字段使用此选项属于用法错误。
    #[arg(long, requires = "sort")]
    pub desc: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct UninstallArgs {
    #[arg(
        value_name = "APP_ID_OR_LIST_FILE",
        required_unless_present = "preset",
        conflicts_with = "preset"
    )]
    pub targets: Vec<String>,
    /// 从 JSON v1 `.rbul` 预设或只读 `.bcul` 列表解析应用选择。
    #[arg(long, value_name = "PATH", conflicts_with = "targets")]
    pub preset: Option<PathBuf>,
    /// 仅卸载从此来源发现的所选应用。
    #[arg(long, value_parser = parse_source, value_name = "来源")]
    pub source: Option<AppSource>,
    #[arg(long)]
    pub quiet: bool,
    #[arg(
        long,
        value_parser = parse_confidence,
        value_name = "置信度"
    )]
    pub remove_junk: Option<ConfidenceLevel>,
    #[arg(long)]
    pub restore_point: bool,
    /// 终止占用卸载程序的进程，而不是跳过该应用。
    #[arg(long)]
    pub kill_locking: bool,
    /// 可选：将运行中进程锁定的残留登记为
    /// 下次重启时删除。需要以管理员身份运行并加 --remove-junk。
    #[arg(
        long,
        visible_alias = "schedule-reboot-delete",
        requires = "remove_junk"
    )]
    pub delete_on_reboot: bool,
    #[arg(long)]
    pub dry_run: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ScanJunkArgs {
    #[arg(value_name = "APP_ID")]
    pub app_id: String,
    #[arg(
        long,
        default_value = "good",
        value_parser = parse_confidence,
        value_name = "置信度"
    )]
    pub min_confidence: ConfidenceLevel,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct StartupArgs {
    #[command(subcommand)]
    pub command: StartupCommand,
}

#[derive(Debug, Subcommand)]
pub enum StartupCommand {
    /// 列出启动项。
    List(StartupListArgs),
    /// 禁用启动项。
    Disable(StartupMutateArgs),
    /// 启用启动项。
    Enable(StartupMutateArgs),
    /// 删除启动项。
    Delete(StartupMutateArgs),
}

#[derive(Debug, Args)]
pub struct StartupListArgs {
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct StartupMutateArgs {
    #[arg(required = true, value_name = "ENTRY_ID")]
    pub ids: Vec<String>,
    #[arg(long)]
    pub dry_run: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    #[arg(value_name = "PATH")]
    pub path: PathBuf,
}

#[derive(Debug, Args)]
pub struct DeadRegistryArgs {
    /// 报告将要删除的内容，不写备份也不删除注册表项。
    #[arg(long)]
    pub dry_run: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ProgramFilesArgs {
    /// 删除所选文件夹，而不只是列出。
    #[arg(long)]
    pub remove: bool,
    /// 配合 `--remove`，删除所有报告的文件夹而非默认选择。
    #[arg(long)]
    pub all: bool,
    /// 删除一个指定文件夹。可重复使用；每个文件夹都会重新验证。
    #[arg(long, value_name = "目录")]
    pub path: Vec<PathBuf>,
    /// 报告和删除的最低置信度。
    #[arg(
        long,
        default_value = "good",
        value_parser = parse_confidence,
        value_name = "置信度"
    )]
    pub min_confidence: ConfidenceLevel,
    /// 永久删除，而不是将文件夹移到回收站。
    #[arg(long)]
    pub permanent: bool,
    #[arg(long)]
    pub dry_run: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct SelfCleanArgs {
    /// 预览将要删除的内容，不实际删除。
    #[arg(long)]
    pub dry_run: bool,
    /// 仅删除运行时缓存和过期的更新临时文件；保留已保存的用户数据。
    #[arg(long, conflicts_with = "全部")]
    pub cache_only: bool,
    /// 删除全部 RBU 用户数据、日志/历史、注册表备份、缓存和临时文件。
    #[arg(long, conflicts_with = "cache_only")]
    pub all: bool,
    /// 确认 --all 请求的完全清除。
    #[arg(long)]
    pub yes: bool,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct RestorePointArgs {
    #[command(subcommand)]
    pub command: RestorePointCommand,
}

#[derive(Debug, Subcommand)]
pub enum RestorePointCommand {
    /// 创建系统还原点。需要以管理员身份运行终端。
    Create(CreateRestorePointArgs),
}

#[derive(Debug, Args)]
pub struct CreateRestorePointArgs {
    /// 随还原点保存的说明。
    #[arg(long, value_name = "文本")]
    pub description: Option<String>,
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// 检查新版本但不应用（默认）。
    #[arg(long, conflicts_with = "apply")]
    pub check: bool,
    /// 下载、验证校验和并开始更新。
    #[arg(long)]
    pub apply: bool,
    /// 显示更新将执行的操作，不下载也不应用。
    #[arg(long, conflicts_with = "apply")]
    pub dry_run: bool,
    #[arg(long)]
    pub json: bool,
}

fn parse_source(value: &str) -> Result<AppSource, String> {
    match value.to_ascii_lowercase().as_str() {
        "registry" => Ok(AppSource::Registry),
        "msi" => Ok(AppSource::Msi),
        "appx" => Ok(AppSource::AppX),
        "winget" => Ok(AppSource::Winget),
        "scoop" => Ok(AppSource::Scoop),
        "chocolatey" => Ok(AppSource::Chocolatey),
        "steam" => Ok(AppSource::Steam),
        "epic" | "epic-games" => Ok(AppSource::Epic),
        "gog" | "gog-galaxy" => Ok(AppSource::Gog),
        "ea" | "ea-app" | "origin" => Ok(AppSource::Ea),
        "ubisoft" | "ubisoft-connect" | "uplay" => Ok(AppSource::Ubisoft),
        "orphaned" | "orphan" => Ok(AppSource::Orphaned),
        "windows-feature" | "windowsfeature" | "feature" => Ok(AppSource::WindowsFeature),
        "windows-update" | "windowsupdate" | "update" => Ok(AppSource::WindowsUpdate),
        _ => Err(format!(
            "未知来源 '{value}'；应为 registry、msi、appx、winget、scoop、chocolatey、steam、epic、gog、ea、ubisoft、orphaned、windows-feature 或 windows-update"
        )),
    }
}

fn parse_drive(value: &str) -> Result<char, String> {
    let trimmed = value.trim();
    let trimmed = trimmed.strip_suffix('\\').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('/').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix(':').unwrap_or(trimmed);
    let mut chars = trimmed.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) if ch.is_ascii_alphabetic() => Ok(ch.to_ascii_uppercase()),
        _ => Err(format!(
            "驱动器 '{value}' 无效；应为单个 ASCII 字母，例如 D 或 D:\\\\"
        )),
    }
}

fn parse_confidence(value: &str) -> Result<ConfidenceLevel, String> {
    match value
        .to_ascii_lowercase()
        .replace([' ', '-', '_'], "")
        .as_str()
    {
        "bad" => Ok(ConfidenceLevel::Bad),
        "questionable" => Ok(ConfidenceLevel::Questionable),
        "good" => Ok(ConfidenceLevel::Good),
        "verygood" => Ok(ConfidenceLevel::VeryGood),
        _ => Err(format!(
            "未知置信度 '{value}'；应为 bad、questionable、good 或 very-good"
        )),
    }
}

fn parse_sort(value: &str) -> Result<SortField, String> {
    match value.to_ascii_lowercase().as_str() {
        "name" => Ok(SortField::Name),
        "size" => Ok(SortField::Size),
        "date" => Ok(SortField::Date),
        "publisher" => Ok(SortField::Publisher),
        _ => Err(format!(
            "未知排序字段 '{value}'；应为 name、size、date 或 publisher"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn parses_phase_four_commands() {
        let cli = Cli::try_parse_from([
            "rbu",
            "uninstall",
            "app-1",
            "--remove-junk",
            "questionable",
            "--dry-run",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Command::Uninstall(args) => {
                assert_eq!(args.targets, ["app-1"]);
                assert_eq!(args.remove_junk, Some(ConfidenceLevel::Questionable));
                assert!(args.dry_run);
                assert!(args.json);
            }
            _ => panic!("wrong command"),
        }

        let cli = Cli::try_parse_from(["rbu", "startup", "delete", "id-1", "id-2"]).unwrap();
        assert!(matches!(cli.command, Command::Startup(_)));
    }

    #[test]
    fn rejects_unknown_source() {
        assert!(Cli::try_parse_from(["rbu", "list", "--source", "nope"]).is_err());
    }

    #[test]
    fn signature_verification_is_opt_in_and_global() {
        let default = Cli::try_parse_from(["rbu", "list"]).unwrap();
        assert!(!default.verify_signatures);

        let opted_in = Cli::try_parse_from(["rbu", "list", "--verify-signatures"]).unwrap();
        assert!(opted_in.verify_signatures);

        // Global flags may also precede the subcommand.
        let before =
            Cli::try_parse_from(["rbu", "--verify-signatures", "startup", "list"]).unwrap();
        assert!(before.verify_signatures);
    }

    #[test]
    fn parses_list_filters_and_sorting() {
        let cli = Cli::try_parse_from([
            "rbu",
            "list",
            "--dead-only",
            "--unsigned-only",
            "--sort",
            "size",
            "--desc",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Command::List(args) => {
                assert!(args.dead_only);
                assert!(args.unsigned_only);
                assert_eq!(args.sort, Some(SortField::Size));
                assert!(args.desc);
                assert!(args.json);
            }
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn sort_accepts_every_documented_field() {
        for (raw, expected) in [
            ("name", SortField::Name),
            ("SIZE", SortField::Size),
            ("date", SortField::Date),
            ("Publisher", SortField::Publisher),
        ] {
            let cli = Cli::try_parse_from(["rbu", "list", "--sort", raw]).unwrap();
            match cli.command {
                Command::List(args) => assert_eq!(args.sort, Some(expected)),
                _ => panic!("wrong command"),
            }
        }
    }

    #[test]
    fn drive_filter_accepts_letter_colon_and_root_forms() {
        for raw in ["D", "d", "D:", "D:\\", "d:/"] {
            let cli = Cli::try_parse_from(["rbu", "list", "--drive", raw]).unwrap();
            match cli.command {
                Command::List(args) => assert_eq!(args.drive, Some('D'), "{raw}"),
                _ => panic!("wrong command"),
            }
        }
        for raw in ["", "DD", "1", "D:extra"] {
            assert!(
                Cli::try_parse_from(["rbu", "list", "--drive", raw]).is_err(),
                "{raw}"
            );
        }
    }

    #[test]
    fn desc_without_sort_is_rejected() {
        assert!(Cli::try_parse_from(["rbu", "list", "--desc"]).is_err());
    }

    #[test]
    fn unknown_sort_field_is_rejected() {
        assert!(Cli::try_parse_from(["rbu", "list", "--sort", "colour"]).is_err());
    }

    #[test]
    fn parses_uninstall_kill_locking() {
        let cli = Cli::try_parse_from(["rbu", "uninstall", "app-1", "--kill-locking"]).unwrap();
        match cli.command {
            Command::Uninstall(args) => assert!(args.kill_locking),
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn uninstall_delete_on_reboot_is_opt_in_and_requires_leftover_cleanup() {
        let default =
            Cli::try_parse_from(["rbu", "uninstall", "app-1", "--remove-junk", "good"]).unwrap();
        match default.command {
            Command::Uninstall(args) => assert!(!args.delete_on_reboot),
            _ => panic!("wrong command"),
        }

        let opted_in = Cli::try_parse_from([
            "rbu",
            "uninstall",
            "app-1",
            "--remove-junk",
            "good",
            "--delete-on-reboot",
        ])
        .unwrap();
        match opted_in.command {
            Command::Uninstall(args) => assert!(args.delete_on_reboot),
            _ => panic!("wrong command"),
        }

        assert!(Cli::try_parse_from(["rbu", "uninstall", "app-1", "--delete-on-reboot"]).is_err());
    }

    #[test]
    fn parses_self_clean_modes() {
        let dry = Cli::try_parse_from(["rbu", "self-clean", "--dry-run"]).unwrap();
        match dry.command {
            Command::SelfClean(args) => {
                assert!(args.dry_run);
                assert!(!args.cache_only);
                assert!(!args.all);
                assert!(!args.yes);
            }
            _ => panic!("wrong command"),
        }

        let all = Cli::try_parse_from(["rbu", "self-clean", "--all", "--yes"]).unwrap();
        match all.command {
            Command::SelfClean(args) => {
                assert!(args.all);
                assert!(args.yes);
                assert!(!args.cache_only);
            }
            _ => panic!("wrong command"),
        }

        assert!(Cli::try_parse_from(["rbu", "self-clean", "--cache-only", "--all"]).is_err());
    }

    #[test]
    fn parses_uninstall_preset_with_dry_run_and_json() {
        let cli = Cli::try_parse_from([
            "rbu",
            "uninstall",
            "--preset",
            r"C:\presets\dev.rbul",
            "--dry-run",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Command::Uninstall(args) => {
                assert!(args.targets.is_empty());
                assert_eq!(args.preset, Some(PathBuf::from(r"C:\presets\dev.rbul")));
                assert!(args.dry_run);
                assert!(args.json);
                assert!(!args.quiet);
            }
            _ => panic!("wrong command"),
        }
        assert!(Cli::try_parse_from(["rbu", "uninstall"]).is_err());
        assert!(
            Cli::try_parse_from(["rbu", "uninstall", "app-1", "--preset", "dev.rbul"]).is_err()
        );
    }

    #[test]
    fn parses_uninstall_read_only_bcul_list_path() {
        let cli = Cli::try_parse_from([
            "rbu",
            "uninstall",
            "--preset",
            r"C:\lists\devices.bcul",
            "--dry-run",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Command::Uninstall(args) => {
                assert!(args.targets.is_empty());
                assert_eq!(args.preset, Some(PathBuf::from(r"C:\lists\devices.bcul")));
                assert!(args.dry_run);
                assert!(args.json);
            }
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn parses_dead_registry_flags() {
        let cli = Cli::try_parse_from(["rbu", "dead-registry", "--dry-run", "--json"]).unwrap();
        match cli.command {
            Command::DeadRegistry(args) => {
                assert!(args.dry_run);
                assert!(args.json);
            }
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn parses_program_files_selection() {
        let cli = Cli::try_parse_from([
            "rbu",
            "program-files",
            "--remove",
            "--all",
            "--path",
            r"C:\Program Files\Old",
            "--min-confidence",
            "very-good",
            "--permanent",
            "--dry-run",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Command::ProgramFiles(args) => {
                assert!(args.remove);
                assert!(args.all);
                assert_eq!(args.path, [PathBuf::from(r"C:\Program Files\Old")]);
                assert_eq!(args.min_confidence, ConfidenceLevel::VeryGood);
                assert!(args.permanent);
                assert!(args.dry_run);
                assert!(args.json);
            }
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn program_files_defaults_to_recycle_bin_and_good_confidence() {
        let cli = Cli::try_parse_from(["rbu", "program-files"]).unwrap();
        match cli.command {
            Command::ProgramFiles(args) => {
                assert!(!args.remove);
                assert!(!args.all);
                assert!(args.path.is_empty());
                assert_eq!(args.min_confidence, ConfidenceLevel::Good);
                assert!(!args.permanent);
            }
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn parses_restore_point_create_with_and_without_a_description() {
        let cli = Cli::try_parse_from(["rbu", "restore-point", "create"]).unwrap();
        match cli.command {
            Command::RestorePoint(args) => match args.command {
                RestorePointCommand::Create(args) => {
                    assert_eq!(args.description, None);
                    assert!(!args.json);
                }
            },
            _ => panic!("wrong command"),
        }

        let cli = Cli::try_parse_from([
            "rbu",
            "restore-point",
            "create",
            "--description",
            "before cleanup",
            "--json",
        ])
        .unwrap();
        match cli.command {
            Command::RestorePoint(args) => match args.command {
                RestorePointCommand::Create(args) => {
                    assert_eq!(args.description.as_deref(), Some("before cleanup"));
                    assert!(args.json);
                }
            },
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn parses_update_check_apply_and_dry_run() {
        for args in [
            vec!["rbu", "update"],
            vec!["rbu", "update", "--check"],
            vec!["rbu", "update", "--dry-run"],
        ] {
            let cli = Cli::try_parse_from(args.clone()).unwrap();
            match cli.command {
                Command::Update(update) => assert!(!update.apply, "{args:?}"),
                _ => panic!("wrong command for {args:?}"),
            }
        }

        let cli = Cli::try_parse_from(["rbu", "update", "--apply"]).unwrap();
        match cli.command {
            Command::Update(update) => assert!(update.apply),
            _ => panic!("wrong command"),
        }
    }

    #[test]
    fn update_apply_conflicts_with_check_and_dry_run() {
        assert!(Cli::try_parse_from(["rbu", "update", "--apply", "--check"]).is_err());
        assert!(Cli::try_parse_from(["rbu", "update", "--apply", "--dry-run"]).is_err());
    }

    #[test]
    fn parses_launcher_game_sources() {
        for (value, expected) in [
            ("epic", AppSource::Epic),
            ("gog", AppSource::Gog),
            ("ea", AppSource::Ea),
            ("ubisoft", AppSource::Ubisoft),
        ] {
            assert_eq!(parse_source(value).unwrap(), expected, "{value}");
            assert_eq!(
                parse_source(&value.to_ascii_uppercase()).unwrap(),
                expected,
                "{value} is case-insensitive"
            );
        }
        assert!(parse_source("not-a-source").is_err());
    }

    #[test]
    fn parses_windows_component_sources_and_visibility_flags() {
        for (value, expected) in [
            ("windows-feature", AppSource::WindowsFeature),
            ("windowsfeature", AppSource::WindowsFeature),
            ("windows-update", AppSource::WindowsUpdate),
            ("WINDOWS-UPDATE", AppSource::WindowsUpdate),
        ] {
            assert_eq!(parse_source(value).unwrap(), expected, "{value}");
        }
        let cli = Cli::try_parse_from([
            "rbu",
            "list",
            "--source",
            "windows-update",
            "--include-features",
            "--include-updates",
        ])
        .unwrap();
        match cli.command {
            Command::List(args) => {
                assert_eq!(args.source, Some(AppSource::WindowsUpdate));
                assert!(args.include_features);
                assert!(args.include_updates);
            }
            _ => panic!("wrong command"),
        }
        let cli = Cli::try_parse_from([
            "rbu",
            "uninstall",
            "--source",
            "windows-feature",
            "winfeature:NetFx3",
        ])
        .unwrap();
        match cli.command {
            Command::Uninstall(args) => {
                assert_eq!(args.source, Some(AppSource::WindowsFeature));
            }
            _ => panic!("wrong command"),
        }
    }
}
