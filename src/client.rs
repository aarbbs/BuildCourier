use crate::{model::*, sync, transport};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, Write},
    path::Path,
    process::Stdio,
};

pub fn project(root: &Path, config: Option<&Path>) -> Result<Project> {
    let default = root.join("buildcourier.toml");
    let path = config.unwrap_or(&default);
    let project: Project = toml::from_str(
        &fs::read_to_string(path)
            .with_context(|| format!("Read {}. Try buildcourier init.", path.display()))?,
    )?;
    project.validate()?;
    Ok(project)
}
pub fn build(
    home: &Path,
    local: bool,
    root: &Path,
    project: Project,
    task: String,
    fetch: bool,
    json: bool,
) -> Result<()> {
    let spec = project
        .tasks
        .get(&task)
        .with_context(|| format!("Unknown task {task}"))?
        .clone();
    let mut cmd = transport::peer(home, local, "worker")?;
    let files = sync::collect(root, &project.include, Some(&project))?;
    let req = Request {
        protocol: PROTOCOL,
        id: id()?,
        project: project.name,
        task,
        spec,
        files,
        fetch,
    };
    let out = safe_join(home, &format!("out/{}/{}", req.project, req.task))?;
    let runs = safe_join(home, "runs")?;
    fs::create_dir_all(&runs)?;
    let path = runs.join(format!("{}.json", req.id));
    let mut log = File::create_new(path.with_extension("log"))?;
    if !json {
        eprintln!(
            "{} / {} · {} files · {}",
            req.project,
            req.task,
            req.files.len(),
            req.id
        );
    }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let result = (|| -> Result<Run> {
        let mut w = BufWriter::with_capacity(128 * 1024, child.stdin.take().unwrap());
        let mut r = BufReader::with_capacity(128 * 1024, child.stdout.take().unwrap());
        send(&mut w, &req)?;
        let mut uploaded = false;
        let mut fetched = None;
        loop {
            match recv::<Message>(&mut r)? {
                Message::Need(indices) => {
                    ensure!(!uploaded, "Repeated request");
                    uploaded = true;
                    if !json {
                        eprintln!("Uploading {} changed files", indices.len());
                    }
                    sync::transmit(root, &req.files, &indices, &mut w)?;
                }
                Message::Status(run) => {
                    ensure!(run.id == req.id, "Run ID mismatch");
                    write_json(&path, &run)?;
                }
                Message::Line(line) => {
                    writeln!(log, "{line}")?;
                    if !json {
                        println!("{line}");
                    }
                }
                Message::Fetch(files) => {
                    ensure!(
                        req.fetch && fetched.is_none(),
                        "Unexpected artifact transfer"
                    );
                    validate_manifest(&files)?;
                    let allow = globs(&req.spec.artifacts)?;
                    ensure!(
                        files.iter().all(|f| allow.is_match(&f.path)),
                        "Unexpected artifact path"
                    );
                    let sync::ArtifactPlan {
                        request: indices,
                        copies,
                    } = sync::artifact_plan(&out, &files)?;
                    send(&mut w, &Message::Want(indices.clone()))?;
                    for i in indices {
                        sync::receive(&out, &files[i], &mut r)?;
                    }
                    for (from, to) in copies {
                        let mut donor = File::open(safe_join(&out, &files[from].path)?)?;
                        sync::receive(&out, &files[to], &mut donor)?;
                    }
                    send(&mut w, &Message::Verified)?;
                    fetched = Some(files);
                }
                Message::Done(run) => {
                    ensure!(run.id == req.id, "Run ID mismatch");
                    if run.state == "success" && req.fetch {
                        ensure!(
                            run.artifacts == fetched.unwrap_or_default(),
                            "Unexpected final manifest"
                        );
                        for p in &req.spec.artifacts {
                            let pattern = globs(std::slice::from_ref(p))?;
                            ensure!(
                                run.artifacts.iter().any(|e| pattern.is_match(&e.path)),
                                "Missing artifact {p}"
                            );
                        }
                    }
                    return Ok(*run);
                }
                Message::Error(msg) => bail!("{msg}"),
                _ => bail!("Unexpected worker message"),
            }
        }
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let run = match result {
        Ok(run) => run,
        Err(err) => {
            if let Ok(mut run) = read_json::<Run>(&path) {
                run.state = "failed".into();
                run.error = Some(format!("{err:#}"));
                write_json(&path, &run)?;
            }
            return Err(err);
        }
    };
    write_json(&path, &run)?;
    ensure!(status.success(), "Worker exited with {status}");
    if json {
        println!("{}", serde_json::to_string(&run)?);
    } else {
        eprintln!(
            "{} · {} ms · sent {} B · received {} B",
            run.state, run.elapsed, run.uploaded, run.downloaded
        );
        if fetch && !run.artifacts.is_empty() {
            eprintln!("Verified in {}", out.display());
            for item in &run.artifacts {
                eprintln!("{}  {}", item.sha256, item.path);
            }
        }
    }
    ensure!(
        run.state == "success",
        "{}",
        run.error.as_deref().unwrap_or("Build failed")
    );
    Ok(())
}
