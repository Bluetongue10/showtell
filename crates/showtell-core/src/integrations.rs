//! The coding agents showtell can tell about itself: the MCP server it registers with each, and the
//! skill file it writes.
//!
//! Writing the skill file touches only the text between the showtell markers, so a user's own edits around it
//! survive an update and a removal.

mod config;
mod plugin;
mod server;

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use server::Commands;
pub use server::{quoted, Registration, ServerChange};

const BEGIN: &str = "<!-- showtell:begin -->";
const END: &str = "<!-- showtell:end -->";
// Frontmatter has to start the file, so it sits outside the block and is only written once. A removal
// compares with it, so when this text changes, compare with the old one as well.
const FRONTMATTER: &str = "---\nname: showtell\ndescription: Read the user's showtell screen recordings and meetings, with what was said, drawn, marked and on screen at any moment. Use when the user mentions a recording, a walkthrough, a screen capture, a meeting or something they showed you, or gives a .showtell path.\n---\n\n";

/// What the skill file says more when the app has showtell's MCP server.
pub const MCP_SKILL: &str = include_str!("integrations/mcp.md");

pub struct App {
    pub id: &'static str,
    /// The app's folder: the first of these variables that is set, with the folder under it that the app uses.
    home: &'static [(&'static str, &'static str)],
    servers: Servers,
    plugin: Option<plugin::Plugin>,
}

/// How the app takes showtell's MCP server.
enum Servers {
    /// The app's own program adds and removes it, and writes the app's settings.
    Program(Commands),
    /// showtell writes its entry in the app's JSON file of servers.
    File(config::ServerFile),
}

pub const APPS: [App; 6] = [
    App {
        id: "claude-code",
        home: &[("CLAUDE_CONFIG_DIR", ""), ("HOME", ".claude")],
        servers: Servers::Program(Commands {
            program: "claude",
            entry: server::claude_entry,
            add: &["mcp", "add", "-s", "user", "showtell"],
            restore: Some(&["mcp", "add-json", "-s", "user", "showtell"]),
            remove: &["mcp", "remove", "-s", "user", "showtell"],
        }),
        plugin: Some(plugin::Plugin {
            files: &[
                (".claude-plugin/marketplace.json", include_str!("../../../.claude-plugin/marketplace.json")),
                ("plugins/claude-code/.claude-plugin/plugin.json", include_str!("../../../plugins/claude-code/.claude-plugin/plugin.json")),
                ("plugins/claude-code/skills/showtell/SKILL.md", include_str!("../../../plugins/claude-code/skills/showtell/SKILL.md")),
                ("plugins/claude-code/commands/latest.md", include_str!("../../../plugins/claude-code/commands/latest.md")),
                ("plugins/claude-code/commands/find.md", include_str!("../../../plugins/claude-code/commands/find.md")),
                ("plugins/claude-code/commands/marks.md", include_str!("../../../plugins/claude-code/commands/marks.md")),
            ],
            mcp: "plugins/claude-code/.mcp.json",
            // A plugin from a folder is read from there, so edits to its files take effect as they are.
            lists_plugin_servers: false,
            copies: false,
            state: plugin::claude_state,
            market_add: &["plugin", "marketplace", "add"],
            market_remove: &["plugin", "marketplace", "remove", "showtell"],
            install: &["plugin", "install", "showtell@showtell"],
            uninstall: &["plugin", "uninstall", "showtell@showtell"],
        }),
    },
    App {
        id: "codex",
        home: &[("CODEX_HOME", ""), ("HOME", ".codex")],
        servers: Servers::Program(Commands {
            program: "codex",
            entry: server::codex_entry,
            add: &["mcp", "add", "showtell"],
            restore: None,
            remove: &["mcp", "remove", "showtell"],
        }),
        plugin: Some(plugin::Plugin {
            files: &[
                (".agents/plugins/marketplace.json", include_str!("../../../.agents/plugins/marketplace.json")),
                ("plugins/codex/.codex-plugin/plugin.json", include_str!("../../../plugins/codex/.codex-plugin/plugin.json")),
                ("plugins/codex/skills/showtell/SKILL.md", include_str!("../../../plugins/codex/skills/showtell/SKILL.md")),
            ],
            mcp: "plugins/codex/.mcp.json",
            lists_plugin_servers: true,
            copies: true,
            state: plugin::codex_state,
            market_add: &["plugin", "marketplace", "add"],
            market_remove: &["plugin", "marketplace", "remove", "showtell"],
            install: &["plugin", "add", "showtell@showtell"],
            uninstall: &["plugin", "remove", "showtell@showtell"],
        }),
    },
    // Renamed Grok Build, which still reads `~/.cursor`.
    App { id: "cursor", home: &[("HOME", ".cursor")], servers: Servers::File(config::ServerFile { path: "mcp.json", fields: r#"{"type": "stdio"}"# }), plugin: None },
    App { id: "gemini", home: &[("GEMINI_CLI_HOME", ".gemini"), ("HOME", ".gemini")], servers: Servers::File(config::ServerFile { path: "settings.json", fields: "{}" }), plugin: None },
    // Now Devin Desktop, which reads the servers and skills of Windsurf's folder as well as its own.
    App { id: "windsurf", home: &[("HOME", ".codeium/windsurf")], servers: Servers::File(config::ServerFile { path: "mcp_config.json", fields: "{}" }), plugin: None },
    // The Copilot agent in VS Code, which shares this folder with Copilot CLI.
    App { id: "vscode", home: &[("COPILOT_HOME", ""), ("HOME", ".copilot")], servers: Servers::File(config::ServerFile { path: "mcp-config.json", fields: r#"{"type": "stdio", "tools": ["*"]}"# }), plugin: None },
];

/// One file to change. Nothing is written until `apply`.
#[derive(Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    /// `None` deletes the file.
    pub after: Option<String>,
}

impl App {
    /// The app's own folder, given how to look up an environment variable.
    fn home(&self, var: impl Fn(&str) -> Option<PathBuf>) -> Result<PathBuf> {
        let set = |name: &str| var(name).filter(|p| !p.as_os_str().is_empty());
        let (dir, under) = self.home.iter().find_map(|(name, under)| Some((set(name)?, under))).context("HOME is not set")?;
        Ok(if under.is_empty() { dir } else { dir.join(under) })
    }

    /// The skill file.
    pub fn skill_path(&self, var: impl Fn(&str) -> Option<PathBuf>) -> Result<PathBuf> {
        Ok(self.home(var)?.join("skills/showtell/SKILL.md"))
    }
}

/// The change that puts the current skill text in `path`. `exe` is the installed `showtell`, and
/// `mcp` says that the app has its server.
pub fn install(path: &Path, exe: &Path, mcp: bool) -> Result<Change> {
    let (skill, more) = (include_str!("skill.md"), if mcp { MCP_SKILL } else { "" });
    let block = format!("{BEGIN}\n{skill}{more}\nIf `showtell` is not on PATH, run `{}`.\n{END}", exe.display());
    let before = read(path)?;
    let after = match &before {
        None => format!("{FRONTMATTER}{block}\n"),
        Some(text) => {
            let (head, tail) = around_block(text, path)?.unwrap_or((text, "\n"));
            format!("{head}{block}{tail}")
        }
    };
    Ok(Change { path: path.into(), before, after: Some(after) })
}

/// The change that takes showtell's block out of `path`, and the file with it when what is left is
/// as showtell wrote it.
pub fn remove(path: &Path) -> Result<Change> {
    let before = read(path)?;
    let after = match &before {
        None => None,
        Some(text) => {
            let (head, tail) = around_block(text, path)?.unwrap_or((text, ""));
            let rest = format!("{head}{}", tail.strip_prefix('\n').unwrap_or(tail));
            (!["", FRONTMATTER.trim()].contains(&rest.trim())).then_some(rest)
        }
    };
    Ok(Change { path: path.into(), before, after })
}

impl Change {
    pub fn is_needed(&self) -> bool {
        self.before != self.after
    }

    /// Makes the change. The file as it was before the first change is kept beside it, and the
    /// path of a backup made now is returned.
    pub fn apply(&self) -> Result<Option<PathBuf>> {
        if !self.is_needed() {
            return Ok(None);
        }
        // A skill file kept in a dotfiles folder is a link, which the rename must not replace.
        let path = self.path.canonicalize().unwrap_or_else(|_| self.path.clone());
        let dir = path.parent().context("the skill file has no folder")?;
        let Some(after) = &self.after else {
            std::fs::remove_file(&self.path).with_context(|| format!("deleting {}", self.path.display()))?;
            // Fails, as it should, when the folder holds anything else.
            let _ = self.path.parent().map(std::fs::remove_dir);
            return Ok(None);
        };
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let backup = suffixed(&path, ".showtell-backup");
        let backup = match &self.before {
            Some(before) if !backup.exists() => {
                std::fs::write(&backup, before).with_context(|| format!("writing {}", backup.display()))?;
                Some(backup)
            }
            _ => None,
        };
        let part = suffixed(&path, &format!(".{}.part", std::process::id()));
        std::fs::write(&part, after).with_context(|| format!("writing {}", part.display()))?;
        std::fs::rename(&part, &path).with_context(|| format!("writing {}", path.display()))?;
        Ok(backup)
    }
}

fn read(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// The text before and after showtell's block. `None` for a file of showtell's whose block was taken
/// out, which a removal leaves when the user had changed the rest.
fn around_block<'a>(text: &'a str, path: &Path) -> Result<Option<(&'a str, &'a str)>> {
    let split = text.split_once(BEGIN).and_then(|(head, rest)| rest.split_once(END).map(|(_, tail)| (head, tail)));
    let frontmatter = text.strip_prefix("---\n").and_then(|r| r.split_once("\n---")).map_or("", |(inside, _)| inside);
    match split {
        Some((head, tail)) if !head.contains(END) && !tail.contains(BEGIN) && !tail.contains(END) => Ok(Some((head, tail))),
        None if frontmatter.lines().any(|l| l == "name: showtell") && !text.contains(BEGIN) && !text.contains(END) => Ok(None),
        _ => bail!("{} does not have one showtell block, so showtell left it alone. Move the file away and try again", path.display()),
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Home {
            let dir = std::env::temp_dir().join(format!("showtell-skill-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Home(dir)
        }

        fn skill(&self) -> PathBuf {
            APPS[0].skill_path(|v| (v == "HOME").then(|| self.0.clone())).unwrap()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn exe(n: &str) -> PathBuf {
        format!("/opt/{n}/showtell").into()
    }

    #[test]
    fn each_app_has_its_own_folder_which_its_variable_moves() {
        let vars = |v: &str| match v {
            "HOME" => Some("/home/me".into()),
            "CODEX_HOME" => Some("/elsewhere".into()),
            "CLAUDE_CONFIG_DIR" => Some("".into()),
            // Gemini CLI's variable stands for the home folder, which holds `.gemini`.
            "GEMINI_CLI_HOME" => Some("/isolated".into()),
            _ => None,
        };
        let paths: Vec<String> = APPS.iter().map(|a| a.skill_path(vars).unwrap().display().to_string()).collect();
        let folders = ["/home/me/.claude", "/elsewhere", "/home/me/.cursor", "/isolated/.gemini", "/home/me/.codeium/windsurf", "/home/me/.copilot"];
        assert_eq!(paths, folders.map(|f| format!("{f}/skills/showtell/SKILL.md")));
        assert!(APPS.iter().all(|a| a.skill_path(|_| None).is_err()));
        assert_eq!(APPS[5].skill_path(|v| (v == "COPILOT_HOME").then(|| "/c".into())).unwrap(), Path::new("/c/skills/showtell/SKILL.md"));
    }

    #[test]
    fn installing_twice_changes_nothing_and_removing_leaves_nothing() {
        let home = Home::new("twice");
        let path = home.skill();
        install(&path, &exe("a"), false).unwrap().apply().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("---\nname: showtell\n") && text.contains("run `/opt/a/showtell`"), "{text}");
        assert!(!install(&path, &exe("a"), false).unwrap().is_needed());

        remove(&path).unwrap().apply().unwrap();
        assert!(!path.parent().unwrap().exists());
        assert!(!remove(&path).unwrap().is_needed());
    }

    #[test]
    fn text_around_the_block_survives_an_update_and_a_removal() {
        let home = Home::new("edits");
        let path = home.skill();
        install(&path, &exe("a"), false).unwrap().apply().unwrap();
        let mine = std::fs::read_to_string(&path).unwrap().replace("name: showtell\n", "name: showtell\nmodel: opus\n") + "\nMy own note.\n";
        std::fs::write(&path, &mine).unwrap();

        let backup = install(&path, &exe("b"), false).unwrap().apply().unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), mine);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), mine.replace("/opt/a/", "/opt/b/"));
        // The backup stays the file as it was before showtell first changed it.
        assert_eq!(install(&path, &exe("c"), false).unwrap().apply().unwrap(), None);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), mine);

        remove(&path).unwrap().apply().unwrap();
        let left = std::fs::read_to_string(&path).unwrap();
        assert!(left.contains("model: opus") && left.ends_with("My own note.\n") && !left.contains("showtell latest"), "{left}");
    }

    #[test]
    fn edits_to_the_frontmatter_survive_a_removal_and_a_new_install() {
        let home = Home::new("frontmatter");
        let path = home.skill();
        for (from, to) in [("Read the user's", "My own words."), ("description:", "allowed-tools: Bash(showtell:*)\ndescription:"), ("---\n\n", "---\nMy first line.\n\n")] {
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
            install(&path, &exe("a"), false).unwrap().apply().unwrap();
            let text = std::fs::read_to_string(&path).unwrap();
            let mine = text.replace(from, to);
            assert_ne!(mine, text);
            std::fs::write(&path, &mine).unwrap();

            remove(&path).unwrap().apply().unwrap();
            let left = std::fs::read_to_string(&path).unwrap();
            assert_eq!(left, mine[..mine.find(BEGIN).unwrap()], "only the block goes");
            assert!(!remove(&path).unwrap().is_needed());
            install(&path, &exe("a"), false).unwrap().apply().unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), mine);
        }
    }

    #[test]
    fn a_file_showtell_did_not_write_is_left_alone() {
        let home = Home::new("foreign");
        let path = home.skill();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for text in ["another tool's skill", "---\nname: screenshots\n---\n\nname: showtell\n", "<!-- showtell:begin -->\nno end", "<!-- showtell:end --> <!-- showtell:begin -->"] {
            std::fs::write(&path, text).unwrap();
            assert!(install(&path, &exe("a"), false).is_err() && remove(&path).is_err(), "{text}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_skill_file_stays_a_link() {
        let home = Home::new("link");
        let (path, real) = (home.skill(), home.0.join("dotfiles.md"));
        install(&path, &exe("a"), false).unwrap().apply().unwrap();
        std::fs::rename(&path, &real).unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        install(&path, &exe("b"), false).unwrap().apply().unwrap();
        assert!(path.is_symlink());
        assert!(std::fs::read_to_string(&real).unwrap().contains("/opt/b/"));
    }
}
