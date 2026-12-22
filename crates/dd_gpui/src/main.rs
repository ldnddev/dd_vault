//! Desktop shell. `init`, `open`, and `--reindex` match the terminal app.

mod ai_card;
mod chrome;
mod colors;
mod commands;
mod editor_view;
mod fonts;
mod git_ui;
mod graph;
mod graph_layout;
mod graph_pins;
mod highlight;
mod keys;
mod paste;
mod preview;
mod scroll;
mod settings;
mod shell;
mod watch;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};
use dd_vault_core::{Paths, Registry, Vault, init, link_health, open, reindex};

#[derive(Debug, Parser)]
#[command(
    name = "dd_vault-gui",
    version = env!("CARGO_PKG_VERSION"),
    about = "Keyboard-first vim-flavored markdown knowledge vault"
)]
struct Cli {
    /// Rebuild the SQLite + FTS5 derived index and exit (no window).
    #[arg(long)]
    reindex: bool,

    /// Report unresolved links, ambiguous names, and notes with no incoming link.
    /// Reads the vault and does not create folders.
    #[arg(long, value_name = "VAULT")]
    check: Option<PathBuf>,

    /// Vault path for --reindex (default: last opened vault)
    #[arg(requires = "reindex")]
    path: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a vault. A new folder gets notes/, assets/, and .dd_vault-<name>/.
    /// An existing Markdown folder gets only .dd_vault-<name>/.
    Init {
        /// Directory to create or reuse (default: current directory)
        path: Option<PathBuf>,
    },
    /// Register a vault and open the window.
    /// An existing Markdown folder gets .dd_vault-<name>/ without notes/ or assets/.
    Open { path: PathBuf },
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err:#}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    if cli.reindex || cli.check.is_some() {
        if cli.command.is_some() || (cli.reindex && cli.check.is_some()) {
            anyhow::bail!(
                "--reindex and --check cannot be combined with each other or a subcommand"
            );
        }
    }
    if cli.reindex {
        return cmd_reindex(cli.path);
    }
    if let Some(path) = cli.check {
        return cmd_check(&path);
    }
    match cli.command {
        Some(Command::Init { path }) => cmd_init(path),
        Some(Command::Open { path }) => {
            let vault = open(&path)?;
            register(&vault)?;
            open_window(Some(vault))
        }
        None => open_window(None),
    }
}

fn open_window(initial: Option<Vault>) -> Result<()> {
    let loaded = colors::load_theme();
    if let Some(warning) = &loaded.warning {
        eprintln!("{warning}");
    }
    let paths = Paths::from_env()?;
    let registry = Registry::load(&paths)?;
    shell::run(shell::Boot {
        theme: loaded.theme,
        palette: loaded.palette,
        warning: loaded.warning,
        paths,
        registry,
        initial,
    });
    Ok(())
}

fn cmd_init(path: Option<PathBuf>) -> Result<()> {
    let path = path.unwrap_or_else(|| PathBuf::from("."));
    let vault = init(&path)?;
    register(&vault)?;
    println!(
        "Initialized vault '{}' at {}\nmetadata: {}",
        vault.name,
        vault.root.display(),
        vault.meta_dir.display()
    );
    Ok(())
}

fn cmd_check(path: &PathBuf) -> Result<()> {
    let report = link_health(path)?;
    print!("{}", report.render());
    if report.is_clean() {
        Ok(())
    } else {
        anyhow::bail!(
            "link health: {} unresolved, {} ambiguous, {} orphans",
            report.unresolved.len(),
            report.ambiguous.len(),
            report.orphans.len()
        )
    }
}

fn cmd_reindex(path: Option<PathBuf>) -> Result<()> {
    let path = match path {
        Some(path) => path,
        None => Registry::load(&Paths::from_env()?)?
            .last_path()
            .ok_or(dd_vault_core::Error::NoVaultToReindex)?,
    };
    let vault = open(&path)?;
    let report = reindex(&vault)?;
    println!("vault: {} ({})", vault.name, vault.root.display());
    println!("markdown files: {}", report.markdown_files);
    println!("other files: {}", report.other_files);
    println!("notes indexed: {}", report.notes_indexed);
    Ok(())
}

fn register(vault: &Vault) -> Result<()> {
    let paths = Paths::from_env()?;
    let mut registry = Registry::load(&paths)?;
    registry.register(vault);
    registry.save(&paths)?;
    Ok(())
}
