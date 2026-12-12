//! One task, one container, one handoff.
//!
//! The flow `docs/design/container-flows.md` describes: snapshot a repository at a commit, let an
//! agent edit it in a container, verify the result in a fresh one, and keep the patch, report,
//! effect log and manifest. While it runs, `status.json` is rewritten in place at every phase, so a
//! board watching the directory needs no second read; `handoff/` is the record, written once.
//!
//! ```sh
//! cargo run --manifest-path integrations/rig-eval/Cargo.toml -- task \
//!     --task integrations/rig-eval/tasks/chromium-surfaces-duplicate-started.json \
//!     --out .tmp/container-flows/chromium-surfaces-duplicate-started
//! ```
//!
//! The checkout is never written to: the snapshot is a synthetic one-commit repository built from
//! `git archive`, and the patch is only read by `git apply --check`. The eval's `Trial` is not
//! reused because a task mounts its snapshot at `/repo` and runs one image and one home, where a
//! trial mounts a workspace at `/workspace` and resolves an arm.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use clap::Parser;
use serde::{Deserialize, Serialize};

use crate::cli;
use crate::container::Image;
use crate::manifest::now_ms;
use crate::process;
use crate::snapshot;
use crate::stream;

/// The task command line. `rig-eval` dispatches it before its own parser, so this owns `--task`
/// and the eval's flags keep their meaning.
#[derive(Debug, Parser)]
#[command(
    name = "rig-eval task",
    version,
    about = "Run one task in a container and write its handoff",
    after_help = "Writes status.json throughout the run and handoff/ at the end. The checkout is\n\
                  never written to: the result is a patch to apply yourself."
)]
struct TaskCli {
    /// The task JSON
    #[arg(long, value_name = "FILE")]
    task: PathBuf,

    /// Where the snapshot, agent stream, logs and handoff go
    #[arg(long, value_name = "DIR")]
    out: PathBuf,

    /// A file of KEY=VALUE lines holding the model key [default: .tmp/rig-home/model.env]
    #[arg(long = "env", value_name = "PATH")]
    env_file: Option<PathBuf>,
}

/// What the host asks for. One task, one container, one result.
#[derive(Debug, Deserialize)]
struct Task {
    /// The run's name, and the task directory's name when a launcher chooses it.
    name: String,
    /// The checkout the base commit is resolved in, relative to the playbook root.
    repo: String,
    /// A commit, never a branch: the task cannot follow a moving ref.
    base: String,
    prompt: String,
    model: String,
    image: String,
    /// The image that runs the verify plan; defaults to the agent's image.
    #[serde(default)]
    verify_image: Option<String>,
    /// Run in order, after the agent stops.
    verify: Vec<String>,
    limits: Limits,
}

impl Task {
    fn verify_image(&self) -> &str {
        self.verify_image.as_deref().unwrap_or(&self.image)
    }
}

#[derive(Debug, Deserialize)]
struct Limits {
    wall_s: u64,
    cpus: u32,
    memory: String,
}

/// Which moment of a run the status file is describing. `snapshot` and `running` are separate
/// here because the archive can take a while; a board groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Snapshot,
    Running,
    Verifying,
    Done,
    Failed,
}

impl Phase {
    fn active(self) -> bool {
        matches!(self, Self::Snapshot | Self::Running | Self::Verifying)
    }
}

/// One verify command's outcome so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum StepState {
    Pending,
    Ok,
    Failed,
}

/// One command in the task's plan, and what it has done so far.
#[derive(Debug, Clone, Serialize)]
struct Step {
    index: u32,
    status: StepState,
    command: String,
}

/// An image by reference and digest: the identity a result is reproducible from.
#[derive(Debug, Clone, Serialize)]
struct ImageId {
    reference: String,
    digest: String,
}

/// What the run's model calls spent. Summed from the stream's `usage` events; `None` when the
/// stream carried none, because an unpriced run is not a free one.
#[derive(Debug, Clone, Copy, Serialize)]
struct Usage {
    model_calls: u64,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cost_usd: f64,
}

impl Usage {
    fn of(facts: &stream::Facts) -> Option<Self> {
        (facts.model_calls > 0).then_some(Self {
            model_calls: facts.model_calls as u64,
            input_tokens: facts.input_tokens,
            output_tokens: facts.output_tokens,
            cached_input_tokens: facts.cached_input_tokens,
            cost_usd: facts.cost,
        })
    }
}

/// The live view of a run, rewritten in place at each phase. The manifest is the record; this is
/// what a watcher reads while the run is still moving.
#[derive(Serialize)]
struct Status<'a> {
    phase: Phase,
    task: &'a str,
    repo: String,
    base: &'a str,
    image: ImageId,
    verify_image: ImageId,
    model: &'a str,
    container: Option<&'a str>,
    session: Option<&'a str>,
    started_at: &'a str,
    updated_at: String,
    verify: &'a [Step],
    agent_exit: Option<i32>,
    usage: Option<Usage>,
}

/// The handoff, written once the run has stopped.
#[derive(Serialize)]
struct Manifest {
    task: String,
    repo: String,
    base: String,
    snapshot_base: String,
    image: ImageId,
    verify_image: ImageId,
    model: String,
    session: Option<String>,
    agent_exit: i32,
    verify: Vec<Step>,
    verify_passed: bool,
    patch: Patch,
    effects: Option<String>,
    usage: Option<Usage>,
}

#[derive(Serialize)]
struct Patch {
    path: String,
    bytes: u64,
    applies_on_host: bool,
}

/// One run's mutable state. One owner, so the status file cannot disagree with the phase the run
/// is actually in.
struct Run {
    task: Task,
    repo: PathBuf,
    base: String,
    out: PathBuf,
    image: ImageId,
    verify_image: ImageId,
    started_at: String,
    phase: Phase,
    container: Option<String>,
    session: Option<String>,
    steps: Vec<Step>,
    agent_exit: Option<i32>,
    usage: Option<Usage>,
}

impl Run {
    fn status(&self, updated_at: &str) -> Status<'_> {
        Status {
            phase: self.phase,
            task: &self.task.name,
            repo: self.repo.display().to_string(),
            base: &self.base,
            image: self.image.clone(),
            verify_image: self.verify_image.clone(),
            model: &self.task.model,
            container: self.container.as_deref(),
            session: self.session.as_deref(),
            started_at: &self.started_at,
            updated_at: updated_at.to_owned(),
            verify: &self.steps,
            agent_exit: self.agent_exit,
            usage: self.usage,
        }
    }

    fn write_status(&self) -> Result<()> {
        let path = self.out.join("status.json");
        let temporary = self.out.join("status.json.tmp");
        // A failed clock read leaves the last known stamp rather than inventing an epoch one.
        let updated_at = now_ms()
            .map(stamp)
            .unwrap_or_else(|_| self.started_at.clone());
        let text = serde_json::to_vec(&self.status(&updated_at)).context("encoding status.json")?;
        let mut text = text;
        text.push(b'\n');
        fs::write(&temporary, text).with_context(|| format!("writing {}", temporary.display()))?;
        fs::rename(&temporary, &path).with_context(|| format!("replacing {}", path.display()))
    }
}

impl Drop for Run {
    /// A run that stops for any reason short of its own last phase is a failure, not a job left
    /// spinning on a board. The shell's `EXIT` trap, as a guarantee rather than a convention.
    fn drop(&mut self) {
        if self.phase.active() {
            self.phase = Phase::Failed;
            let _ = self.write_status();
        }
    }
}

/// Run the subcommand. `words` is the process's argv with `task` at index 1: the eval parser owns
/// the flag namespace, so this form is dispatched before it and gets its own parser.
pub fn main(words: &[OsString]) -> Result<bool> {
    let cli = TaskCli::parse_from(
        std::iter::once(OsString::from("rig-eval task")).chain(words[2..].iter().cloned()),
    );
    run(cli)
}

fn run(cli: TaskCli) -> Result<bool> {
    let root = cli::repo_root()?;
    // The model key is the one thing a run cannot start without, and its absence
    // is a setup mistake rather than a failed job: read it before anything is
    // written, so a Zed task says so in its terminal and leaves no directory.
    let env_file = cli
        .env_file
        .map(|path| cli::absolute(&path))
        .unwrap_or_else(|| root.join(".tmp/rig-home/model.env"));
    let model_vars = cli::read_env(&env_file)?;

    let out = prepare_out(&cli.out)?;
    let task_path = cli::absolute(&cli.task);
    let text = match fs::read_to_string(&task_path) {
        Ok(text) => text,
        Err(error) => {
            let _ = write_failure(&out, &task_name("", &task_path));
            return Err(error).with_context(|| format!("reading {}", task_path.display()));
        }
    };
    let task = match parse(&text) {
        Ok(task) => task,
        Err(error) => {
            let _ = write_failure(&out, &task_name(&text, &task_path));
            return Err(error).with_context(|| format!("parsing {}", task_path.display()));
        }
    };
    let repo = repo_path(&root, &task.repo)?;
    let base = snapshot::output(&repo, &["rev-parse", &task.base]).with_context(|| {
        format!(
            "{}: base `{}` is not a commit in {}",
            task.name,
            task.base,
            repo.display()
        )
    })?;

    refuse_overlap(&repo, &out)?;

    let image = ImageId {
        reference: task.image.clone(),
        digest: Image::digest(&task.image)?,
    };
    let verify_image = ImageId {
        reference: task.verify_image().to_owned(),
        digest: Image::digest(task.verify_image())?,
    };
    let container = process::container_name(&task.name);

    let mut run = Run {
        steps: steps_of(&task),
        task,
        repo,
        base,
        out,
        image,
        verify_image,
        started_at: stamp(now_ms()?),
        phase: Phase::Snapshot,
        container: Some(container.clone()),
        session: None,
        agent_exit: None,
        usage: None,
    };

    println!("task       {}", run.task.name);
    println!("repo       {}", run.repo.display());
    println!("base       {}", run.base);
    println!("image      {} ({})", run.image.reference, run.image.digest);
    println!("model      {}", run.task.model);
    println!("out        {}", run.out.display());
    println!("container  {container}");

    fresh(&run.out)?;
    for directory in ["repo", "sessions", "handoff"] {
        let path = run.out.join(directory);
        fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
    }
    // The handle only this process carries, so a hard stop can be cleaned up by name.
    fs::write(run.out.join("container.name"), format!("{container}\n"))
        .with_context(|| format!("writing {}", run.out.join("container.name").display()))?;
    run.write_status()?;
    let snapshot_base = snapshot_repo(&run.repo, &run.base, &run.out.join("repo"))?;

    // The model key is read by the container from a mode-600 file, never from an argument.
    let env_path = run.out.join("env");
    let mut vars = vec![("RIG_HOME".to_owned(), "/workspace/.tmp/rig-home".to_owned())];
    vars.extend(model_vars);
    process::write_env(&env_path, &vars)?;

    run.phase = Phase::Running;
    run.write_status()?;
    println!(
        "agent      running (wall limit {} s)",
        run.task.limits.wall_s
    );

    let agent_jsonl = run.out.join("agent.jsonl");
    let agent_err = run.out.join("agent.err");
    let mut child = agent_command(&run, &container, &env_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(File::create(&agent_jsonl).with_context(
            || format!("writing {}", agent_jsonl.display()),
        )?))
        .stderr(Stdio::from(
            File::create(&agent_err).with_context(|| format!("writing {}", agent_err.display()))?,
        ))
        .spawn()
        .context("starting the container CLI; is Apple's `container` on PATH?")?;
    let (status, timed_out) = process::wait(
        &mut child,
        Some(Duration::from_secs(run.task.limits.wall_s)),
        Some(&container),
    )?;
    if timed_out {
        eprintln!(
            "rig-eval: the agent hit the {} s wall limit; the run is failed",
            run.task.limits.wall_s
        );
    }
    run.agent_exit = Some(exit_code(status));
    process::filter_container_stderr(&agent_err)?;

    let facts = stream::parse(&agent_jsonl)?;
    run.session = facts.session.clone();
    run.usage = Usage::of(&facts);
    println!(
        "agent      exit {} · {}",
        run.agent_exit.unwrap_or_default(),
        cost_line(run.usage)
    );

    let effects = match run.session.as_deref() {
        Some(session) => {
            let source = run
                .out
                .join("sessions")
                .join(session)
                .join("files")
                .join("effects.jsonl");
            if source.is_file() {
                let target = run.out.join("handoff").join("effects.jsonl");
                fs::copy(&source, &target)
                    .with_context(|| format!("copying {}", source.display()))?;
                Some("effects.jsonl".to_owned())
            } else {
                None
            }
        }
        None => None,
    };

    run.phase = Phase::Verifying;
    run.write_status()?;
    for index in 0..run.steps.len() {
        let command = run.steps[index].command.clone();
        let log = run
            .out
            .join("handoff")
            .join(format!("verify-{}.log", index + 1));
        let ok = verify(
            &run.verify_image.reference,
            &run.out.join("repo"),
            &command,
            &log,
        )?;
        run.steps[index].status = if ok { StepState::Ok } else { StepState::Failed };
        run.write_status()?;
        println!(
            "verify {}/{}  {:<6} {command}",
            index + 1,
            run.steps.len(),
            if ok { "ok" } else { "failed" }
        );
    }
    let verify_passed = run.steps.iter().all(|step| step.status == StepState::Ok);

    // The patch is the base against the working tree, so a commit the agent makes does not hide it.
    let snapshot_dir = run.out.join("repo");
    let _ = snapshot::git(&snapshot_dir, &["add", "-N", "."]);
    let patch_path = run.out.join("handoff").join("result.patch");
    let patch_file =
        File::create(&patch_path).with_context(|| format!("writing {}", patch_path.display()))?;
    let diffed = Command::new("git")
        .arg("-C")
        .arg(&snapshot_dir)
        .arg("diff")
        .arg(&snapshot_base)
        .stdout(Stdio::from(patch_file))
        .status()
        .with_context(|| format!("diffing {}", snapshot_dir.display()))?;
    if !diffed.success() {
        bail!("git diff against {snapshot_base} failed");
    }
    let patch_bytes = fs::metadata(&patch_path)
        .with_context(|| format!("reading {}", patch_path.display()))?
        .len();
    let applies = patch_bytes > 0
        && Command::new("git")
            .arg("-C")
            .arg(&run.repo)
            .arg("apply")
            .arg("--check")
            .arg(&patch_path)
            .status()
            .with_context(|| format!("checking the patch against {}", run.repo.display()))?
            .success();

    let report_path = run.out.join("handoff").join("report.md");
    fs::write(
        &report_path,
        report(&run, &snapshot_base, verify_passed, &facts),
    )
    .with_context(|| format!("writing {}", report_path.display()))?;

    let manifest = Manifest {
        task: run.task.name.clone(),
        repo: run.repo.display().to_string(),
        base: run.base.clone(),
        snapshot_base,
        image: run.image.clone(),
        verify_image: run.verify_image.clone(),
        model: run.task.model.clone(),
        session: run.session.clone(),
        agent_exit: run
            .agent_exit
            .context("the agent's exit code was never recorded")?,
        verify: run.steps.clone(),
        verify_passed,
        patch: Patch {
            path: "result.patch".to_owned(),
            bytes: patch_bytes,
            applies_on_host: applies,
        },
        effects,
        usage: run.usage,
    };
    let manifest_path = run.out.join("handoff").join("manifest.json");
    let text = serde_json::to_string_pretty(&manifest).context("encoding handoff/manifest.json")?;
    fs::write(&manifest_path, format!("{text}\n"))
        .with_context(|| format!("writing {}", manifest_path.display()))?;

    // Last, so `done` means the handoff is whole: the patch, report and manifest are all readable
    // by the time a board shows it finished.
    run.phase = if verify_passed {
        Phase::Done
    } else {
        Phase::Failed
    };
    run.write_status()?;

    println!();
    println!("handoff    {}", run.out.join("handoff").display());
    println!("patch      {patch_bytes} bytes (applies on host: {applies})");
    println!("verify     {verify_passed}");
    println!("session    {}", run.session.as_deref().unwrap_or("none"));
    println!(
        "effects    {}",
        manifest.effects.as_deref().unwrap_or("none")
    );
    println!("cost       {}", cost_line(manifest.usage));
    println!("status     {}", if verify_passed { "ok" } else { "failed" });
    Ok(verify_passed)
}

fn steps_of(task: &Task) -> Vec<Step> {
    task.verify
        .iter()
        .enumerate()
        .map(|(index, command)| Step {
            index: index as u32 + 1,
            status: StepState::Pending,
            command: command.clone(),
        })
        .collect()
}

fn parse(text: &str) -> Result<Task> {
    let task: Task = serde_json::from_str(text).context("the task is not valid JSON")?;
    validate(&task)?;
    Ok(task)
}

/// The output directory, absolute and real. An existing path through a symlink resolves to the
/// directory a watcher will actually see.
fn prepare_out(path: &Path) -> Result<PathBuf> {
    let out = cli::absolute(path);
    fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;
    out.canonicalize()
        .with_context(|| format!("resolving {}", out.display()))
}

/// The name to report when the task file cannot be read as one: its own `name` when that much
/// parses, otherwise the file's stem.
fn task_name(text: &str, path: &Path) -> String {
    #[derive(Deserialize)]
    struct Head {
        #[serde(default)]
        name: String,
    }
    serde_json::from_str::<Head>(text)
        .ok()
        .map(|head| head.name)
        .filter(|name| !name.trim().is_empty())
        .or_else(|| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "task".to_owned())
}

/// A task that never became a run still leaves a failed status. A launcher that created this
/// directory must not leave a board showing nothing at all.
fn write_failure(out: &Path, task: &str) -> Result<()> {
    #[derive(Serialize)]
    struct Failed<'a> {
        phase: &'a str,
        task: &'a str,
        started_at: Option<String>,
        updated_at: Option<String>,
    }
    let now = now_ms().map(stamp).ok();
    let text = serde_json::to_vec(&Failed {
        phase: "failed",
        task,
        started_at: now.clone(),
        updated_at: now,
    })
    .context("encoding status.json")?;
    let mut text = text;
    text.push(b'\n');
    let path = out.join("status.json");
    fs::write(&path, text).with_context(|| format!("writing {}", path.display()))
}

fn validate(task: &Task) -> Result<()> {
    if task.name.trim().is_empty() {
        bail!("a task has an empty `name`");
    }
    for (field, value) in [
        ("repo", &task.repo),
        ("base", &task.base),
        ("prompt", &task.prompt),
        ("model", &task.model),
        ("image", &task.image),
    ] {
        if value.trim().is_empty() {
            bail!("{}: `{field}` is empty", task.name);
        }
    }
    if task.verify.is_empty() {
        bail!(
            "{}: no `verify` commands; an unverified run is not hands-off",
            task.name
        );
    }
    if task.verify.iter().any(|command| command.trim().is_empty()) {
        bail!("{}: a `verify` command is empty", task.name);
    }
    if task.limits.wall_s == 0 {
        bail!("{}: `limits.wall_s` is zero", task.name);
    }
    if task.limits.cpus == 0 {
        bail!("{}: `limits.cpus` is zero", task.name);
    }
    if task.limits.memory.trim().is_empty() {
        bail!("{}: `limits.memory` is empty", task.name);
    }
    Ok(())
}

fn repo_path(root: &Path, spec: &str) -> Result<PathBuf> {
    let path = if Path::new(spec).is_absolute() {
        PathBuf::from(spec)
    } else {
        root.join(spec)
    };
    path.canonicalize()
        .with_context(|| format!("resolving the task's repo `{spec}`"))
}

/// The runner deletes its own `repo` directory before snapshotting: an output directory that is the
/// checkout, or inside it, would delete the work the task is meant to read.
fn refuse_overlap(repo: &Path, out: &Path) -> Result<()> {
    if out == repo || cli::is_inside(repo, out) || cli::is_inside(out, repo) {
        bail!(
            "--out {} overlaps the checkout {}; the runner clears its own snapshot",
            out.display(),
            repo.display()
        );
    }
    Ok(())
}

/// Clear what a previous run left, so a board never reads one run's phase beside another's patch.
fn fresh(out: &Path) -> Result<()> {
    for directory in ["repo", "sessions", "handoff"] {
        let path = out.join(directory);
        match fs::remove_dir_all(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("clearing {}", path.display()))
            }
        }
    }
    for file in [
        "status.json",
        "agent.jsonl",
        "agent.err",
        "env",
        "container.name",
    ] {
        let path = out.join(file);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("clearing {}", path.display()))
            }
        }
    }
    Ok(())
}

/// A synthetic one-commit repository: the agent gets a working tree, `git status` and `git diff`,
/// and no history, refs or remotes. The host's `.git` never enters the container.
fn snapshot_repo(repo: &Path, base: &str, dest: &Path) -> Result<String> {
    fs::create_dir_all(dest).with_context(|| format!("creating {}", dest.display()))?;
    let mut archive = Command::new("git")
        .arg("-C")
        .arg(repo)
        .arg("archive")
        .arg(base)
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting `git archive {base}` in {}", repo.display()))?;
    let stdout = archive
        .stdout
        .take()
        .context("git archive produced no output pipe")?;
    let extracted = Command::new("tar")
        .arg("-x")
        .arg("-C")
        .arg(dest)
        .stdin(Stdio::from(stdout))
        .status()
        .with_context(|| format!("extracting the snapshot into {}", dest.display()))?;
    let archived = archive.wait().context("waiting for git archive")?;
    if !archived.success() {
        bail!("git archive {base} in {} failed", repo.display());
    }
    if !extracted.success() {
        bail!("extracting the snapshot into {} failed", dest.display());
    }
    snapshot::git(dest, &["init", "-q"])?;
    snapshot::git(dest, &["add", "-A"])?;
    // Never inherit the host's signing configuration: a hands-off run cannot answer a passphrase.
    snapshot::git(
        dest,
        &[
            "-c",
            "user.name=container-flow",
            "-c",
            "user.email=flow@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            &format!("base {base}"),
        ],
    )?;
    snapshot::output(dest, &["rev-parse", "HEAD"])
}

fn agent_command(run: &Run, name: &str, env_file: &Path) -> Command {
    let mut command = Command::new("container");
    command
        .arg("run")
        .arg("--rm")
        .arg("--name")
        .arg(name)
        .arg("--cpus")
        .arg(run.task.limits.cpus.to_string())
        .arg("--memory")
        .arg(&run.task.limits.memory)
        .arg("--workdir")
        .arg("/repo")
        .arg("--volume")
        .arg(format!("{}:/repo", run.out.join("repo").display()))
        .arg("--volume")
        .arg(format!(
            "{}:/workspace/.tmp/rig-home/sessions",
            run.out.join("sessions").display()
        ))
        .arg("--env-file")
        .arg(env_file)
        .arg(&run.image.reference)
        .arg("/usr/local/bin/rig")
        .arg("-p")
        .arg("--json")
        .arg(&run.task.prompt)
        .arg("--model")
        .arg(&run.task.model);
    command
}

fn verify(image: &str, repo: &Path, command: &str, log: &Path) -> Result<bool> {
    let file = File::create(log).with_context(|| format!("writing {}", log.display()))?;
    let stderr = file
        .try_clone()
        .with_context(|| format!("writing {}", log.display()))?;
    let status = Command::new("container")
        .arg("run")
        .arg("--rm")
        .arg("--user")
        .arg("1000:1000")
        .arg("--workdir")
        .arg("/repo")
        .arg("--volume")
        .arg(format!("{}:/repo", repo.display()))
        .arg("-e")
        .arg("CARGO_HOME=/tmp/cargo")
        .arg("-e")
        .arg("HOME=/tmp")
        .arg(image)
        .arg("/bin/sh")
        .arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::from(file))
        .stderr(Stdio::from(stderr))
        .status()
        .context("running a verify container")?;
    process::filter_container_stderr(log)?;
    Ok(status.success())
}

fn report(run: &Run, snapshot_base: &str, verify_passed: bool, facts: &stream::Facts) -> String {
    let mut report = String::new();
    let _ = writeln!(report, "# {}\n", run.task.name);
    let _ = writeln!(report, "- base: `{}`", run.base);
    let _ = writeln!(report, "- snapshot: `{snapshot_base}`");
    let _ = writeln!(
        report,
        "- image: `{}@{}`",
        run.image.reference, run.image.digest
    );
    let _ = writeln!(
        report,
        "- verify image: `{}@{}`",
        run.verify_image.reference, run.verify_image.digest
    );
    let _ = writeln!(report, "- model: `{}`", run.task.model);
    if let Some(usage) = run.usage {
        let _ = writeln!(
            report,
            "- usage: {} calls · {} in / {} out · {} cached · ${}",
            usage.model_calls,
            usage.input_tokens,
            usage.output_tokens,
            usage.cached_input_tokens,
            usage.cost_usd
        );
    }
    let _ = writeln!(
        report,
        "- agent exit: {}",
        run.agent_exit.unwrap_or_default()
    );
    let _ = writeln!(report, "- verify: {verify_passed}\n");
    let _ = writeln!(
        report,
        "## Answer\n\n{}",
        facts
            .answer
            .as_deref()
            .unwrap_or("(no answer in the stream)")
    );
    report
}

fn cost_line(usage: Option<Usage>) -> String {
    match usage {
        Some(usage) => format!(
            "{} calls · {} in / {} out · {} cached · ${}",
            usage.model_calls,
            usage.input_tokens,
            usage.output_tokens,
            usage.cached_input_tokens,
            usage.cost_usd
        ),
        None => "not reported by the provider".to_owned(),
    }
}

fn exit_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        128 + status.signal().unwrap_or(0)
    }
    #[cfg(not(unix))]
    {
        1
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` for a Unix timestamp: the stamp the board parses. Hand-written because
/// the format is fixed and a date crate would be a dependency of every runner that writes one.
fn stamp(ms: u64) -> String {
    let seconds = (ms / 1000) as i64;
    let days = seconds.div_euclid(86_400);
    let within = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_date(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        within / 3600,
        (within % 3600) / 60,
        within % 60
    )
}

/// Howard Hinnant's `civil_from_days`: the Gregorian date a day count from 1970-01-01 names.
fn civil_date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Probe {
        phase: String,
        task: String,
        container: Option<String>,
        session: Option<String>,
        agent_exit: Option<i32>,
        usage: Option<Spent>,
        #[serde(default)]
        verify: Vec<StepProbe>,
    }

    #[derive(Deserialize)]
    struct StepProbe {
        index: u32,
        status: String,
    }

    #[derive(Deserialize)]
    struct Spent {
        model_calls: u64,
        cost_usd: f64,
    }

    fn task(name: &str, verify: &[&str]) -> Task {
        Task {
            name: name.to_owned(),
            repo: "../chromium-surfaces".to_owned(),
            base: "HEAD".to_owned(),
            prompt: "a prompt".to_owned(),
            model: "a/model".to_owned(),
            image: "agent:local".to_owned(),
            verify_image: None,
            verify: verify.iter().map(|command| (*command).to_owned()).collect(),
            limits: Limits {
                wall_s: 60,
                cpus: 2,
                memory: "2G".to_owned(),
            },
        }
    }

    fn probe(status: &Status<'_>) -> Probe {
        serde_json::from_str(&serde_json::to_string(status).expect("status json"))
            .expect("a readable status")
    }

    fn status<'a>(usage: Option<Usage>, verify: &'a [Step]) -> Status<'a> {
        Status {
            phase: Phase::Snapshot,
            task: "a-task",
            repo: "/code/a-repo".to_owned(),
            base: "abc123",
            image: ImageId {
                reference: "agent:local".to_owned(),
                digest: "sha256:0".to_owned(),
            },
            verify_image: ImageId {
                reference: "agent:local".to_owned(),
                digest: "sha256:0".to_owned(),
            },
            model: "a/model",
            container: None,
            session: None,
            started_at: "2026-01-01T00:00:00Z",
            updated_at: "2026-01-01T00:00:00Z".to_owned(),
            verify,
            agent_exit: None,
            usage,
        }
    }

    #[test]
    fn a_stamp_is_the_boards_utc_format() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(stamp(1_700_000_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(stamp(1_709_164_800_000), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn a_run_with_no_usage_events_reports_null_not_zero() {
        let empty = stream::Facts::default();
        assert!(Usage::of(&empty).is_none());

        let spent = Usage::of(&stream::Facts {
            model_calls: 2,
            input_tokens: 300,
            output_tokens: 15,
            cached_input_tokens: 240,
            cost: 0.02,
            ..stream::Facts::default()
        })
        .expect("two calls");
        assert_eq!(spent.model_calls, 2);
        assert_eq!(spent.cost_usd, 0.02);

        let empty_status = status(None, &[]);
        let empty_view = probe(&empty_status);
        assert_eq!(empty_view.phase, "snapshot");
        assert_eq!(empty_view.task, "a-task");
        assert!(empty_view.usage.is_none());
        assert!(empty_view.container.is_none());
        assert!(empty_view.session.is_none());
        assert!(empty_view.agent_exit.is_none());

        let spent_status = status(Some(spent), &[]);
        let spent_view = probe(&spent_status);
        let usage = spent_view.usage.expect("the spend is recorded");
        assert_eq!(usage.model_calls, 2);
        assert_eq!(usage.cost_usd, 0.02);
    }

    #[test]
    fn the_verify_plan_is_seeded_pending_and_indexed_from_one() {
        let task = task("a-task", &["cargo test", "cargo fmt --check"]);
        let steps = steps_of(&task);
        let status = status(None, &steps);
        let view = probe(&status);
        assert_eq!(view.verify.len(), 2);
        assert_eq!(view.verify[0].index, 1);
        assert_eq!(view.verify[0].status, "pending");
        assert_eq!(view.verify[1].index, 2);
        assert_eq!(view.verify[1].status, "pending");
    }

    #[test]
    fn a_task_without_a_verify_image_uses_the_agents() {
        let task = task("a-task", &["true"]);
        assert_eq!(task.verify_image(), "agent:local");
    }

    #[test]
    fn a_task_with_no_verify_commands_is_refused() {
        let error = validate(&task("a-task", &[])).expect_err("no verify plan");
        assert!(error.to_string().contains("not hands-off"));
    }

    #[test]
    fn a_broken_task_is_named_by_what_parses_or_the_file() {
        assert_eq!(
            task_name(
                r#"{"name":"a-task","verify":"not-an-array"}"#,
                Path::new("/x/y.json")
            ),
            "a-task"
        );
        assert_eq!(task_name("not json", Path::new("/x/a-task.json")), "a-task");
    }

    #[test]
    fn a_task_that_never_parsed_still_leaves_a_failed_status() {
        let dir = std::env::temp_dir().join(format!("rig-eval-failure-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("a directory");
        write_failure(&dir, "a-task").expect("a status");
        let text = fs::read_to_string(dir.join("status.json")).expect("the status");
        let view: Probe = serde_json::from_str(&text).expect("a readable status");
        assert_eq!(view.phase, "failed");
        assert_eq!(view.task, "a-task");
        assert!(view.verify.is_empty());
        assert!(view.usage.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_output_directory_inside_the_checkout_is_refused() {
        let base = std::env::temp_dir().join(format!("rig-eval-task-{}", std::process::id()));
        let repo = base.join("repo");
        let inside = repo.join("out");
        fs::create_dir_all(&inside).expect("a directory");
        assert!(refuse_overlap(&repo, &inside).is_err());
        let elsewhere = base.join("out");
        fs::create_dir_all(&elsewhere).expect("a directory");
        assert!(refuse_overlap(&repo, &elsewhere).is_ok());
        let _ = fs::remove_dir_all(&base);
    }
}
