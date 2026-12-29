use crate::{model::*, sync};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub fn recent(home: &Path) -> Result<Vec<Run>> {
    let root = home.join("runs");
    if !root.exists() {
        return Ok(vec![]);
    }
    let mut paths: Vec<_> = fs::read_dir(root)?
        .filter_map(|f| f.ok().map(|f| f.path()))
        .filter(|p| p.extension().is_some_and(|s| s == "json"))
        .collect();
    paths.sort_unstable();
    let mut runs = Vec::new();
    for p in paths.iter().rev().take(24) {
        if let Ok(mut run) = read_json::<Run>(p) {
            if run.state == "running" && now().saturating_sub(run.updated) > 120_000 {
                run.state = "stale".into();
            }
            run.artifacts.truncate(128);
            runs.push(run)
        }
    }
    Ok(runs)
}
struct Job<'a, W> {
    run: Run,
    start: Instant,
    phase: Instant,
    flush: Instant,
    w: &'a mut W,
    path: PathBuf,
    log: File,
}
impl<W: Write> Job<'_, W> {
    fn tick(&mut self) {
        self.run.updated = now();
        self.run.elapsed = self.start.elapsed().as_millis() as u64;
        self.run.stages[self.run.phase] = self.phase.elapsed().as_millis() as u64;
    }
    fn publish(&mut self, phase: usize) -> Result<()> {
        self.tick();
        if phase != self.run.phase {
            self.phase = Instant::now();
            self.run.phase = phase
        }
        write_json(&self.path, &self.run)?;
        self.flush = Instant::now();
        send(self.w, &Message::Status(Box::new(self.run.clone())))
    }
    fn progress(&mut self) -> Result<()> {
        if self.flush.elapsed() >= Duration::from_millis(750) {
            self.publish(self.run.phase)?;
        }
        Ok(())
    }
    fn line(&mut self, line: String) -> Result<()> {
        writeln!(self.log, "{line}")?;
        if self.run.log.len() >= 80 {
            self.run.log.remove(0);
        }
        self.run.log.push(line.chars().take(1200).collect());
        send(self.w, &Message::Line(line))
    }
    fn execute(&mut self, work: &Path, task: &Task) -> Result<()> {
        let mut cmd = Command::new(&task.command[0]);
        cmd.args(&task.command[1..])
            .current_dir(work)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = TaskProcess(cmd.spawn().with_context(|| {
            format!(
                "Start {}. Check installed tools and the worker PATH.",
                task.command[0]
            )
        })?);
        let (tx, rx) = mpsc::sync_channel(512);
        read_lines(child.0.stdout.take().unwrap(), tx.clone());
        read_lines(child.0.stderr.take().unwrap(), tx);
        let start = Instant::now();
        loop {
            if start.elapsed() >= Duration::from_secs(task.timeout) {
                bail!("Task exceeded {} seconds", task.timeout)
            }
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(s) => self.line(s)?,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some(status) = child.0.try_wait()? {
                        ensure!(status.success(), "Task failed with {status}");
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            }
            self.progress()?;
        }
        Ok(())
    }
    fn process(&mut self, base: &Path, req: &Request, r: &mut impl Read) -> Result<()> {
        let work = safe_join(base, "work")?;
        fs::create_dir_all(&work)?;
        self.publish(0)?;
        let manifest = safe_join(base, "sources.json")?;
        let old: Vec<Entry> = if manifest.try_exists()? {
            read_json(&manifest)?
        } else {
            vec![]
        };
        let pending = safe_join(base, "pending.json")?;
        let old = sync::recover(&work, old, &pending)?;
        self.run.removed = sync::prepare(&work, &old, &req.files)?;
        let need = sync::needed(&work, &req.files)?;
        let managed: std::collections::HashSet<_> =
            old.iter().map(|e| e.path.to_lowercase()).collect();
        for entry in &req.files {
            let name = &entry.path;
            ensure!(
                managed.contains(&name.to_lowercase()) || !safe_join(&work, name)?.try_exists()?,
                "Unmanaged worker file in the way: {name}"
            );
        }
        write_json(&pending, &req.files)?;
        self.run.changed = need.len();
        self.publish(1)?;
        send(self.w, &Message::Need(need.clone()))?;
        for i in need {
            let f = &req.files[i];
            sync::receive(&work, f, r)?;
            self.run.uploaded += f.size;
        }
        write_json(&manifest, &req.files)?;
        fs::remove_file(pending)?;
        self.publish(2)?;
        self.execute(&work, &req.spec)?;
        self.publish(3)?;
        let entries = sync::collect(&work, &req.spec.artifacts, None)?;
        if req.fetch && !entries.is_empty() {
            send(self.w, &Message::Fetch(entries.clone()))?;
            let Message::Want(indices) = recv(r)? else {
                bail!("Expected artifact selection")
            };
            sync::transmit(&work, &entries, &indices, self.w)?;
            let Message::Verified = recv(r)? else {
                bail!("Artifact verification missing")
            };
            self.run.downloaded = indices.iter().map(|&i| entries[i].size).sum();
        }
        self.run.artifacts = entries;
        self.publish(4)?;
        Ok(())
    }
}

struct TaskProcess(Child);
impl Drop for TaskProcess {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            #[cfg(windows)]
            if let Some(root) = std::env::var_os("SystemRoot") {
                let _ = Command::new(PathBuf::from(root).join("System32/taskkill.exe"))
                    .args(["/PID", &self.0.id().to_string(), "/T", "/F"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
fn read_lines(input: impl Read + Send + 'static, tx: mpsc::SyncSender<String>) {
    thread::spawn(move || {
        let mut input = BufReader::new(input);
        loop {
            let mut buf = Vec::new();
            match (&mut input).take(16384).read_until(b'\n', &mut buf) {
                Err(_) | Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf)
                        .trim_end_matches(['\r', '\n'])
                        .to_owned();
                    if tx.send(line).is_err() {
                        break;
                    }
                }
            }
        }
    });
}
fn handle(home: &Path, r: &mut impl Read, w: &mut impl Write) -> Result<()> {
    let req: Request = recv(r)?;
    ensure!(
        req.protocol == PROTOCOL,
        "Protocol mismatch. Run connect again."
    );
    validate_id(&req.id)?;
    validate_id(&req.project)?;
    validate_id(&req.task)?;
    ensure!(!req.files.is_empty(), "Empty manifest");
    validate_manifest(&req.files)?;
    ensure!(
        !req.spec.command.is_empty() && (1..=86400).contains(&req.spec.timeout),
        "Invalid task"
    );
    globs(&req.spec.artifacts)?;
    let base = safe_join(
        home,
        &format!("projects/{}", req.project.to_ascii_lowercase()),
    )?;
    fs::create_dir_all(&base)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(safe_join(&base, "worker.lock")?)?;
    lock.try_lock()
        .context("Another build is using this project")?;
    let path = safe_join(home, &format!("runs/{}.json", req.id))?;
    fs::create_dir_all(path.parent().unwrap())?;
    let log = File::create_new(path.with_extension("log"))?;
    let run = Run {
        id: req.id.clone(),
        project: req.project.clone(),
        task: req.task.clone(),
        host: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "local".into()),
        start: now(),
        updated: now(),
        elapsed: 0,
        state: "running".into(),
        phase: 0,
        stages: [0; 5],
        files: req.files.len(),
        bytes: req.files.iter().map(|e| e.size).sum(),
        changed: 0,
        uploaded: 0,
        removed: 0,
        downloaded: 0,
        artifacts: vec![],
        log: vec![],
        error: None,
    };
    let mut job = Job {
        run,
        start: Instant::now(),
        phase: Instant::now(),
        flush: Instant::now(),
        w,
        path,
        log,
    };
    let result = job.process(&base, &req, r);
    job.tick();
    if let Err(err) = result {
        job.run.state = "failed".into();
        job.run.error = Some(format!("{err:#}"));
    } else {
        job.run.state = "success".into();
    }
    write_json(&job.path, &job.run)?;
    send(job.w, &Message::Done(Box::new(job.run)))
}
pub fn serve(home: &Path) -> Result<()> {
    let mut w = io::BufWriter::with_capacity(128 * 1024, io::stdout().lock());
    let mut r = io::BufReader::with_capacity(128 * 1024, io::stdin().lock());
    if let Err(err) = handle(home, &mut r, &mut w) {
        send(&mut w, &Message::Error(format!("{err:#}")))?;
    }
    Ok(())
}
pub fn watch(home: &Path) -> Result<()> {
    let mut out = io::stdout().lock();
    let mut last = None;
    loop {
        let runs = recent(home)?;
        let stamp: Vec<_> = runs
            .iter()
            .map(|r| (r.id.clone(), r.updated, r.state.clone()))
            .collect();
        if last.as_ref() == Some(&stamp) {
            send(&mut out, &())?;
        } else {
            send(&mut out, &runs)?;
            last = Some(stamp);
        }
        thread::sleep(Duration::from_millis(1500));
    }
}
