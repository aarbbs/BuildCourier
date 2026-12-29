use crate::model::*;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Serialize, Deserialize)]
struct Host {
    alias: String,
    config: Option<PathBuf>,
    root: String,
    digest: String,
}
fn openssh(name: &str) -> Command {
    #[cfg(windows)]
    if let Some(root) = env::var_os("SystemRoot") {
        let exe = PathBuf::from(root)
            .join("System32/OpenSSH")
            .join(format!("{name}.exe"));
        if exe.exists() {
            return Command::new(exe);
        }
    }
    Command::new(name)
}
impl Host {
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.alias.is_empty()
                && !self.alias.starts_with('-')
                && self
                    .alias
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.@".contains(&c)),
            "Use an SSH alias or user@hostname"
        );
        if self.root != "BuildCourier" {
            let s = self.root.as_bytes();
            ensure!(
                s.len() > 3 && s[0].is_ascii_alphabetic() && s[1..3] == *b":/",
                "Expected a path like F:/BuildCourier"
            );
            for component in self.root[3..].split('/') {
                validate_id(component)?;
            }
        }
        ensure!(
            self.digest.len() == 64 && self.digest.bytes().all(|c| c.is_ascii_hexdigit()),
            "Invalid worker digest"
        );
        Ok(())
    }
    fn command(&self, program: &str) -> Result<Command> {
        self.validate()?;
        let mut cmd = openssh(program);
        cmd.args([
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ConnectTimeout=10",
            "-o",
            "ServerAliveInterval=10",
            "-o",
            "ServerAliveCountMax=3",
        ]);
        if let Some(cfg) = &self.config {
            cmd.arg("-F").arg(cfg);
        }
        Ok(cmd)
    }
    fn binary(&self) -> String {
        format!("{}/bc-{}.exe", self.root, &self.digest[..20])
    }
    fn ssh(&self, mode: &str) -> Result<Command> {
        let mut cmd = self.command("ssh")?;
        cmd.args([
            "-T",
            &self.alias,
            &format!(
                "{} --home {} {mode}",
                self.binary().replace('/', "\\"),
                self.root
            ),
        ]);
        Ok(cmd)
    }
}
pub fn connect(home: &Path, alias: String, config: Option<PathBuf>, root: String) -> Result<()> {
    let exe = env::current_exe()?;
    let host = Host {
        alias,
        config: config.map(std::path::absolute).transpose()?,
        root,
        digest: hash(&exe)?,
    };
    let mut cmd = host.command("sftp")?;
    let name = exe
        .file_name()
        .and_then(|s| s.to_str())
        .context("Missing executable")?;
    ensure!(
        name.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._- ".contains(&c)),
        "Rename executable to buildcourier.exe"
    );
    let mut child = cmd
        .current_dir(exe.parent().unwrap())
        .args(["-q", "-b", "-", &host.alias])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("Install the Windows OpenSSH client")?;
    let mut input = child.stdin.take().unwrap();
    if host.root == "BuildCourier" {
        writeln!(input, "-mkdir BuildCourier")?;
    }
    let tmp = format!("{}/upload-{}.tmp", host.root, id()?);
    // Never overwrite an executable that a running job may still be using.
    writeln!(
        input,
        "put \"{name}\" {tmp}\n-rename {tmp} {}\n-rm {tmp}",
        host.binary()
    )?;
    drop(input);
    let sftp = child.wait_with_output()?;
    ensure!(
        sftp.status.success(),
        "SFTP failed. Check known_hosts, SSH config and remote folder access: {}",
        String::from_utf8_lossy(&sftp.stderr)
    );
    let probe = host.ssh("probe")?.stdin(Stdio::null()).output()?;
    ensure!(
        probe.status.success()
            && String::from_utf8_lossy(&probe.stdout).trim()
                == format!("{} {}", PROTOCOL, host.digest),
        "Worker verification failed: {}",
        String::from_utf8_lossy(&probe.stderr)
    );
    fs::create_dir_all(home)?;
    write_json(&home.join("host.json"), &host)?;
    println!(
        "Connected to {} · {} · BuildCourier {VERSION}",
        host.alias, host.root
    );
    Ok(())
}
pub fn peer(home: &Path, local: bool, mode: &str) -> Result<Command> {
    if local {
        let mut cmd = Command::new(env::current_exe()?);
        cmd.arg("--home").arg(home.join("local-worker")).arg(mode);
        return Ok(cmd);
    }
    let host: Host = read_json(&home.join("host.json"))
        .context("Run 'buildcourier connect' first or specify --local")?;
    ensure!(
        hash(&env::current_exe()?)? == host.digest,
        "Client updated. Run connect to deploy the matching worker."
    );
    host.ssh(mode)
}
