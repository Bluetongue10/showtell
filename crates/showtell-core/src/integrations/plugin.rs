//! showtell as a plugin of an app: the folder of files that the app's own plugin commands install.
//!
//! The folder is a marketplace with one plugin in it, laid out as the repository's `plugins/` folder is, so
//! that `claude plugin marketplace add` and `codex plugin marketplace add` take either. Only its `.mcp.json` is
//! written here and not read from the repository, because it holds the path of the `showtell` that is running.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::server::{library, on_path, run, utf8, words, Registration, ServerChange};
use super::{read, App, Change, Servers};

/// The name of the marketplace and of the plugin in it.
const NAME: &str = "showtell";

/// How one app takes a plugin.
pub(super) struct Plugin {
    /// What is written under the folder, as its path there and its text.
    pub files: &'static [(&'static str, &'static str)],
    /// The path of the `.mcp.json` that names the binary.
    pub mcp: &'static str,
    /// Whether the app lists a plugin's server among its own, so that only its settings file says whose it is.
    pub lists_plugin_servers: bool,
    /// Whether the app copies a plugin when it installs it, so that new files need the install again.
    pub copies: bool,
    /// Where the app's marketplace of that name is, and whether the plugin is installed.
    pub state: fn() -> Result<State>,
    pub market_add: &'static [&'static str],
    pub market_remove: &'static [&'static str],
    pub install: &'static [&'static str],
    pub uninstall: &'static [&'static str],
}

pub(super) struct State {
    pub market: Option<PathBuf>,
    pub installed: bool,
}

impl App {
    /// The app's plugin, and the program that installs it.
    fn plugin(&self) -> Result<(&Plugin, &'static str)> {
        match (&self.plugin, &self.servers) {
            (Some(plugin), Servers::Program(commands)) => Ok((plugin, commands.program)),
            _ => bail!("showtell has no plugin for {0}. Run `showtell integrate {0}` without --plugin", self.id),
        }
    }

    /// The program that installs the app's plugin. An error for an app that has none.
    pub fn plugin_program(&self) -> Result<&'static str> {
        Ok(self.plugin()?.1)
    }

    /// The folder of the plugin. It is in the app's own folder, which the app's variable moves.
    pub fn plugin_root(&self, var: impl Fn(&str) -> Option<PathBuf>) -> Result<PathBuf> {
        Ok(self.home(var)?.join("showtell-plugin"))
    }

    /// The files that make the plugin in `root`, for the `showtell` at `exe`. `SHOWTELL_LIBRARY` goes into the
    /// server's variables, as it does for the server `showtell integrate` registers. One that an earlier install
    /// wrote stays unless the variable is set.
    pub fn plugin_files(&self, var: impl Fn(&str) -> Option<PathBuf>, root: &Path, exe: &Path) -> Result<Vec<Change>> {
        let (plugin, _) = self.plugin()?;
        let mut env = BTreeMap::new();
        if let Some(text) = read(&root.join(plugin.mcp))? {
            let old: Value = serde_json::from_str(&text).unwrap_or_default();
            env = serde_json::from_value(old.pointer("/mcpServers/showtell/env").cloned().unwrap_or_default()).unwrap_or_default();
        }
        if let Some(dir) = library(&var)? {
            env.insert("SHOWTELL_LIBRARY".to_owned(), dir);
        }
        let mut files: Vec<(&str, String)> = plugin.files.iter().map(|(path, text)| (*path, text.to_string())).collect();
        files.push((plugin.mcp, mcp_json(&utf8(exe)?, &env)));
        files
            .into_iter()
            .map(|(path, after)| {
                let path = root.join(path);
                let before = read(&path)?;
                // The manifests name the plugin, so a name that is not showtell's is someone else's file.
                if let Some(text) = before.as_ref().filter(|_| path.extension().is_some_and(|e| e == "json")) {
                    let name = serde_json::from_str::<Value>(text).ok().and_then(|v| v["name"].as_str().map(str::to_owned));
                    if path.file_name().is_some_and(|f| f != ".mcp.json") && name.as_deref() != Some(NAME) {
                        bail!("{} is not showtell's, so showtell left it alone. Move the folder away and try again", path.display());
                    }
                }
                Ok(Change { path, before, after: Some(after) })
            })
            .collect()
    }

    /// What deletes the files that `plugin_files` writes, and the files that are not as showtell wrote them
    /// (edited, or from another version), which stay. The folders that end up empty go with `prune_plugin`.
    pub fn plugin_removals(&self, root: &Path) -> Result<(Vec<Change>, Vec<PathBuf>)> {
        let (plugin, _) = self.plugin()?;
        let (mut gone, mut kept) = (Vec::new(), Vec::new());
        let paths = plugin.files.iter().map(|(path, text)| (*path, Some(*text))).chain([(plugin.mcp, None)]);
        for (path, text) in paths {
            let path = root.join(path);
            let Some(before) = read(&path)? else { continue };
            if text.is_none_or(|text| text == before) {
                gone.push(Change { path, before: Some(before), after: None });
            } else {
                kept.push(path);
            }
        }
        Ok((gone, kept))
    }

    /// Removes the folders under `root`, and `root`, that nothing is left in.
    pub fn prune_plugin(&self, root: &Path) {
        let Ok((plugin, _)) = self.plugin() else { return };
        let dirs: BTreeSet<&Path> = plugin.files.iter().map(|(p, _)| *p).chain([plugin.mcp]).flat_map(|p| Path::new(p).ancestors()).collect();
        let mut dirs: Vec<&Path> = dirs.into_iter().collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for dir in dirs {
            let _ = std::fs::remove_dir(root.join(dir));
        }
    }

    /// What installs the plugin in `root` with the app, after its files are there. `changed` says that they are
    /// not as they were. `None` when the app's program is not on PATH.
    pub fn plugin_register(&self, var: impl Fn(&str) -> Option<PathBuf>, root: &Path, changed: bool) -> Result<Option<Registration>> {
        let (plugin, program) = self.plugin()?;
        if !on_path(program, &var) {
            return Ok(None);
        }
        let state = (plugin.state)()?;
        let mut commands = Vec::new();
        match &state.market {
            Some(at) if same_dir(at, root) => {}
            Some(at) => bail!("the app has a marketplace named {NAME} from {}, so showtell left it alone. Install the plugin from it, or remove it and try again", at.display()),
            None => commands.push([words(plugin.market_add), vec![utf8(root)?]].concat()),
        }
        if !state.installed || (plugin.copies && changed) {
            commands.push(words(plugin.install));
        }
        Ok(Some(Registration::new(program, commands)))
    }

    /// What takes out the server that `showtell integrate` registered, which the plugin makes needless. `None`
    /// when there is none, or the app's program is not on PATH.
    pub fn unregister_own(&self, var: impl Fn(&str) -> Option<PathBuf>) -> Result<Option<Registration>> {
        if self.plugin()?.0.lists_plugin_servers {
            let config = read(&self.home(&var)?.join("config.toml"))?.unwrap_or_default();
            let tables = ["[mcp_servers.showtell]", "[mcp_servers.\"showtell\"]", "[mcp_servers.showtell.", "[mcp_servers.\"showtell\"."];
            if !config.lines().any(|line| tables.iter().any(|t| line.trim_start().starts_with(t))) {
                return Ok(None);
            }
        }
        Ok(match self.unregister(var)? {
            ServerChange::Commands(todo) => Some(todo),
            ServerChange::NoProgram(_) | ServerChange::File(..) => None,
        })
    }

    /// What takes the plugin out of the app again. It leaves a marketplace that is not `root`.
    pub fn plugin_unregister(&self, var: impl Fn(&str) -> Option<PathBuf>, root: &Path) -> Result<Option<Registration>> {
        let (plugin, program) = self.plugin()?;
        if !on_path(program, &var) {
            return Ok(None);
        }
        let state = (plugin.state)()?;
        let mut commands = Vec::new();
        if state.market.is_some_and(|at| same_dir(&at, root)) {
            if state.installed {
                commands.push(words(plugin.uninstall));
            }
            commands.push(words(plugin.market_remove));
        }
        Ok(Some(Registration::new(program, commands)))
    }
}

/// The server's entry, as a plugin's `.mcp.json` holds it.
fn mcp_json(command: &str, env: &BTreeMap<String, String>) -> String {
    let mut server = json!({ "command": command, "args": ["mcp"] });
    if !env.is_empty() {
        server["env"] = json!(env);
    }
    let mut text = serde_json::to_string_pretty(&json!({ "mcpServers": { NAME: server } })).expect("a map of strings is JSON");
    text.push('\n');
    text
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    canonical(a) == canonical(b)
}

/// The output of a program's command as JSON, with what it printed if it is not.
fn json_of(program: &str, args: &[&str]) -> Result<Value> {
    let out = run(program, &words(args))?;
    if !out.ok {
        bail!("`{program} {}` failed: {}", args.join(" "), out.said());
    }
    serde_json::from_str(&out.stdout).with_context(|| format!("`{program} {}` did not print JSON", args.join(" ")))
}

fn ours<'a>(list: &'a Value, key: &str) -> Option<&'a Value> {
    list.as_array()?.iter().find(|e| e[key] == NAME || e[key] == format!("{NAME}@{NAME}"))
}

pub(super) fn claude_state() -> Result<State> {
    let markets = json_of("claude", &["plugin", "marketplace", "list", "--json"])?;
    let plugins = json_of("claude", &["plugin", "list", "--json"])?;
    let market = ours(&markets, "name").and_then(|m| m["installLocation"].as_str().or(m["path"].as_str())).map(PathBuf::from);
    Ok(State { market, installed: ours(&plugins, "id").is_some() })
}

pub(super) fn codex_state() -> Result<State> {
    let markets = json_of("codex", &["plugin", "marketplace", "list", "--json"])?;
    let plugins = json_of("codex", &["plugin", "list", "--json"])?;
    let market = ours(&markets["marketplaces"], "name").and_then(|m| m["root"].as_str()).map(PathBuf::from);
    Ok(State { market, installed: ours(&plugins["installed"], "pluginId").is_some() })
}

#[cfg(test)]
mod tests {
    use super::super::APPS;
    use super::*;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("showtell-plugin-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir.canonicalize().unwrap())
        }

        fn root(&self) -> PathBuf {
            self.0.join("showtell-plugin")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn no_vars(_: &str) -> Option<PathBuf> {
        None
    }

    /// The apps that have a plugin.
    fn plugged() -> impl Iterator<Item = (&'static App, &'static Plugin)> {
        APPS.iter().filter_map(|app| Some((app, app.plugin.as_ref()?)))
    }

    fn write(app: &App, root: &Path, exe: &str, vars: impl Fn(&str) -> Option<PathBuf>) -> Vec<Change> {
        let files = app.plugin_files(vars, root, Path::new(exe)).unwrap();
        for change in &files {
            change.apply().unwrap();
        }
        files
    }

    fn text(path: PathBuf) -> String {
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn the_plugin_folder_is_in_the_apps_own_folder() {
        let vars = |v: &str| match v {
            "HOME" => Some("/home/me".into()),
            "CODEX_HOME" => Some("/elsewhere".into()),
            _ => None,
        };
        let roots: Vec<PathBuf> = plugged().map(|(a, _)| a.plugin_root(vars).unwrap()).collect();
        assert_eq!(roots, [Path::new("/home/me/.claude/showtell-plugin"), Path::new("/elsewhere/showtell-plugin")]);
    }

    #[test]
    fn what_the_binary_carries_is_what_the_repository_holds_and_what_the_apps_read() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for (app, plugin) in plugged() {
            let dir = Dir::new(app.id);
            let files = write(app, &dir.root(), "/opt/showtell", no_vars);
            assert_eq!(files.len(), plugin.files.len() + 1);
            for change in &files {
                let rel = change.path.strip_prefix(dir.root()).unwrap();
                let on_disk = std::fs::read_to_string(repo.join(rel)).unwrap_or_else(|e| panic!("{}: {e}", rel.display()));
                // A plugin of the repository reads `showtell` from PATH where the one written here has its path.
                assert_eq!(change.after.as_deref().unwrap().replace("/opt/showtell", "showtell"), on_disk, "{}", rel.display());
            }
            let json = |rel: &str| serde_json::from_str::<Value>(&text(dir.root().join(rel))).unwrap();
            let (market, server) = (json(plugin.files[0].0), json(plugin.mcp));
            assert_eq!(server["mcpServers"]["showtell"], json!({ "command": "/opt/showtell", "args": ["mcp"] }));
            assert_eq!(market["name"], "showtell");
            // The marketplace names a folder, and the folder holds the manifest and the server.
            let source = &market["plugins"][0]["source"];
            let folder = source.as_str().or(source["path"].as_str()).unwrap().trim_start_matches("./");
            assert!(plugin.mcp.starts_with(&format!("{folder}/")) && plugin.files.iter().any(|(p, _)| p.starts_with(&format!("{folder}/.")) && p.ends_with("plugin.json")), "{folder}");
        }
    }

    #[test]
    fn each_manifest_names_showtell_at_the_version_of_this_build() {
        for (_, plugin) in plugged() {
            for (path, text) in plugin.files.iter().filter(|(p, _)| p.ends_with("plugin.json")) {
                let manifest: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{path}: {e}"));
                assert_eq!((&manifest["name"], &manifest["version"]), (&json!("showtell"), &json!(env!("CARGO_PKG_VERSION"))), "{path}");
                assert_eq!(manifest["license"], "MIT");
            }
        }
        // Codex finds the skills and the server by the paths its manifest gives.
        let codex = serde_json::from_str::<Value>(APPS[1].plugin.as_ref().unwrap().files[1].1).unwrap();
        assert_eq!((&codex["skills"], &codex["mcpServers"]), (&json!("./skills/"), &json!("./.mcp.json")));
    }

    #[test]
    fn both_plugins_carry_one_skill_that_names_the_workflow() {
        let skills: Vec<&str> = plugged().map(|(_, p)| p.files.iter().find(|(p, _)| p.ends_with("SKILL.md")).unwrap().1).collect();
        assert_eq!(skills[0], skills[1], "one skill text for both apps");
        assert!(skills[0].starts_with("---\nname: showtell\ndescription: "));
        for word in ["showtell latest", "showtell marks", "showtell show", "showtell check", "--crop", "--near", "showtell search", "showtell latest --wait", "latest_recording", "search_transcripts", "get_annotations", "get_frame", "get_frames_near", "get_transcript", "get_recording", "list_recordings"] {
            assert!(skills[0].contains(word), "the skill does not mention {word}");
        }
        // Progressive disclosure: marked frames before the transcript, and no dump of everything.
        assert!(skills[0].find("showtell marks").unwrap() < skills[0].find("showtell transcript").unwrap());
        assert!(skills[0].contains("Do not dump a whole recording"));
        for (path, text) in APPS[0].plugin.as_ref().unwrap().files.iter().filter(|(p, _)| p.contains("/commands/")) {
            assert!(text.starts_with("---\ndescription: ") && text.contains("$ARGUMENTS"), "{path}");
        }
    }

    #[test]
    fn writing_the_files_twice_changes_nothing_and_a_moved_binary_changes_only_its_server() {
        for (app, plugin) in plugged() {
            let dir = Dir::new(&format!("twice-{}", app.id));
            let first = write(app, &dir.root(), "/opt/a/showtell", no_vars);
            assert!(first.iter().all(|c| c.before.is_none() && c.is_needed()));
            assert!(write(app, &dir.root(), "/opt/a/showtell", no_vars).iter().all(|c| !c.is_needed()));

            let moved = app.plugin_files(no_vars, &dir.root(), Path::new("/opt/b/showtell")).unwrap();
            let needed: Vec<_> = moved.iter().filter(|c| c.is_needed()).map(|c| c.path.clone()).collect();
            assert_eq!(needed, [dir.root().join(plugin.mcp)]);
        }
    }

    #[test]
    fn the_library_goes_into_the_server_and_stays_until_another_is_given() {
        let (app, plugin) = (&APPS[1], APPS[1].plugin.as_ref().unwrap());
        let dir = Dir::new("library");
        let vars = |v: &str| (v == "SHOWTELL_LIBRARY").then(|| PathBuf::from("/my recordings"));
        write(app, &dir.root(), "/opt/showtell", vars);
        let server = |dir: &Dir| serde_json::from_str::<Value>(&text(dir.root().join(plugin.mcp))).unwrap()["mcpServers"]["showtell"].clone();
        assert_eq!(server(&dir)["env"], json!({ "SHOWTELL_LIBRARY": "/my recordings" }));
        // An install without the variable, as from another shell, does not forget it.
        write(app, &dir.root(), "/opt/showtell", no_vars);
        assert_eq!(server(&dir)["env"], json!({ "SHOWTELL_LIBRARY": "/my recordings" }));
        write(app, &dir.root(), "/opt/showtell", |v| (v == "SHOWTELL_LIBRARY").then(|| PathBuf::from("/other")));
        assert_eq!(server(&dir)["env"], json!({ "SHOWTELL_LIBRARY": "/other" }));
    }

    #[test]
    fn a_manifest_that_is_not_showtells_is_left_alone() {
        for (app, plugin) in plugged() {
            let dir = Dir::new(&format!("foreign-{}", app.id));
            write(app, &dir.root(), "/opt/showtell", no_vars);
            for (path, _) in plugin.files.iter().filter(|(p, _)| p.ends_with(".json")) {
                let file = dir.root().join(path);
                let mine = text(file.clone());
                for other in [r#"{"name":"another"}"#, "{ not json", "[]"] {
                    std::fs::write(&file, other).unwrap();
                    let err = app.plugin_files(no_vars, &dir.root(), Path::new("/opt/showtell")).unwrap_err();
                    assert!(format!("{err:#}").contains("is not showtell's"), "{path}: {err:#}");
                    assert_eq!(text(file.clone()), other);
                }
                std::fs::write(&file, mine).unwrap();
            }
        }
    }

    #[test]
    fn removal_takes_the_files_and_the_folders_that_are_empty_and_keeps_the_rest() {
        for (app, plugin) in plugged() {
            let dir = Dir::new(&format!("remove-{}", app.id));
            let root = dir.root();
            write(app, &root, "/opt/showtell", no_vars);

            let (gone, kept) = app.plugin_removals(&root).unwrap();
            assert_eq!((gone.len(), kept.len()), (plugin.files.len() + 1, 0));
            // A skill the user edited stays, and so does a file that is not showtell's in the folder.
            let skill = root.join(plugin.files.iter().find(|(p, _)| p.ends_with("SKILL.md")).unwrap().0);
            std::fs::write(&skill, text(skill.clone()) + "\nMy own line.\n").unwrap();
            std::fs::write(root.join("notes.txt"), "mine").unwrap();
            let (gone, kept) = app.plugin_removals(&root).unwrap();
            assert_eq!((gone.len(), kept), (plugin.files.len(), vec![skill.clone()]));
            for change in &gone {
                change.apply().unwrap();
            }
            app.prune_plugin(&root);
            assert!(skill.exists() && root.join("notes.txt").exists());
            assert!(!root.join(plugin.mcp).exists() && !root.join(plugin.files[0].0).exists());

            std::fs::remove_file(&skill).unwrap();
            std::fs::remove_file(root.join("notes.txt")).unwrap();
            app.prune_plugin(&root);
            assert!(!root.exists(), "{:?}", std::fs::read_dir(&root).map(|d| d.count()));
            assert!(app.plugin_removals(&root).unwrap().0.is_empty());
        }
    }

    #[test]
    fn a_folder_is_the_same_one_through_a_link() {
        let dir = Dir::new("link");
        std::fs::create_dir(dir.0.join("real")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.0.join("real"), dir.0.join("link")).unwrap();
        #[cfg(unix)]
        assert!(same_dir(&dir.0.join("link"), &dir.0.join("real")));
        assert!(!same_dir(&dir.0.join("real"), &dir.0.join("other")));
        assert!(same_dir(&dir.0.join("other"), &dir.0.join("other")));
    }
}
