//! `xtask visual`: the screenshot tests of the real window. Every scenario of
//! `tools/visual/scenarios` runs in its own Arro, with a fresh copy of the project of
//! `tools/visual/project` and a fresh state folder whose settings come from
//! `tools/visual/settings.json`. Its `shot:NAME` steps write pictures of the window; each
//! picture is compared with the accepted one of the same name, and `report.html` shows
//! the accepted picture, the new one and their difference side by side.
//!
//! The pictures live under the folder of `--dir` (`target/visual` by default):
//! `baseline/` holds the accepted ones, `current/` and `diff/` the ones of the last run,
//! `work/` the projects, the state folders and the logs. `--accept` takes the pictures of
//! the run as the new accepted ones.

use std::fmt::Write as _;
use std::fs;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::Result;

/// A channel of a pixel may move this much before the pixel counts as changed: the
/// smoothing of the text drifts by a step or two between runs.
const CHANNEL_SLACK: u8 = 24;
/// The longest a scenario may run before its Arro is stopped.
const SCENARIO_LIMIT: Duration = Duration::from_secs(180);

struct Options {
    accept: bool,
    only: Vec<String>,
    arro: Option<PathBuf>,
    near: Option<String>,
    dir: PathBuf,
    max_pixels: u64,
    jobs: usize,
}

fn parse(root: &Path, args: &[&str]) -> Result<Options> {
    let mut options = Options {
        accept: false,
        only: Vec::new(),
        arro: None,
        near: std::env::var("ARRO_VISUAL_NEAR").ok(),
        dir: root.join("target").join("visual"),
        max_pixels: 50,
        jobs: 3,
    };
    let mut args = args.iter();
    while let Some(&arg) = args.next() {
        let mut value = |name: &str| {
            args.next()
                .copied()
                .ok_or_else(|| format!("{name} takes a value"))
        };
        match arg {
            "--accept" => options.accept = true,
            "--only" => options
                .only
                .extend(value("--only")?.split(',').map(str::to_owned)),
            "--arro" => options.arro = Some(value("--arro")?.into()),
            "--near" => options.near = Some(value("--near")?.to_owned()),
            "--dir" => options.dir = value("--dir")?.into(),
            "--max-pixels" => options.max_pixels = value("--max-pixels")?.parse()?,
            "--jobs" => options.jobs = value("--jobs")?.parse::<usize>()?.max(1),
            other => return Err(format!("visual: unknown argument `{other}`").into()),
        }
    }
    Ok(options)
}

/// What one scenario left: whether its checks passed, and its log.
struct Run {
    name: String,
    passed: bool,
    note: String,
}

/// How one picture compares with the accepted one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Same,
    Changed,
    New,
    Missing,
    Resized,
}

/// The box around the changed pixels: left, top, right, bottom.
type Area = (u32, u32, u32, u32);

struct Shot {
    scenario: String,
    file: String,
    verdict: Verdict,
    changed: u64,
    total: u64,
    /// The box around the changed pixels: left, top, right, bottom.
    area: Option<Area>,
}

pub fn run(root: &Path, args: &[&str]) -> Result {
    let options = parse(root, args)?;
    let arro = match &options.arro {
        Some(arro) => arro.clone(),
        None => build_arro(root)?,
    };
    let scenarios = scenarios(root, &options.only)?;
    if scenarios.is_empty() {
        return Err("visual: no scenario to run".into());
    }
    fs::create_dir_all(&options.dir)?;
    let dir = plain_path(&fs::canonicalize(&options.dir)?);

    let started = Instant::now();
    let runs = Mutex::new(Vec::new());
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..options.jobs.min(scenarios.len()) {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::SeqCst);
                    let Some(script) = scenarios.get(index) else {
                        break;
                    };
                    let run = run_scenario(root, &dir, &arro, script, options.near.as_deref());
                    let run = run.unwrap_or_else(|error| Run {
                        name: scenario_name(script),
                        passed: false,
                        note: error.to_string(),
                    });
                    println!(
                        "{} {} {}",
                        if run.passed { "ran " } else { "FAIL" },
                        run.name,
                        run.note
                    );
                    runs.lock().unwrap().push(run);
                }
            });
        }
    });
    let mut runs = runs.into_inner().unwrap();
    runs.sort_by(|a, b| a.name.cmp(&b.name));

    let mut shots = Vec::new();
    for run in &runs {
        shots.extend(compare_scenario(&dir, &run.name)?);
    }
    if options.accept {
        for run in &runs {
            accept(&dir, &run.name)?;
        }
    }
    write_report(&dir, &runs, &shots, options.accept)?;

    let failed_runs = runs.iter().filter(|run| !run.passed).count();
    let changed: Vec<&Shot> = shots
        .iter()
        .filter(|shot| shot.verdict != Verdict::Same && !within(shot, options.max_pixels))
        .collect();
    for shot in &changed {
        println!(
            "{:8} {}/{} {}",
            verdict_word(shot.verdict),
            shot.scenario,
            shot.file,
            describe(shot)
        );
    }
    println!(
        "visual: {} scenarios, {} pictures, {} differ, {} runs failed, in {:.0?}; report {}",
        runs.len(),
        shots.len(),
        changed.len(),
        failed_runs,
        started.elapsed(),
        dir.join("report.html").display()
    );
    if options.accept {
        println!("visual: the pictures of this run are the accepted ones now");
        return if failed_runs == 0 {
            Ok(())
        } else {
            Err("visual: some scenarios failed their checks".into())
        };
    }
    if failed_runs > 0 || !changed.is_empty() {
        return Err("visual: the window differs from the accepted pictures".into());
    }
    Ok(())
}

/// Builds the debug Arro of this checkout and answers where it is.
fn build_arro(root: &Path) -> Result<PathBuf> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let status = Command::new(cargo)
        .args(["build", "-q", "-p", "ide"])
        .current_dir(root)
        .status()?;
    if !status.success() {
        return Err("visual: the build of Arro failed".into());
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let name = if cfg!(windows) { "arro.exe" } else { "arro" };
    Ok(target.join("debug").join(name))
}

/// The scenario files, sorted by name, or the ones `--only` names.
fn scenarios(root: &Path, only: &[String]) -> Result<Vec<PathBuf>> {
    let folder = root.join("tools").join("visual").join("scenarios");
    let mut found = Vec::new();
    for entry in fs::read_dir(&folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "script")
            && (only.is_empty() || only.contains(&scenario_name(&path)))
        {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

fn scenario_name(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Runs one scenario in a fresh project and state folder and leaves its pictures in
/// `current/NAME`.
fn run_scenario(
    root: &Path,
    dir: &Path,
    arro: &Path,
    script: &Path,
    near: Option<&str>,
) -> Result<Run> {
    let name = scenario_name(script);
    let work = dir.join("work").join(&name);
    remove(&work)?;
    let project = work.join("project");
    copy_tree(&root.join("tools").join("visual").join("project"), &project)?;
    let project = plain_path(&fs::canonicalize(&project)?);
    let state = work.join("state");
    fs::create_dir_all(&state)?;
    fs::copy(
        root.join("tools").join("visual").join("settings.json"),
        state.join("settings.json"),
    )?;
    fs::write(
        state.join("trusted-projects.txt"),
        format!("{}\n", project.display()),
    )?;
    let shots = dir.join("current").join(&name);
    remove(&shots)?;
    fs::create_dir_all(&shots)?;

    let log = fs::File::create(work.join("log.txt"))?;
    let mut command = Command::new(arro);
    command
        .arg("--new-instance")
        .arg("--state-dir")
        .arg(&state)
        .arg("--script-file")
        .arg(fs::canonicalize(script)?);
    if let Some(near) = near {
        command.arg("--near").arg(near);
    }
    let mut child = command
        .arg(&project)
        .env("ARRO_SHOT_DIR", &shots)
        .env("ARRO_NO_UPDATE_CHECK", "1")
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if started.elapsed() > SCENARIO_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(100));
    };
    let note = match status {
        Some(status) if status.success() => format!("in {:.1?}", started.elapsed()),
        Some(status) => format!("exit {status}, see {}", work.join("log.txt").display()),
        None => format!(
            "stopped after {SCENARIO_LIMIT:?}, see {}",
            work.join("log.txt").display()
        ),
    };
    Ok(Run {
        name,
        passed: status.is_some_and(|status| status.success()),
        note,
    })
}

/// A path without the `\\?\` prefix canonicalize gives on Windows, the way a user types
/// it.
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned())
}

fn remove(path: &Path) -> Result {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn copy_tree(from: &Path, to: &Path) -> Result {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// The pictures of one scenario next to the accepted ones.
fn compare_scenario(dir: &Path, name: &str) -> Result<Vec<Shot>> {
    let current = dir.join("current").join(name);
    let baseline = dir.join("baseline").join(name);
    let diff = dir.join("diff").join(name);
    remove(&diff)?;
    fs::create_dir_all(&diff)?;
    let mut files = png_files(&current)?;
    for file in png_files(&baseline)? {
        if !files.contains(&file) {
            files.push(file);
        }
    }
    files.sort();
    let mut shots = Vec::new();
    for file in files {
        let shot = |verdict, changed, total, area| Shot {
            scenario: name.to_owned(),
            file: file.clone(),
            verdict,
            changed,
            total,
            area,
        };
        let (new_path, old_path) = (current.join(&file), baseline.join(&file));
        if !new_path.exists() {
            shots.push(shot(Verdict::Missing, 0, 0, None));
            continue;
        }
        if !old_path.exists() {
            shots.push(shot(Verdict::New, 0, 0, None));
            continue;
        }
        let new = read_png(&new_path)?;
        let old = read_png(&old_path)?;
        if (new.width, new.height) != (old.width, old.height) {
            shots.push(shot(Verdict::Resized, 0, 0, None));
            continue;
        }
        let (changed, area, picture) = difference(&old, &new);
        let total = u64::from(new.width) * u64::from(new.height);
        if changed > 0 {
            write_png(&diff.join(&file), &picture)?;
        }
        let verdict = if changed == 0 {
            Verdict::Same
        } else {
            Verdict::Changed
        };
        shots.push(shot(verdict, changed, total, area));
    }
    Ok(shots)
}

fn png_files(folder: &Path) -> Result<Vec<String>> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Ok(Vec::new());
    };
    let mut files = Vec::new();
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name.ends_with(".png") {
            files.push(name);
        }
    }
    Ok(files)
}

/// The pictures of the run become the accepted ones of the scenario; a picture the
/// scenario no longer takes goes away.
fn accept(dir: &Path, name: &str) -> Result {
    let baseline = dir.join("baseline").join(name);
    remove(&baseline)?;
    fs::create_dir_all(&baseline)?;
    for file in png_files(&dir.join("current").join(name))? {
        fs::copy(
            dir.join("current").join(name).join(&file),
            baseline.join(&file),
        )?;
    }
    Ok(())
}

/// Pixels in rows, four bytes a pixel: red, green, blue, alpha.
struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn read_png(path: &Path) -> Result<Picture> {
    let mut decoder = png::Decoder::new(std::io::BufReader::new(fs::File::open(path)?));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info()?;
    let mut buffer = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or("visual: picture too large")?
    ];
    let info = reader.next_frame(&mut buffer)?;
    buffer.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(format!("visual: {} is not an 8-bit RGBA picture", path.display()).into());
    }
    Ok(Picture {
        width: info.width,
        height: info.height,
        rgba: buffer,
    })
}

fn write_png(path: &Path, picture: &Picture) -> Result {
    let file = BufWriter::new(fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, picture.width, picture.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&picture.rgba)?;
    writer.finish()?;
    Ok(())
}

/// The number of changed pixels, the box around them and a picture of the change: the
/// changed pixels in red over a faded copy of the new picture.
fn difference(old: &Picture, new: &Picture) -> (u64, Option<Area>, Picture) {
    let mut changed = 0u64;
    let mut area: Option<Area> = None;
    let mut rgba = Vec::with_capacity(new.rgba.len());
    let pixels = old
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(new.rgba.as_chunks::<4>().0);
    for (index, (a, b)) in pixels.enumerate() {
        let moved = a
            .iter()
            .zip(b)
            .take(3)
            .any(|(x, y)| x.abs_diff(*y) > CHANNEL_SLACK);
        if moved {
            changed += 1;
            let (x, y) = ((index as u32) % new.width, (index as u32) / new.width);
            area = Some(match area {
                None => (x, y, x, y),
                Some((left, top, right, bottom)) => {
                    (left.min(x), top.min(y), right.max(x), bottom.max(y))
                }
            });
            rgba.extend_from_slice(&[255, 0, 64, 255]);
        } else {
            let gray = (u16::from(b[0]) + u16::from(b[1]) + u16::from(b[2])) / 3;
            let faded = (gray / 4 + 160) as u8;
            rgba.extend_from_slice(&[faded, faded, faded, 255]);
        }
    }
    let picture = Picture {
        width: new.width,
        height: new.height,
        rgba,
    };
    (changed, area, picture)
}

fn within(shot: &Shot, max_pixels: u64) -> bool {
    shot.verdict == Verdict::Changed && shot.changed <= max_pixels
}

fn verdict_word(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Same => "same",
        Verdict::Changed => "changed",
        Verdict::New => "new",
        Verdict::Missing => "missing",
        Verdict::Resized => "resized",
    }
}

fn describe(shot: &Shot) -> String {
    match (shot.verdict, shot.area) {
        (Verdict::Changed, Some((left, top, right, bottom))) => format!(
            "{} pixels ({:.3}%) in {}x{} at {left},{top}",
            shot.changed,
            shot.changed as f64 * 100.0 / shot.total.max(1) as f64,
            right - left + 1,
            bottom - top + 1
        ),
        (Verdict::New, _) => "no accepted picture yet".to_owned(),
        (Verdict::Missing, _) => "the run took no such picture".to_owned(),
        (Verdict::Resized, _) => "the size differs from the accepted picture".to_owned(),
        _ => String::new(),
    }
}

fn write_report(dir: &Path, runs: &[Run], shots: &[Shot], accepted: bool) -> Result {
    let mut html = String::from(
        "<!doctype html><meta charset=utf-8><title>Arro visual</title><style>\
         body{font:14px system-ui;margin:16px;background:#1e1f22;color:#dfe1e5}\
         h2{font-size:15px;margin:24px 0 8px}.row{display:grid;grid-template-columns:repeat(3,1fr);gap:8px}\
         img{width:100%;border:1px solid #43454a}a{color:#6ea2f7}.bad{color:#f75464}.ok{color:#5fb865}\
         .cap{font-size:12px;color:#9da0a8;margin:4px 0}</style>",
    );
    let _ = write!(
        html,
        "<h1>Arro visual</h1><p>{} scenarios, {} pictures{}</p><ul>",
        runs.len(),
        shots.len(),
        if accepted { ", accepted" } else { "" }
    );
    for run in runs {
        let class = if run.passed { "ok" } else { "bad" };
        let _ = write!(
            html,
            "<li class={class}>{} {}</li>",
            escape(&run.name),
            escape(&run.note)
        );
    }
    html.push_str("</ul>");
    let mut ordered: Vec<&Shot> = shots.iter().collect();
    ordered.sort_by_key(|shot| (shot.verdict == Verdict::Same, shot.scenario.clone()));
    for shot in ordered {
        let path = |kind: &str| format!("{kind}/{}/{}", shot.scenario, shot.file);
        let class = if shot.verdict == Verdict::Same {
            "ok"
        } else {
            "bad"
        };
        let _ = write!(
            html,
            "<h2 class={class}>{}/{} — {} {}</h2><div class=row>",
            escape(&shot.scenario),
            escape(&shot.file),
            verdict_word(shot.verdict),
            escape(&describe(shot))
        );
        for (kind, label) in [
            ("baseline", "accepted"),
            ("current", "this run"),
            ("diff", "difference"),
        ] {
            let exists = dir.join(path(kind)).exists();
            let _ = write!(html, "<div><div class=cap>{label}</div>");
            if exists {
                let _ = write!(
                    html,
                    "<a href=\"{0}\"><img loading=lazy src=\"{0}\"></a>",
                    path(kind)
                );
            }
            html.push_str("</div>");
        }
        html.push_str("</div>");
    }
    let mut file = fs::File::create(dir.join("report.html"))?;
    file.write_all(html.as_bytes())?;
    Ok(())
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(pixels: &[[u8; 4]], width: u32) -> Picture {
        Picture {
            width,
            height: pixels.len() as u32 / width,
            rgba: pixels.concat(),
        }
    }

    #[test]
    fn a_small_drift_of_a_channel_is_no_change_and_a_real_one_is_boxed() {
        let old = picture(&[[10, 10, 10, 255]; 6], 3);
        let mut pixels = [[10, 10, 10, 255]; 6];
        pixels[0] = [20, 10, 10, 255];
        pixels[5] = [200, 10, 10, 255];
        pixels[4] = [10, 200, 10, 255];
        let new = picture(&pixels, 3);
        let (changed, area, diff) = difference(&old, &new);
        assert_eq!(changed, 2, "the drift of 10 is under the slack");
        assert_eq!(area, Some((1, 1, 2, 1)));
        assert_eq!(&diff.rgba[20..24], &[255, 0, 64, 255]);
    }

    #[test]
    fn a_picture_survives_the_trip_through_a_file() {
        let dir = std::env::temp_dir().join(format!("xtask-visual-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("one.png");
        let original = picture(&[[1, 2, 3, 255], [4, 5, 6, 255]], 2);
        write_png(&path, &original).unwrap();
        let back = read_png(&path).unwrap();
        assert_eq!((back.width, back.height), (2, 1));
        assert_eq!(back.rgba, original.rgba);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_arguments_set_the_options() {
        let root = Path::new("repo");
        let options = parse(
            root,
            &[
                "--accept",
                "--only",
                "menus,settings",
                "--near",
                "3800,700",
                "--jobs",
                "2",
            ],
        )
        .unwrap();
        assert!(options.accept);
        assert_eq!(options.only, ["menus", "settings"]);
        assert_eq!(options.near.as_deref(), Some("3800,700"));
        assert_eq!(options.jobs, 2);
        assert!(parse(root, &["--bogus"]).is_err());
    }
}
