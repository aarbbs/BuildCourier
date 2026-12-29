#![cfg(windows)]
use serde_json::Value;
use std::{
    fs,
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};
struct Sandbox(TempDir);
impl Sandbox {
    fn new() -> Self {
        let root = tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        let s = Self(root);
        s.write("src/input.txt", "first");
        s.write("buildcourier.toml",r#"name = "test-project"
include = ["src/**"]
[tasks.build]
command = ["cmd.exe","/d","/c","(if not exist dist mkdir dist) & type src\\input.txt > dist\\result.txt"]
artifacts = ["dist/result.txt"]
[tasks.fail]
command = ["cmd.exe","/d","/c","echo expected-error 1>&2 & exit /b 23"]
[tasks.missing]
command = ["cmd.exe","/d","/c","echo done"]
artifacts = ["no-such-file"]
[tasks.wait]
timeout = 1
command = ["powershell.exe","-NoProfile","-Command","Start-Sleep -Seconds 8"]
"#);
        s
    }
    fn write(&self, key: &str, text: &str) {
        fs::write(self.0.path().join(key), text).unwrap();
    }
    fn cli(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_buildcourier"));
        cmd.current_dir(self.0.path())
            .args(["--local", "--home", ".local", "--json"]);
        cmd
    }
    fn run(&self, task: &str, success: bool) -> Value {
        let o = self.cli().args(["run", task]).output().unwrap();
        output(o, success)
    }
}
fn output(o: Output, success: bool) -> Value {
    assert_eq!(
        o.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap_or_else(|_| panic!("{o:?}"))
}
#[test]
fn unchanged_and_deleted_inputs_and_corrupt_artifact() {
    let s = Sandbox::new();
    let out = ".local/out/test-project/build/dist/result.txt";
    s.write("src/空 格.txt", "abc");
    let first = s.run("build", true);
    assert_eq!(first["changed"], 2);
    assert_eq!(first["downloaded"], 5);
    let hot = s.run("build", true);
    assert_eq!(hot["uploaded"], 0);
    assert_eq!(hot["downloaded"], 0);
    s.write(out, "bogus");
    let repaired = s.run("build", true);
    assert_eq!(repaired["downloaded"], 5);
    assert_eq!(fs::read_to_string(s.0.path().join(out)).unwrap(), "first");
    s.write("src/input.txt", "other");
    fs::remove_file(s.0.path().join("src/空 格.txt")).unwrap();
    let delta = s.run("build", true);
    assert_eq!(delta["changed"], 1);
    assert_eq!(delta["removed"], 1);
    assert_eq!(fs::read_to_string(s.0.path().join(out)).unwrap(), "other");
    assert!(
        !s.0.path()
            .join(".local/local-worker/projects/test-project/work/src/空 格.txt")
            .exists()
    );
}
#[test]
fn reports_failure_and_records_logs() {
    let s = Sandbox::new();
    let run = s.run("fail", false);
    assert_eq!(run["state"], "failed");
    assert!(run["log"].to_string().contains("expected-error"));
    let status = output(s.cli().arg("status").output().unwrap(), true);
    assert_eq!(status[0]["id"], run["id"]);
    assert!(
        s.run("missing", false)["error"]
            .to_string()
            .contains("No artifact matched")
    );
}
#[test]
fn task_timeout() {
    let s = Sandbox::new();
    assert!(
        s.run("wait", false)["error"]
            .to_string()
            .contains("exceeded")
    );
}
#[test]
fn excludes_sensitive_and_ignored_files() {
    let s = Sandbox::new();
    for f in [
        ".env",
        ".env.prod",
        "key.pem",
        "private.key",
        "id_ed25519",
        "ignored.txt",
    ] {
        s.write(&format!("src/{f}"), "private")
    }
    s.write(".gitignore", "src/ignored.txt\n");
    let plan = output(s.cli().arg("plan").output().unwrap(), true);
    assert_eq!(plan.as_array().unwrap().len(), 1);
    assert_eq!(plan[0]["path"], "src/input.txt");
    assert!(!s.cli().arg("init").output().unwrap().status.success());
}
#[test]
fn no_fetch_and_project_lock() {
    let s = Sandbox::new();
    let run = output(
        s.cli()
            .args(["run", "build", "--no-fetch"])
            .output()
            .unwrap(),
        true,
    );
    assert_eq!(run["downloaded"], 0);
    assert!(!s.0.path().join(".local/out").exists());
    let lock = fs::File::open(
        s.0.path()
            .join(".local/local-worker/projects/test-project/worker.lock"),
    )
    .unwrap();
    lock.lock().unwrap();
    let busy = s.cli().args(["run", "build"]).output().unwrap();
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("Another build"));
}

#[test]
fn init_uses_folder_and_never_overwrites() {
    let s = Sandbox::new();
    let path = s.0.path().join("project-one");
    fs::create_dir(&path).unwrap();
    let init = || s.cli().current_dir(&path).arg("init").output().unwrap();
    assert!(init().status.success());
    let config = path.join("buildcourier.toml");
    assert!(fs::read_to_string(&config).unwrap().contains("project-one"));
    fs::write(&config, "kept").unwrap();
    assert!(!init().status.success());
    assert_eq!(fs::read_to_string(config).unwrap(), "kept")
}
