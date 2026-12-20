//! Native Linux builds of a game through Switch2Recomp (SwitchRecomp by MZ Labs, AGPL v3), a separate program
//! installed in ~/.local/share/switch2-studio/Switch2Recomp. The studio only runs it: none of its code is in here.
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::Duration,
};

type Res<T> = Result<T, String>;

pub fn tools() -> PathBuf {
    dirs_next::data_dir().unwrap_or_default().join("switch2-studio/Switch2Recomp")
}
fn runtime() -> PathBuf {
    tools().join("bin/runtime_linux_x11")
}
/// the installed Switch2Recomp's version, or why it can't be used
pub fn tool_status() -> Res<String> {
    if cfg!(windows) {
        return Err("Playing games natively works only in the Linux version of the studio for now. Decompiling works on Windows too.".into());
    }
    let t = tools();
    if !t.join("switchrecomp.py").is_file() {
        return Err(format!("Switch2Recomp is not installed in {}", t.display()));
    }
    if !runtime().is_file() {
        return Err(format!(
            "Switch2Recomp has no Linux runtime yet. In {} run: python3 switchrecomp.py --build-runtime --target linux --backend x11 --cc gcc",
            t.display()
        ));
    }
    let log = fs::read_to_string(t.join("CHANGELOG.txt")).unwrap_or_default();
    let version = log.lines().find_map(|l| l.strip_prefix("Switch2Recomp ")).and_then(|l| l.split_whitespace().next()).unwrap_or("?");
    Ok(format!("Switch2Recomp {version}{}", if log.starts_with("Unreleased (local)") { " + local fixes" } else { "" }))
}

/// Path of the dump an extracted ExeFS came from, kept next to the exefs/ folder: its RomFS is read from there
pub fn remember_dump(exefs: &Path, dump: &Path) {
    if let (Some(p), Ok(d)) = (exefs.parent(), crate::plat::real(&dump)) {
        let _ = fs::write(p.join("dump.path"), d.to_string_lossy().as_bytes());
    }
}

/// A dump's code, decrypted with the user's keys; the folder with exefs/ in it
pub fn unpack(dump: &Path, keys_path: &str, out: &Path, job: &Job) -> Res<PathBuf> {
    job.stage("Decrypting the game's code from the dump", 0.0);
    let keys = crate::nx_container::find_keys(keys_path)
        .ok_or("prod.keys not found: set its location in Settings (your own keys, dumped from your Switch 2)")?;
    let x = crate::nx_container::extract_exefs(dump, &crate::nx_container::Keys::load(&keys)?, out)
        .map_err(|e| format!("Could not read {}: {e}", dump.file_name().unwrap_or_default().to_string_lossy()))?;
    if job.cancel.load(Relaxed) {
        return Err("Stopped.".into());
    }
    remember_dump(&x.exefs_dir, dump);
    Ok(x.exefs_dir.parent().unwrap_or(&x.exefs_dir).to_owned())
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renderer {
    #[default]
    Default,
    OpenGL,
    Vulkan,
    Eden,
}
impl Renderer {
    pub const ALL: [Self; 4] = [Self::Default, Self::OpenGL, Self::Vulkan, Self::Eden];
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Game's own setting",
            Self::OpenGL => "OpenGL",
            Self::Vulkan => "Vulkan (NVN)",
            Self::Eden => "Vulkan (Eden)",
        }
    }
    fn key(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::OpenGL => Some("opengl"),
            Self::Vulkan => Some("vulkan"),
            Self::Eden => Some("eden"),
        }
    }
}

#[derive(Default, Clone)]
pub struct Options {
    pub renderer: Renderer,
    pub fullscreen: bool,
    /// compile with -O0: much sooner done, slower game
    pub quick: bool,
    /// passed to the game as they are (command line)
    pub extra: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Game {
    /// the exefs folder, or a homebrew .nro
    pub input: PathBuf,
    pub out: PathBuf,
    pub name: String,
    romfs: Option<PathBuf>,
    dump: Option<PathBuf>,
}

impl Game {
    pub fn new(input: &Path, projects: &Path) -> Res<Self> {
        let path = crate::plat::real(&input).map_err(|e| format!("{}: {e}", input.display()))?;
        let nro = path.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("nro"));
        let input = if nro {
            path
        } else {
            [path.join("exefs"), path.join("ExeFS"), path]
                .into_iter()
                .find(|p| p.join("main").is_file())
                .ok_or("A native build needs the whole game: a .xci / .nsp, a folder with exefs/main, or a homebrew .nro.")?
        };
        let root = if !nro && input.file_name().is_some_and(|n| n.eq_ignore_ascii_case("exefs")) {
            input.parent().unwrap_or(&input).to_owned()
        } else {
            input.clone()
        };
        let label = root.file_stem().filter(|_| nro).or(root.file_name()).ok_or("Invalid game folder")?.to_string_lossy().into_owned();
        let name = label.split("__").next().unwrap_or(&label).replace('_', " ");
        // two folders may have the same name
        let id = hex::encode(&Sha256::digest(input.as_os_str().as_encoded_bytes())[..6]);
        let short: String = label.chars().take(48).collect();
        let romfs = ["romfs", "RomFS"].iter().map(|n| root.join(n)).find(|p| !nro && p.is_dir());
        let dump = fs::read_to_string(root.join("dump.path")).ok().map(PathBuf::from).filter(|p| !nro && p.is_file());
        Ok(Self { out: projects.join("Native").join(format!("{short}-{id}")), input, name, romfs, dump })
    }

    pub fn exe(&self) -> PathBuf {
        self.out.join("Game")
    }
    fn data(&self) -> PathBuf {
        self.out.join("Game_data/romfs")
    }
    pub fn data_source(&self) -> String {
        if self.input.is_file() {
            "inside the .nro".into()
        } else if let Some(p) = &self.romfs {
            p.display().to_string()
        } else if self.data().is_dir() {
            "already extracted".into()
        } else if let Some(p) = &self.dump {
            format!("decrypted from {}", p.file_name().unwrap_or_default().to_string_lossy())
        } else {
            "not found: open the .xci / .nsp, or put romfs/ next to exefs/".into()
        }
    }
    /// the data is there without a dump to decrypt
    pub fn data_ready(&self) -> bool {
        self.input.is_file() || self.romfs.is_some() || self.data().is_dir()
    }
    fn has_data(&self) -> bool {
        self.data_ready() || self.dump.is_some()
    }
    /// why this game can't be built, if it can't
    pub fn problem(&self) -> Option<String> {
        if self.input.is_dir() {
            let mut h = [0u8; 4];
            if fs::File::open(self.input.join("main")).and_then(|mut f| f.read_exact(&mut h)).is_err() || &h != b"NSO0" {
                return Some("exefs/main is not an NSO.".into());
            }
            if crate::nso_parser::parse_npdm(&self.input.join("main.npdm")).is_ok_and(|n| !n.is_64bit) {
                return Some("32-bit games are not supported by Switch2Recomp.".into());
            }
        }
        (!self.has_data()).then(|| "The game's data (RomFS) is missing: open the .xci / .nsp, or put romfs/ next to exefs/.".into())
    }
    /// What the built code depends on: the game's code and the parts of Switch2Recomp that end up in it
    fn stamp(&self) -> String {
        let t = tools();
        let mut files: Vec<PathBuf> =
            ["runtime/cpu.h", "runtime/cpu_helpers.c", "codegen.py", "a64.py", "nxloader.py"].iter().map(|f| t.join(f)).collect();
        if self.input.is_file() {
            files.push(self.input.clone());
        } else {
            let mut mods: Vec<_> = fs::read_dir(&self.input).into_iter().flatten().flatten().map(|e| e.path()).collect();
            mods.sort();
            files.extend(mods);
        }
        let mut h = Sha256::new();
        for f in files {
            h.update(f.as_os_str().as_encoded_bytes());
            h.update(fs::read(&f).unwrap_or_default());
        }
        hex::encode(h.finalize())
    }
    /// built, with this game code and this Switch2Recomp (reads the files: not for every frame)
    pub fn ready(&self) -> bool {
        self.exe().is_file()
            && self.out.join("Game_code.so").is_file()
            && (self.input.is_file() || self.data().is_dir())
            && fs::read_to_string(self.out.join("build.stamp")).is_ok_and(|s| s == self.stamp())
    }

    fn lock(&self) -> Res<fs::File> {
        fs::create_dir_all(&self.out).map_err(|e| e.to_string())?;
        let f = fs::File::create(self.out.join(".studio.lock")).map_err(|e| e.to_string())?;
        f.try_lock().map_err(|_| "This game is already being built or running.".to_string())?;
        Ok(f)
    }

    /// the folder given to the recompiler: links to the ExeFS and the RomFS. A dump's RomFS is decrypted straight into
    /// the build's data folder, so there is one copy of it on the disk
    fn prepare(&self, job: &Job) -> Res<PathBuf> {
        if self.input.is_file() {
            return Ok(self.input.clone());
        }
        let romfs = match (&self.romfs, &self.dump) {
            (Some(p), _) => p.clone(),
            (None, dump) => {
                if !self.data().is_dir() {
                    self.extract(dump.as_ref().ok_or("The game's data (RomFS) is missing.")?, job)?;
                }
                self.data()
            }
        };
        let dir = self.out.join("input");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        for (name, target) in [("exefs", &self.input), ("romfs", &romfs)] {
            let link = dir.join(name);
            if link.is_symlink() {
                fs::remove_file(&link).map_err(|e| e.to_string())?;
            }
            link_to(target, &link).map_err(|e| format!("{}: {e}", link.display()))?;
        }
        Ok(dir)
    }

    fn extract(&self, dump: &Path, job: &Job) -> Res<()> {
        job.stage("Reading the game's data from the dump", 0.0);
        let p = &job.extract;
        let img = crate::romfs::Image::open(dump, p).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        let free = rustix::fs::statvfs(&self.out).map(|s| s.f_bavail * s.f_frsize).unwrap_or(u64::MAX);
        #[cfg(not(unix))]
        let free = u64::MAX;
        if img.bytes > free {
            return Err(format!("The game's data needs {:.1} GB and {:.1} GB are free.", img.bytes as f64 / 1e9, free as f64 / 1e9));
        }
        std::thread::scope(|s| {
            let h = s.spawn(|| img.extract(&self.data(), p));
            while !h.is_finished() {
                let n = p.bytes.load(Relaxed);
                job.stage(&format!("Decrypting the game's data: {:.1} of {:.1} GB", n as f64 / 1e9, img.bytes as f64 / 1e9), n as f32 / img.bytes.max(1) as f32);
                std::thread::sleep(Duration::from_millis(100));
            }
            h.join().unwrap_or_else(|_| Err(std::io::Error::other("the extractor crashed"))).map_err(|e| e.to_string())
        })
    }

    pub fn build(&self, opt: &Options, job: &Job) -> Res<String> {
        if cfg!(windows) {
            return Err("Playing games natively works only in the Linux version of the studio for now. Decompiling works on Windows too.".into());
        }
        tool_status()?;
        if let Some(p) = self.problem() {
            return Err(p);
        }
        let lock = self.lock()?;
        let input = self.prepare(job)?;
        let _ = fs::remove_file(self.out.join("build.stamp"));
        let stamp = self.stamp();
        job.stage("Analyzing the game's code", 0.0);
        let cc = if in_path("clang") { "clang" } else { "gcc" };
        // a few threads are left for the desktop
        let jobs = std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(4).clamp(2, 12);
        let mut cmd = crate::plat::cmd(crate::plat::PYTHON);
        cmd.arg("-u").arg(tools().join("switchrecomp.py")).arg(input);
        cmd.args(["--target", "linux", "--backend", "x11", "--cc", cc, "-o", "Game", "-O", if opt.quick { "0" } else { "2" }]);
        cmd.arg("--jobs").arg(jobs.to_string()).arg("--outdir").arg(&self.out).env_remove("SWR_CFLAGS");
        let log = self.out.join("build.log");
        let ok = run(cmd, &self.out, &log, lock, job, |line| {
            if let Some((what, n, d)) = phase(line) {
                job.stage(&format!("{what}: {n} of {d}"), n as f32 / d as f32);
            } else if line.starts_with("Copying romfs") {
                job.stage("Copying the game's data", 0.0);
            } else if line.starts_with("Linking") {
                job.stage("Linking", 1.0);
            }
        })?;
        if !ok || !self.exe().is_file() || !self.out.join("Game_code.so").is_file() {
            return Err(format!("The build failed: {}\nFull log: {}", tail(&log, 3).replace('\n', " / "), log.display()));
        }
        fs::write(self.out.join("build.stamp"), stamp).map_err(|e| e.to_string())?;
        Ok(format!("{} is built.", self.name))
    }

    pub fn play(&self, opt: &Options, job: &Job) -> Res<String> {
        if cfg!(windows) {
            return Err("Playing games natively works only in the Linux version of the studio for now. Decompiling works on Windows too.".into());
        }
        let lock = self.lock()?;
        self.refresh_runtime()?;
        let mut cmd = crate::plat::cmd(self.exe());
        if let Some(r) = opt.renderer.key() {
            cmd.arg(format!("--renderer={r}"));
        }
        if opt.fullscreen {
            cmd.arg("--fullscreen=1");
        }
        cmd.args(&opt.extra);
        // renderer=vulkan translates shaders while the game runs, with a script and a .NET runtime of Switch2Recomp's
        let script = tools().join("tools/nxshader/nxs_live.py");
        if script.is_file() {
            cmd.env("SWR_NXS_SCRIPT", script);
        }
        let dotnet = tools().join("dotnet");
        if dotnet.join("dotnet").is_file() {
            let path = std::env::var_os("PATH").unwrap_or_default();
            if let Ok(p) = std::env::join_paths(std::iter::once(dotnet.clone()).chain(std::env::split_paths(&path))) {
                cmd.env("PATH", p).env("DOTNET_ROOT", dotnet);
            }
        }
        job.stage("The game is running", 1.0);
        let log = self.out.join("play.log");
        if run(cmd, &self.out, &log, lock, job, |_| {})? {
            Ok(format!("{} closed.", self.name))
        } else {
            Err(format!("{} stopped with an error: {}\nFull log: {}", self.name, tail(&log, 2).replace('\n', " / "), log.display()))
        }
    }

    /// Game is a copy of Switch2Recomp's runtime (the game's code is in Game_code.so): use the installed one if it's
    /// another version
    fn refresh_runtime(&self) -> Res<()> {
        let (Ok(new), Ok(old)) = (fs::read(runtime()), fs::read(self.exe())) else { return Err("Build this game first.".into()) };
        if new != old {
            let tmp = self.out.join(".Game.new");
            fs::copy(runtime(), &tmp).and_then(|_| fs::rename(&tmp, self.exe())).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

/// Work going on in its own thread, watched by the window
#[derive(Default)]
pub struct Job {
    cancel: AtomicBool,
    extract: crate::romfs::Progress,
    state: Mutex<(String, f32)>,
    result: Mutex<Option<Res<String>>>,
}
impl Job {
    pub fn start(work: impl FnOnce(&Job) -> Res<String> + Send + 'static) -> Arc<Self> {
        let job = Arc::new(Self::default());
        let j = job.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&j))).unwrap_or_else(|_| Err("Internal error in the build.".into()));
            *j.result.lock().unwrap() = Some(r);
        });
        job
    }
    fn stage(&self, text: &str, part: f32) {
        *self.state.lock().unwrap() = (text.to_owned(), part);
    }
    pub fn state(&self) -> (String, f32) {
        self.state.lock().unwrap().clone()
    }
    pub fn stop(&self) {
        self.cancel.store(true, Relaxed);
        self.extract.cancel.store(true, Relaxed);
    }
    pub fn result(&self) -> Option<Res<String>> {
        self.result.lock().unwrap().take()
    }
}

/// Runs a program in its own process group with its output in `log`; true if it ended well. It inherits the lock as its
/// stdin, so the game's folder stays taken even when the studio is closed before it
fn run(mut cmd: Command, dir: &Path, log: &Path, lock: fs::File, job: &Job, mut line: impl FnMut(&str)) -> Res<bool> {
    let out = fs::File::create(log).map_err(|e| e.to_string())?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .current_dir(dir)
        .stdin(lock)
        .stdout(out)
        .stderr(err)
        .spawn()
        .map_err(|e| format!("{}: {e}", cmd.get_program().to_string_lossy()))?;
    #[cfg(unix)]
    let group = rustix::process::Pid::from_child(&child);
    let mut stopping: Option<std::time::Instant> = None;
    loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            return if stopping.is_some() { Err("Stopped.".into()) } else { Ok(s.success()) };
        }
        if job.cancel.load(Relaxed) {
            #[cfg(unix)]
            {
                use rustix::process::{kill_process_group, Signal};
                let since = *stopping.get_or_insert_with(|| {
                    let _ = kill_process_group(group, Signal::TERM);
                    std::time::Instant::now()
                });
                if since.elapsed() > Duration::from_secs(5) {
                    let _ = kill_process_group(group, Signal::KILL);
                }
            }
            #[cfg(not(unix))]
            {
                stopping.get_or_insert_with(std::time::Instant::now);
                let _ = child.kill();
            }
        } else if let Some(l) = tail(log, 1).lines().last() {
            line(l.trim());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

fn link_to(target: &Path, link: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link);
    #[cfg(not(unix))]
    {
        let _ = (target, link);
        Err(std::io::Error::other("the native build needs Linux"))
    }
}

fn in_path(prog: &str) -> bool {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join(prog).is_file())
}

/// The recompiler's progress lines
fn phase(line: &str) -> Option<(&'static str, usize, usize)> {
    let (what, rest) = if let Some(r) = line.strip_prefix("C generated: ") {
        ("Translating ARM64 to C", r)
    } else {
        ("Compiling", line.strip_prefix("compiled ")?)
    };
    let (n, d) = rest.split_whitespace().next()?.split_once('/')?;
    let (n, d) = (n.parse().ok()?, d.parse().ok()?);
    (d > 0 && n <= d).then_some((what, n, d))
}

/// the last lines of a log
pub fn tail(path: &Path, lines: usize) -> String {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut f = fs::File::open(path)?;
        let start = f.metadata()?.len().saturating_sub(16384);
        f.seek(SeekFrom::Start(start))?;
        let mut b = Vec::new();
        f.take(16384).read_to_end(&mut b)?;
        Ok(b)
    };
    let b = read().unwrap_or_default();
    let text = String::from_utf8_lossy(&b);
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Build if needed, then play
pub fn make_and_play(game: &Game, opt: &Options, job: &Job) -> Res<String> {
    if !game.ready() {
        game.build(opt, job)?;
    }
    game.play(opt, job)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(root: &Path) -> Game {
        let ex = root.join("Some_Game__World/exefs");
        fs::create_dir_all(&ex).unwrap();
        fs::write(ex.join("main"), b"NSO0").unwrap();
        Game::new(ex.parent().unwrap(), root).unwrap()
    }

    #[test]
    fn finds_the_game_and_its_data() {
        let t = tempfile::tempdir().unwrap();
        let g = game(t.path());
        assert_eq!(g.name, "Some Game");
        assert!(g.problem().unwrap().contains("RomFS"));
        assert_eq!(g.out, Game::new(&g.input, t.path()).unwrap().out);
        let dump = t.path().join("game.xci");
        fs::write(&dump, b"x").unwrap();
        remember_dump(&g.input, &dump);
        assert!(Game::new(&g.input, t.path()).unwrap().problem().is_none());
        assert!(Game::new(&dump, t.path()).is_err());
    }

    #[test]
    fn a_change_of_the_game_makes_the_build_old() {
        let t = tempfile::tempdir().unwrap();
        let g = game(t.path());
        fs::create_dir_all(&g.out).unwrap();
        for f in ["Game", "Game_code.so"] {
            fs::write(g.out.join(f), b"x").unwrap();
        }
        assert!(!g.ready());
        fs::write(g.out.join("build.stamp"), g.stamp()).unwrap();
        assert!(!g.ready(), "the game's data is missing");
        fs::create_dir_all(g.data()).unwrap();
        assert!(g.ready());
        fs::write(g.input.join("main"), b"NSO0 update").unwrap();
        assert!(!g.ready());
    }

    #[test]
    fn stop_ends_the_whole_process_group_and_frees_the_folder() {
        let t = tempfile::tempdir().unwrap();
        let g = game(t.path());
        let (g2, log) = (g.clone(), t.path().join("log"));
        let job = Job::start(move |j| {
            let mut c = Command::new("sh");
            c.args(["-c", "sleep 60 & sleep 60"]);
            run(c, &g2.out.clone(), &log, g2.lock()?, j, |_| {}).map(|_| String::new())
        });
        while !t.path().join("log").exists() {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(g.lock().is_err());
        job.stop();
        let r = loop {
            if let Some(r) = job.result() {
                break r;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(r.unwrap_err(), "Stopped.");
        // the background sleep held the lock too: it's gone with the group
        let t0 = std::time::Instant::now();
        while g.lock().is_err() {
            assert!(t0.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn reads_progress_lines() {
        assert_eq!(phase("compiled 5/32 (10s)"), Some(("Compiling", 5, 32)));
        assert_eq!(phase("C generated: 3/9"), Some(("Translating ARM64 to C", 3, 9)));
        assert!(phase("compiled 10/0").is_none() && phase("Linking").is_none());
    }
}
