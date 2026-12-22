//! `cc-use` — 终端启动入口。
//!
//! 定位只有一个：在你所在的终端里把 Claude Code / Grok Build 跑起来 ——
//! 每次从兼容线路列表里挑一条，GUI 配置的项目默认线路会预选中。
//! 启动之后终端归 TUI 所有，管理（热切换、实例、统计）都在 GUI 里，
//! CLI 不做第二套。

pub mod cmds;
pub mod format;

use clap::{Args, Parser, Subcommand};
use cmds::Ctx;

#[derive(Parser)]
#[command(
    name = "cc-use",
    version,
    about = "在当前终端启动 Claude Code / Grok Build",
    disable_help_subcommand = true
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Debug, Default, Clone, PartialEq, Eq)]
struct LaunchArgs {
    /// 非交互启动：指定配置方案名称或 ID（无方案时可匹配密钥 ID 或别名）
    #[arg(
        short = 'p',
        long = "profile",
        value_name = "PROFILE",
        conflicts_with = "default"
    )]
    profile: Option<String>,

    /// 非交互启动：直接使用默认方案
    #[arg(long = "default", conflicts_with = "profile")]
    default: bool,

    /// 透传给目标客户端（claude / grok）的额外参数，放在 `--` 之后
    #[arg(last = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

impl LaunchArgs {
    fn to_launch_options(&self) -> cmds::LaunchOptions {
        cmds::LaunchOptions {
            profile: self.profile.clone(),
            use_default: self.default,
            extra_args: self.args.clone(),
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// 选择一条线路，在当前终端启动 Claude Code
    Claude(LaunchArgs),

    /// 选择一条线路，在当前终端启动 Grok Build
    Grok(LaunchArgs),

    /// 供 Claude Code statusLine 调用，从 stdin 读取 JSON 并输出彩色 HUD；受管理实例的测速独占第三行
    #[command(hide = true)]
    Statusline,

    /// 一键配置 Claude Code 状态栏（写入 ~/.claude/settings.json）
    #[command(hide = true)]
    SetupStatusline {
        /// 覆盖已有的第三方 statusLine（原文件会先备份）
        #[arg(long)]
        force: bool,
        /// 移除 cc-use 的 statusLine 配置
        #[arg(long)]
        restore: bool,
    },

    /// 在 /usr/local/bin/cc-use 安装命令
    #[command(hide = true)]
    Install,
}

/// Parse argv, run the command, and exit with the right code.
pub fn run() -> ! {
    let cli = Cli::parse();

    let result = match &cli.command {
        Command::Statusline => cmds::statusline(),
        Command::Install => cmds::install(),
        Command::SetupStatusline { force, restore } => {
            if *restore {
                cmds::restore_statusline()
            } else {
                cmds::setup_statusline(*force)
            }
        }
        Command::Claude(args) => Ctx::open()
            .and_then(|ctx| cmds::launch_with_options(&ctx, "claude_code", &args.to_launch_options())),
        Command::Grok(args) => Ctx::open()
            .and_then(|ctx| cmds::launch_with_options(&ctx, "grok", &args.to_launch_options())),
    };

    match result {
        Ok(()) => std::process::exit(0),
        Err(error) => {
            eprintln!("{}", error.message());
            std::process::exit(error.code());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_interactive_launch_commands() {
        let cli = Cli::try_parse_from(["cc-use", "claude"]).unwrap();
        match cli.command {
            Command::Claude(args) => assert_eq!(args, LaunchArgs::default()),
            _ => panic!("expected claude subcommand"),
        }
    }

    #[test]
    fn parses_profile_and_passthrough_args_without_flag_collision() {
        let cli = Cli::try_parse_from([
            "cc-use",
            "claude",
            "-p",
            "prof-1",
            "--",
            "-p",
            "hello world",
            "--output-format",
            "json",
        ])
        .unwrap();
        match cli.command {
            Command::Claude(args) => {
                assert_eq!(args.profile.as_deref(), Some("prof-1"));
                assert!(!args.default);
                assert_eq!(args.args, vec!["-p", "hello world", "--output-format", "json"]);
            }
            _ => panic!("expected claude subcommand"),
        }
    }

    #[test]
    fn parses_default_flag_and_grok_passthrough_args() {
        let claude =
            Cli::try_parse_from(["cc-use", "claude", "--default", "--", "--resume"]).unwrap();
        match claude.command {
            Command::Claude(args) => {
                assert!(args.default);
                assert_eq!(args.profile, None);
                assert_eq!(args.args, vec!["--resume"]);
            }
            _ => panic!("expected claude subcommand"),
        }

        let grok =
            Cli::try_parse_from(["cc-use", "grok", "--profile", "Grok 主力", "--", "ask something"])
                .unwrap();
        match grok.command {
            Command::Grok(args) => {
                assert_eq!(args.profile.as_deref(), Some("Grok 主力"));
                assert!(!args.default);
                assert_eq!(args.args, vec!["ask something"]);
            }
            _ => panic!("expected grok subcommand"),
        }
    }

    #[test]
    fn rejects_conflicting_profile_and_default_flags() {
        let err = Cli::try_parse_from(["cc-use", "claude", "-p", "main", "--default"]);
        assert!(err.is_err());
    }
}
