mod client;
mod model;
mod sync;
mod transport;
mod web;
mod worker;
use crate::model::*;
use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::{env, fs::File, io::Write, path::PathBuf};

#[derive(Parser)]
#[command(
    version,
    about,
    after_help = "See https://github.com/aarbbs/BuildCourier for setup, tasks and trust requirements."
)]
struct Cli {
    /// Profile directory. Defaults to %USERPROFILE%\.buildcourier
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    /// Project working tree
    #[arg(long, global = true, default_value = ".")]
    project: PathBuf,
    /// TOML file (defaults to buildcourier.toml in project)
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Use an isolated local worker without SSH
    #[arg(long, global = true)]
    local: bool,
    /// Return the final run as JSON instead of streaming output
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Write a Cargo project template without overwriting files
    Init,
    /// Deploy the matching executable over a pre-trusted SSH connection
    Connect {
        /// SSH alias, host or user@host
        host: String,
        #[arg(long)]
        ssh_config: Option<PathBuf>,
        /// Default is in the SSH user's profile. For a custom path provision a private folder first.
        #[arg(long, default_value = "BuildCourier")]
        remote_root: String,
    },
    /// Show exactly which files will be sent
    Plan,
    /// Execute a named task and verify returned artifacts
    Run {
        task: String,
        #[arg(long)]
        no_fetch: bool,
    },
    /// Show recent runs for this client
    Status,
    /// Serve a read-only dashboard on this computer
    Web {
        #[arg(long, default_value_t = 8731)]
        port: u16,
        #[arg(long)]
        remote: bool,
    },
    #[command(hide = true)]
    Worker,
    #[command(hide = true)]
    Probe,
    #[command(hide = true)]
    Watch,
}
fn main() -> Result<()> {
    let cli = Cli::parse();
    let home = std::path::absolute(
        cli.home
            .or_else(|| env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".buildcourier")))
            .context("Set --home")?,
    )?;
    match cli.command {
        Action::Probe => println!("{PROTOCOL} {}", hash(&env::current_exe()?)?),
        Action::Worker => return worker::serve(&home),
        Action::Watch => return worker::watch(&home),
        Action::Connect {
            host,
            ssh_config,
            remote_root,
        } => return transport::connect(&home, host, ssh_config, remote_root),
        Action::Init => {
            let path = cli.project.join("buildcourier.toml");
            let root = cli.project.canonicalize()?;
            let name = root
                .file_name()
                .and_then(|p| p.to_str())
                .context("Set a project name manually")?;
            validate_id(name).context(
                "For other directory names copy the sample TOML and set a unique ASCII name",
            )?;
            let template = include_str!("../examples/cargo.toml").replacen("my-app", name, 1);
            File::create_new(&path)?.write_all(template.as_bytes())?;
            println!(
                "Created {}. Review name, inputs and tasks before running.",
                path.display()
            );
        }
        Action::Status => {
            let runs = worker::recent(&home)?;
            if cli.json {
                println!("{}", serde_json::to_string(&runs)?);
            } else {
                for r in runs {
                    println!(
                        "{}  {} / {}  {}  {} ms  {}",
                        r.id, r.project, r.task, r.state, r.elapsed, r.host
                    );
                }
            }
        }
        Action::Web { port, remote } => return web::serve(home, port, remote),
        Action::Run { task, no_fetch } => {
            let p = client::project(&cli.project, cli.config.as_deref())?;
            return client::build(&home, cli.local, &cli.project, p, task, !no_fetch, cli.json);
        }
        Action::Plan => {
            let p = client::project(&cli.project, cli.config.as_deref())?;
            let files = sync::collect(&cli.project, &p.include, Some(&p))?;
            if cli.json {
                println!("{}", serde_json::to_string(&files)?);
            } else {
                for e in files {
                    println!("{}  {}  {}", e.sha256, e.size, e.path);
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests;
