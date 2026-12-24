//! `rbu self-clean`: remove RBU's own footprint for portable and Scoop users.

use rbu_core::{CleanupMode, CleanupRoots, SelfCleanReport};

use crate::cli::SelfCleanArgs;
use crate::context::Context;
use crate::exit::{CommandError, ExitStatus};
use crate::output;

pub fn run(args: SelfCleanArgs, _context: &Context) -> Result<ExitStatus, CommandError> {
    let mode = validate(&args)?;
    let Some(roots) = CleanupRoots::detect() else {
        return Err(CommandError::fatal(
            "无法解析 %APPDATA%、%LOCALAPPDATA% 或 %TEMP%，无法自清理",
            args.json,
        ));
    };
    let report = roots.cleanup(mode, args.dry_run);
    render(&report, args.json)?;
    Ok(if report.has_failures() {
        ExitStatus::Partial
    } else {
        ExitStatus::Success
    })
}

fn validate(args: &SelfCleanArgs) -> Result<CleanupMode, CommandError> {
    if args.all && args.cache_only {
        return Err(CommandError::usage(
            "--all 与 --cache-only 不能同时使用",
        ));
    }
    if args.all && !args.yes && !args.dry_run {
        return Err(CommandError::usage(
            "--all 会删除 RBU 用户数据；请传入 --yes 或用 --dry-run 预览",
        ));
    }
    if args.all {
        Ok(CleanupMode::All)
    } else {
        Ok(CleanupMode::CacheOnly)
    }
}

fn render(report: &SelfCleanReport, json: bool) -> Result<(), CommandError> {
    if json {
        return output::print_json(report, true);
    }

    let mut text = format!("模式：{}", report.mode.label());
    if report.dry_run {
        text.push_str("（试运行）");
    }
    text.push('\n');
    for entry in &report.entries {
        if let Some(error) = &entry.error {
            text.push_str(&format!(
                "失败\\t{}\\t{}\\t{error}\\n",
                category_label(entry.category),
                entry.path.display()
            ));
        } else if entry.existed {
            let verb = if report.dry_run {
                "将移除"
            } else if entry.removed {
                "removed"
            } else {
                "kept"
            };
            text.push_str(&format!(
                "{verb}\t{}\t{}\n",
                category_label(entry.category),
                entry.path.display()
            ));
        }
    }
    let existing = report.entries.iter().filter(|entry| entry.existed).count();
    if report.dry_run {
        text.push_str(&format!(
            "\\n将删除 {existing} 个路径；未删除任何内容\\n"
        ));
    } else {
        text.push_str(&format!(
            "\\n已删除 {} 个，失败 {} 个\\n",
            report.removed, report.failed
        ));
    }
    output::print_text(&text)
}

fn category_label(category: rbu_core::FootprintCategory) -> &'static str {
    match category {
        rbu_core::FootprintCategory::RuntimeCache => "cache",
        rbu_core::FootprintCategory::TempUpdater => "temp",
        rbu_core::FootprintCategory::UserData => "user-data",
    }
}

#[cfg(test)]
mod tests {
    use super::validate;
    use crate::cli::SelfCleanArgs;
    use rbu_core::CleanupMode;

    fn args(cache_only: bool, all: bool, dry_run: bool, yes: bool) -> SelfCleanArgs {
        SelfCleanArgs {
            dry_run,
            cache_only,
            all,
            yes,
            json: false,
        }
    }

    #[test]
    fn all_requires_yes_unless_dry_run() {
        assert!(validate(&args(false, true, false, false)).is_err());
        assert!(validate(&args(false, true, false, true)).is_ok());
        assert!(validate(&args(false, true, true, false)).is_ok());
    }

    #[test]
    fn default_and_cache_only_select_cache_cleanup() {
        assert_eq!(
            validate(&args(false, false, false, false)).unwrap(),
            CleanupMode::CacheOnly
        );
        assert_eq!(
            validate(&args(true, false, false, false)).unwrap(),
            CleanupMode::CacheOnly
        );
        assert_eq!(
            validate(&args(false, true, false, true)).unwrap(),
            CleanupMode::All
        );
        assert!(validate(&args(true, true, true, true)).is_err());
    }
}
