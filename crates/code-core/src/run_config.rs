//! Run Configurations: what Run and Debug start, read from the project, and the command each becomes.
//!
//! A Rails app (an executable `bin/rails`) offers **Rails server** and **Rails console** without any setup. More are
//! written by hand in the project's `.lenz/run.toml` (**Edit Run Configurations** creates it with the detected ones
//! as an example); a configuration there with a detected one's name replaces it. Run starts the command in a
//! terminal tab. Debug starts it under Ruby's `debug` gem (`rdbg --open`), which Lenz connects to as a Debug Adapter
//! Protocol client: the program runs until a breakpoint, then waits.
//!
//! The run's Ruby is the one the project's Ruby LSP selects, as for test runs ([`crate::test_run`]).

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use crate::test_run::Plan;

/// The project file of hand-written configurations.
pub const FILE: &str = ".lenz/run.toml";
/// The largest configuration file read.
const MAX_FILE: u64 = 256 << 10;

/// What a configuration starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// `bin/rails server`.
    RailsServer,
    /// `bin/rails console`.
    RailsConsole,
    /// A Rake task (`task`).
    Rake,
    /// A Ruby script (`script`, relative to the project).
    Ruby,
    /// Any program (`program`); Debug needs it to run Ruby.
    Command,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::RailsServer => "Rails server",
            Self::RailsConsole => "Rails console",
            Self::Rake => "Rake task",
            Self::Ruby => "Ruby script",
            Self::Command => "Command",
        }
    }
}

/// Where a configuration came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Offered for the project as it is (a Rails app's server and console).
    Detected,
    /// Written in [`FILE`].
    File,
    /// The Ruby file open in the editor, run as a script.
    CurrentFile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Configuration {
    pub name: String,
    pub kind: Kind,
    /// The task, script or program, for the kinds that take one.
    pub target: Option<String>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The folder it runs in, relative to the project (the project itself when absent).
    pub cwd: Option<String>,
    pub origin: Origin,
}

impl Configuration {
    /// What a menu row says beside its name: the command it starts.
    pub fn detail(&self) -> String {
        let target = self.target.as_deref().map(|t| format!(" {t}")).unwrap_or_default();
        let args = self.args.iter().map(|a| format!(" {a}")).collect::<String>();
        let what = match self.kind {
            Kind::RailsServer => "bin/rails server".to_owned(),
            Kind::RailsConsole => "bin/rails console".to_owned(),
            Kind::Rake => format!("rake{target}"),
            Kind::Ruby => format!("ruby{target}"),
            Kind::Command => target.trim_start().to_owned(),
        };
        format!("{what}{args}")
    }
}

/// A project's configurations: those in [`FILE`] first, then the detected ones it does not replace. `Err` holds why
/// the file could not be read, beside the detected ones.
pub fn all(root: &Path) -> (Vec<Configuration>, Option<String>) {
    let (mut list, error) = match read(root) {
        Ok(list) => (list, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    for d in detect(root) {
        if !list.iter().any(|c| c.name == d.name) { list.push(d) }
    }
    (list, error)
}

/// What the project offers without a file: a Rails app's server and console.
pub fn detect(root: &Path) -> Vec<Configuration> {
    if !crate::preferences::runnable(&root.join("bin/rails")) { return Vec::new() }
    let c = |name: &str, kind| Configuration { name: name.into(), kind, target: None, args: Vec::new(), env: Vec::new(), cwd: None, origin: Origin::Detected };
    vec![c("Rails server", Kind::RailsServer), c("Rails console", Kind::RailsConsole)]
}

/// The Ruby script `file` as a configuration (Run or Debug Current File).
pub fn current_file(root: &Path, file: &Path) -> Configuration {
    let rel = file.strip_prefix(root).unwrap_or(file).to_string_lossy().into_owned();
    Configuration { name: format!("Ruby: {rel}"), kind: Kind::Ruby, target: Some(rel), args: Vec::new(), env: Vec::new(), cwd: None, origin: Origin::CurrentFile }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FileFormat {
    #[serde(default)]
    configuration: Vec<Entry>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    kind: Kind,
    task: Option<String>,
    script: Option<String>,
    program: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
    cwd: Option<String>,
}

/// The configurations in `root`'s [`FILE`]; none without one.
pub fn read(root: &Path) -> Result<Vec<Configuration>, String> {
    let path = root.join(FILE);
    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{FILE}: {e}")),
    };
    if meta.len() > MAX_FILE { return Err(format!("{FILE} is larger than {} KiB", MAX_FILE >> 10)) }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{FILE}: {e}"))?;
    parse(&text)
}

/// Parse the text of a [`FILE`].
pub fn parse(text: &str) -> Result<Vec<Configuration>, String> {
    let file: FileFormat = toml::from_str(text).map_err(|e| format!("{FILE}: {}", e.message()))?;
    let mut list: Vec<Configuration> = Vec::new();
    for e in file.configuration {
        let name = e.name.trim().to_owned();
        if name.is_empty() { return Err(format!("{FILE}: a configuration has no name")) }
        if list.iter().any(|c| c.name == name) { return Err(format!("{FILE}: two configurations are named “{name}”")) }
        let (field, value) = match e.kind {
            Kind::Rake => ("task", e.task),
            Kind::Ruby => ("script", e.script),
            Kind::Command => ("program", e.program),
            Kind::RailsServer | Kind::RailsConsole => ("", None),
        };
        let target = value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        if !field.is_empty() && target.is_none() {
            return Err(format!("{FILE}: “{name}” ({}) needs `{field}`", e.kind.label()));
        }
        if let Some(cwd) = &e.cwd && Path::new(cwd).components().any(|c| matches!(c, std::path::Component::ParentDir)) {
            return Err(format!("{FILE}: “{name}”: `cwd` must stay inside the project"));
        }
        list.push(Configuration { name, kind: e.kind, target, args: e.args, env: e.env.into_iter().collect(), cwd: e.cwd, origin: Origin::File });
    }
    Ok(list)
}

/// A new [`FILE`]'s text: how to write one, with `detected` as working examples.
pub fn template(detected: &[Configuration]) -> String {
    let mut out = String::from(
        "# Lenz Run Configurations: Run → Run… and Debug… list these, then the ones Lenz finds itself.\n\
         # kind: rails-server, rails-console, rake (task = \"db:seed\"), ruby (script = \"bin/x.rb\"),\n\
         #       command (program = \"bin/dev\"). Optional: args = [...], env = { KEY = \"value\" }, cwd = \"sub/folder\".\n\
         # Debug runs the command under Ruby's debug gem (`rdbg`), which the bundle must include.\n",
    );
    for c in detected {
        let kind = match c.kind { Kind::RailsServer => "rails-server", Kind::RailsConsole => "rails-console", Kind::Rake => "rake", Kind::Ruby => "ruby", Kind::Command => "command" };
        out.push_str(&format!("\n[[configuration]]\nname = \"{}\"\nkind = \"{kind}\"\n", c.name.replace('"', "\\\"")));
        if c.kind == Kind::RailsServer { out.push_str("# args = [\"-p\", \"3000\"]\n# env = { RAILS_ENV = \"development\" }\n") }
    }
    if detected.is_empty() {
        out.push_str("\n# [[configuration]]\n# name = \"Seed the database\"\n# kind = \"rake\"\n# task = \"db:seed\"\n");
    }
    out
}

fn bundled(root: &Path) -> bool {
    crate::semantics::provider::gemfile_in(root).is_some()
}

/// The command `c` runs in `root`, in the Ruby environment `ruby` (laid under the configuration's own variables).
pub fn plan(c: &Configuration, root: &Path, ruby: &[(String, String)]) -> Result<Plan, String> {
    let cwd = match &c.cwd { Some(rel) => root.join(rel), None => root.to_path_buf() };
    if !cwd.is_dir() { return Err(format!("“{}”: its folder {} does not exist", c.name, cwd.display())) }
    let target = c.target.as_deref().unwrap_or_default();
    let rails = root.join("bin/rails");
    let has_rails = crate::preferences::runnable(&rails);
    let mut args: Vec<OsString> = Vec::new();
    let mut env: Vec<(OsString, OsString)> = ruby.iter().map(|(k, v)| (k.into(), v.into())).collect();
    let program: OsString = match c.kind {
        Kind::RailsServer | Kind::RailsConsole => {
            if !has_rails { return Err(format!("“{}” needs an executable bin/rails in {}", c.name, root.display())) }
            args.push(if c.kind == Kind::RailsServer { "server" } else { "console" }.into());
            // Spring's preloaded server would not run under this process's environment (or debugger).
            env.push(("DISABLE_SPRING".into(), "1".into()));
            rails.into()
        }
        Kind::Rake => {
            args.push(target.into());
            if crate::preferences::runnable(&root.join("bin/rake")) { root.join("bin/rake").into() }
            else if bundled(root) { args.insert(0, "rake".into()); args.insert(0, "exec".into()); "bundle".into() }
            else { "rake".into() }
        }
        Kind::Ruby => {
            if !root.join(target).is_file() { return Err(format!("“{}”: {target} does not exist", c.name)) }
            args.push(root.join(target).into());
            if bundled(root) { args.insert(0, "ruby".into()); args.insert(0, "exec".into()); "bundle".into() } else { "ruby".into() }
        }
        Kind::Command => {
            // A path (`bin/dev`) is the project's; a bare name is looked up on the run's PATH.
            if target.contains('/') { root.join(target).into() } else { target.into() }
        }
    };
    args.extend(c.args.iter().map(OsString::from));
    env.extend(c.env.iter().map(|(k, v)| (k.into(), v.into())));
    let ruby = env.iter().rev().find(|(k, _)| k == "PATH").and_then(|(_, path)| std::env::split_paths(path).map(|d| d.join("ruby")).find(|r| r.is_file()));
    Ok(Plan { cwd, program, args, env, label: c.name.clone(), ruby })
}

/// A Ruby program serving the debug gem on a socket (started with `rdbg --open` or `RUBY_DEBUG_OPEN=true`), for
/// Attach to Debugger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Debuggable {
    pub socket: PathBuf,
    pub pid: u32,
    /// Its command line where the system says it (Linux), else its process id.
    pub what: String,
}

/// The folders the debug gem puts its sockets in, the first that exists being the gem's own choice:
/// `RUBY_DEBUG_SOCK_DIR`, `XDG_RUNTIME_DIR`, `<tmp>/rdbg-<uid>`, `~/.rdbg-sock`.
fn socket_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = ["RUBY_DEBUG_SOCK_DIR", "XDG_RUNTIME_DIR"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    dirs.push(std::env::temp_dir().join(format!("rdbg-{}", rustix::process::getuid().as_raw())));
    if let Some(home) = std::env::var_os("HOME") { dirs.push(PathBuf::from(home).join(".rdbg-sock")) }
    dirs
}

/// The programs waiting for (or serving) a debugger on this machine, newest first.
pub fn debuggable() -> Vec<Debuggable> {
    debuggable_in(&socket_dirs())
}

pub(crate) fn debuggable_in(dirs: &[PathBuf]) -> Vec<Debuggable> {
    let mut found: Vec<Debuggable> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(pid) = name.strip_prefix("rdbg-").and_then(|r| r.split('-').next()).and_then(|p| p.parse::<u32>().ok()) else { continue };
            #[cfg(unix)]
            {
                use std::os::unix::fs::FileTypeExt;
                if !e.file_type().is_ok_and(|t| t.is_socket()) { continue }
            }
            let proc_dir = PathBuf::from(format!("/proc/{pid}"));
            // A socket left by a program that ended.
            if cfg!(target_os = "linux") && !proc_dir.exists() { continue }
            let what = std::fs::read(proc_dir.join("cmdline")).ok()
                .map(|b| String::from_utf8_lossy(&b).replace('\0', " ").trim().chars().take(120).collect::<String>())
                .filter(|w| !w.is_empty()).unwrap_or_else(|| format!("process {pid}"));
            let socket = e.path();
            if !found.iter().any(|f| f.socket == socket) { found.push(Debuggable { socket, pid, what }) }
        }
    }
    found.sort_by_key(|d| std::cmp::Reverse(d.pid));
    found
}

/// Whether the project's bundle can be debugged: its lockfile lists the `debug` gem. `Ok` without a bundle (the
/// `rdbg` on PATH is used).
pub fn debug_gem(root: &Path) -> Result<(), String> {
    let Some(gemfile) = crate::semantics::provider::gemfile_in(root) else { return Ok(()) };
    let lock = PathBuf::from(format!("{}.lock", gemfile.display()));
    let text = std::fs::read_to_string(&lock).map_err(|_| format!("Debugging needs the bundle installed: run `bundle install` in {}", root.display()))?;
    let listed = text.lines().any(|l| {
        let t = l.trim_start();
        l.starts_with("    debug (") || (l.starts_with("  debug") && (t == "debug" || t.starts_with("debug ") || t.starts_with("debug!")))
    });
    if listed { Ok(()) } else {
        Err("Debugging needs Ruby's debug gem in the bundle: add `gem \"debug\"` to the Gemfile's development group, then run `bundle install`".into())
    }
}

/// `plan` under the debug gem, listening on `socket`: the program waits for Lenz to connect, then runs until a
/// breakpoint. In a bundle `rdbg` is the bundle's (`bundle exec rdbg`), else the one on the run's PATH.
pub fn debug(plan: Plan, root: &Path, socket: &Path) -> Result<Plan, String> {
    debug_gem(root)?;
    let mut args: Vec<OsString> = Vec::new();
    let program: OsString = if bundled(root) { args.extend(["exec".into(), "rdbg".into()]); "bundle".into() } else { "rdbg".into() };
    let mut sock = OsString::from("--sock-path=");
    sock.push(socket);
    args.extend(["--open".into(), sock, "-c".into(), "--".into(), plan.program]);
    args.extend(plan.args);
    let mut env = plan.env;
    // The program's own output stays in the terminal tab; the debugger's goes over the socket without colours.
    env.push(("RUBY_DEBUG_NO_COLOR".into(), "1".into()));
    Ok(Plan { program, args, env, label: format!("Debug {}", plan.label), ..plan })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rails_app() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin/rails"), "#!/usr/bin/env ruby\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path().join("bin/rails"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(dir.path().join("Gemfile"), "source \"https://rubygems.org\"\ngem \"rails\"\ngem \"debug\"\n").unwrap();
        std::fs::write(dir.path().join("Gemfile.lock"), "GEM\n  specs:\n    debug (1.12.0)\n      irb (~> 1.10)\n\nDEPENDENCIES\n  debug\n  rails\n").unwrap();
        dir
    }

    fn strings(v: &[OsString]) -> Vec<String> {
        v.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn a_rails_app_offers_its_server_and_console() {
        let app = rails_app();
        let names: Vec<String> = all(app.path()).0.into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["Rails server", "Rails console"]);
        assert!(detect(tempfile::tempdir().unwrap().path()).is_empty());
    }

    #[test]
    fn the_project_file_comes_first_and_replaces_a_detected_name() {
        let app = rails_app();
        std::fs::create_dir_all(app.path().join(".lenz")).unwrap();
        std::fs::write(app.path().join(FILE), "[[configuration]]\nname = \"Rails server\"\nkind = \"rails-server\"\nargs = [\"-p\", \"4000\"]\n\n\
            [[configuration]]\nname = \"Seed\"\nkind = \"rake\"\ntask = \"db:seed\"\nenv = { VERBOSE = \"1\" }\n").unwrap();
        let (list, error) = all(app.path());
        assert_eq!(error, None);
        let shown: Vec<(&str, Origin)> = list.iter().map(|c| (c.name.as_str(), c.origin)).collect();
        assert_eq!(shown, [("Rails server", Origin::File), ("Seed", Origin::File), ("Rails console", Origin::Detected)]);
        assert_eq!(list[0].detail(), "bin/rails server -p 4000");
        assert_eq!(list[1].detail(), "rake db:seed");
    }

    #[test]
    fn a_bad_file_says_why_and_detected_ones_remain() {
        let app = rails_app();
        std::fs::create_dir_all(app.path().join(".lenz")).unwrap();
        for (text, says) in [
            ("[[configuration]]\nname = \"x\"\nkind = \"rake\"\n", "needs `task`"),
            ("[[configuration]]\nname = \"x\"\nkind = \"jump\"\n", "jump"),
            ("[[configuration]]\nname = \"x\"\nkind = \"rails-server\"\ncolour = 1\n", "colour"),
            ("[[configuration]]\nname = \"a\"\nkind = \"rails-server\"\n[[configuration]]\nname = \"a\"\nkind = \"rails-console\"\n", "two configurations"),
            ("[[configuration]]\nname = \"x\"\nkind = \"command\"\nprogram = \"y\"\ncwd = \"../out\"\n", "inside the project"),
        ] {
            std::fs::write(app.path().join(FILE), text).unwrap();
            let (list, error) = all(app.path());
            assert!(error.as_deref().is_some_and(|e| e.contains(says)), "{text}: {error:?}");
            assert_eq!(list.len(), 2);
        }
    }

    #[test]
    fn plans_use_the_projects_executables_and_the_ruby_environment() {
        let app = rails_app();
        let root = app.path();
        let ruby = [("PATH".to_owned(), "/rubies/3.3/bin".to_owned())];
        let server = plan(&detect(root)[0], root, &ruby).unwrap();
        assert_eq!((PathBuf::from(&server.program), strings(&server.args)), (root.join("bin/rails"), vec!["server".to_owned()]));
        assert!(server.env.contains(&("DISABLE_SPRING".into(), "1".into())));
        assert_eq!(server.env[0], ("PATH".into(), "/rubies/3.3/bin".into()));
        let rake = Configuration { name: "Seed".into(), kind: Kind::Rake, target: Some("db:seed".into()), args: vec!["X=1".into()], env: vec![("A".into(), "b".into())], cwd: None, origin: Origin::File };
        let p = plan(&rake, root, &[]).unwrap();
        assert_eq!((p.program.to_string_lossy().into_owned(), strings(&p.args)), ("bundle".into(), vec!["exec".into(), "rake".into(), "db:seed".into(), "X=1".into()]));
        assert_eq!(p.env.last().unwrap(), &("A".into(), "b".into()));
        std::fs::write(root.join("script.rb"), "puts 1\n").unwrap();
        let script = plan(&current_file(root, &root.join("script.rb")), root, &[]).unwrap();
        assert_eq!(strings(&script.args), ["exec", "ruby", &root.join("script.rb").to_string_lossy()]);
        assert!(plan(&current_file(root, &root.join("gone.rb")), root, &[]).unwrap_err().contains("does not exist"));
        let mut elsewhere = detect(root)[0].clone();
        elsewhere.cwd = Some("missing".into());
        assert!(plan(&elsewhere, root, &[]).is_err());
        let not_rails = tempfile::tempdir().unwrap();
        assert!(plan(&detect(root)[1], not_rails.path(), &[]).unwrap_err().contains("bin/rails"));
    }

    #[test]
    fn debug_wraps_the_command_in_the_bundles_rdbg_and_needs_the_gem() {
        let app = rails_app();
        let root = app.path();
        let server = plan(&detect(root)[0], root, &[]).unwrap();
        let d = debug(server, root, Path::new("/run/lenz/dap.sock")).unwrap();
        assert_eq!(d.program, OsString::from("bundle"));
        assert_eq!(strings(&d.args), ["exec", "rdbg", "--open", "--sock-path=/run/lenz/dap.sock", "-c", "--", &root.join("bin/rails").to_string_lossy(), "server"]);
        assert_eq!(d.label, "Debug Rails server");
        assert_eq!(d.cwd, root);
        std::fs::write(root.join("Gemfile.lock"), "GEM\n  specs:\n    rails (8.1.0)\n\nDEPENDENCIES\n  rails\n").unwrap();
        assert!(debug_gem(root).unwrap_err().contains("gem \"debug\""));
        std::fs::remove_file(root.join("Gemfile.lock")).unwrap();
        assert!(debug_gem(root).unwrap_err().contains("bundle install"));
        // Outside a bundle, the rdbg on PATH.
        let plain = tempfile::tempdir().unwrap();
        std::fs::write(plain.path().join("a.rb"), "").unwrap();
        let p = plan(&current_file(plain.path(), &plain.path().join("a.rb")), plain.path(), &[]).unwrap();
        assert_eq!(debug(p, plain.path(), Path::new("/s")).unwrap().program, OsString::from("rdbg"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn debuggable_programs_are_the_live_processes_sockets_in_the_gems_folders() {
        let dir = tempfile::tempdir().unwrap();
        let me = std::process::id();
        let _live = std::os::unix::net::UnixListener::bind(dir.path().join(format!("rdbg-{me}-web"))).unwrap();
        let _ended = std::os::unix::net::UnixListener::bind(dir.path().join("rdbg-999999999")).unwrap();
        std::fs::write(dir.path().join(format!("rdbg-{me}x")), "").unwrap();
        std::fs::write(dir.path().join("other"), "").unwrap();
        let found = debuggable_in(&[dir.path().to_path_buf(), dir.path().join("missing")]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].pid, found[0].socket.file_name().unwrap().to_str()), (me, Some(format!("rdbg-{me}-web").as_str())));
        assert!(!found[0].what.is_empty() && !found[0].what.contains('\0'));
    }

    #[test]
    fn the_template_parses_and_lists_the_detected_configurations() {
        let app = rails_app();
        let text = template(&detect(app.path()));
        let parsed = parse(&text).unwrap();
        assert_eq!(parsed.iter().map(|c| c.kind).collect::<Vec<_>>(), [Kind::RailsServer, Kind::RailsConsole]);
        assert!(parse(&template(&[])).unwrap().is_empty());
    }
}
