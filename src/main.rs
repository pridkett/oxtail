use clap::{CommandFactory, FromArgMatches, Parser};
use std::sync::mpsc;
use anyhow::{Result, Context};
use std::path::PathBuf;
use process_handler::Process;
use session::SessionServer;
use sources::Sources;
mod process_handler;
mod ui;
mod settings;
mod commands;
mod docs;
mod log_entry;
mod log_meta;
mod log_storage;
mod widgets;
mod file_watcher;
mod line_reader;
mod mcp;
mod query;
mod session;
mod sources;
mod stdin_reader;

#[derive(Parser, Debug)]
#[command(version, about, args_conflicts_with_subcommands = true)]
struct Args {
    /// Files to monitor
    #[arg(value_parser = clap::value_parser!(PathBuf))]
    files: Vec<PathBuf>,

    /// Treat times that don't name a zone as UTC instead of local time
    #[arg(long)]
    utc: bool,

    /// A name for agents to call this session by
    #[arg(long)]
    name: Option<String>,

    /// Don't let agents reach this session
    #[arg(long)]
    no_mcp: bool,

    /// The command to run followed by its arguments (after --)
    #[arg(last = true)]
    cmd: Vec<String>,

    #[command(subcommand)]
    subcommand: Option<Subcommand>,
}

#[derive(clap::Subcommand, Debug)]
enum Subcommand {
    /// Print the full guide, or the part about a command or topic
    Guide { name: Option<String> },
    /// Give agents access to running sessions, as an MCP server on stdin and stdout
    Mcp,
}

use std::io::{self, IsTerminal, Write};
use std::fs::File;
use chrono::Local;

fn main() -> Result<()> {
    let mut command = Args::command().after_long_help(docs::long_help());
    let args = Args::from_arg_matches(&command.get_matches_mut())?;
    if let Some(Subcommand::Mcp) = args.subcommand {
        return mcp::run();
    }
    if let Some(Subcommand::Guide { name }) = args.subcommand {
        let text = match name {
            Some(name) => docs::help_on(&name).map_err(anyhow::Error::msg)?,
            None => docs::guide(),
        };
        // Stop quietly if the reader goes away, as when piped into head
        let _ = writeln!(io::stdout(), "{}", text.trim_end());
        return Ok(());
    }
    if args.utc {
        log_meta::assume_utc();
    }

    // Only show help if we have no inputs at all (no files, no command, and no stdin)
    if args.files.is_empty() && args.cmd.is_empty() && io::stdin().is_terminal() {
        command.print_help().context("Failed to print help")?;
        println!();
        return Ok(());
    }

    // Check if we can access /dev/tty for keyboard input
    // This is required for the TUI to work with stdin piping
    let has_tty_access = File::open("/dev/tty").is_ok();
    let has_stdin_pipe = !io::stdin().is_terminal();
    let stdin_only = has_stdin_pipe && args.files.is_empty() && args.cmd.is_empty();
    
    // Use non-interactive mode when:
    // 1. We have piped stdin and no other inputs (files or commands)
    // 2. AND we can't access /dev/tty for keyboard input
    let use_non_interactive = stdin_only && !has_tty_access;

    if use_non_interactive {
        // SIMPLE MODE: Process stdin and format output without a TUI
        // This mode works even when stdin is piped
        let mut line_number = 0;
        line_reader::for_each_line(io::stdin().lock(), |content| {
            line_number += 1;
            // Format the output similar to how the TUI would
            let timestamp = Local::now().format("%H:%M:%S%.3f");
            println!("[{timestamp}] [stdin:{line_number}] {content}");
            true
        })?;
        
        return Ok(());
    } else {
        // INTERACTIVE MODE: Full terminal UI with all sources
        let (tx, rx) = mpsc::channel();
        let mut sources = Sources::default();

        // Start file watchers if files are specified
        if !args.files.is_empty() {
            sources.files = file_watcher::source_names(&args.files);
            file_watcher::start_watching(args.files, tx.clone())
                .context("Failed to start file watcher")?;
        }

        // Read stdin if something is piped into it
        if has_stdin_pipe {
            stdin_reader::start_reading_stdin(tx.clone());
            sources.stdin_open = Some(true);
        }

        // Let agents in. This is an extra, so carry on without it if it fails.
        sources.name = args.name;
        if !args.no_mcp {
            sources.session = session::sessions_folder()
                .and_then(|folder| SessionServer::start(&folder, tx.clone()))
                .ok();
        }

        // Spawn the specified process if a command was given
        if !args.cmd.is_empty() {
            sources.process = Some(Process::start(args.cmd, tx)?);
        }

        // Run the neon-styled UI to display output
        ui::run_ui(rx, sources)
            .context("UI error")?;
    }

    Ok(())
}
