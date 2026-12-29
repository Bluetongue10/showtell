//! `showtell integrate`, run against stand-ins for the apps' programs. They keep their list of
//! servers where the real ones do, in the shape the real ones gave it (Claude Code 2.1.353 and
//! codex-cli 0.177.4). Their plugin commands keep what is installed in `market` and `plugin`, and print what
//! `claude plugin list --json` and `codex plugin list --json` printed.
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use common::Lib;

const EXE: &str = env!("CARGO_BIN_EXE_showtell");

const CLAUDE: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
if [ "$1" = plugin ]; then
	[ -e "$HOME/no-plugin-$2" ] && { echo "plugin $2 failed" >&2; exit 1; }
	market="$HOME/market"
	case "$2 $3" in
	"marketplace list") if [ -e "$market" ]; then printf '[{"name":"showtell","source":"directory","path":"%s","installLocation":"%s"}]\n' "$(cat "$market")" "$(cat "$market")"; else echo '[]'; fi; exit ;;
	"marketplace add") echo "$4" > "$market"; exit ;;
	"marketplace remove") rm -f "$market"; exit ;;
	"list "*) if [ -e "$HOME/plugin" ]; then echo '[{"id":"showtell@showtell","version":"0.1.0","scope":"user","enabled":true}]'; else echo '[]'; fi; exit ;;
	"install "*) touch "$HOME/plugin"; exit ;;
	"uninstall "*) rm -f "$HOME/plugin"; exit ;;
	esac
	exit 2
fi
list="$HOME/.claude.json"
case "$2" in
remove)
	[ -e "$list" ] || { echo 'No MCP server named "showtell" in user scope' >&2; exit 1; }
	rm "$list"; exit ;;
esac
[ -e "$list" ] && { echo "MCP server showtell already exists in user config" >&2; exit 1; }
[ -e "$HOME/no-$2" ] && { echo "no space left" >&2; exit 1; }
[ "$2" = add-json ] && { printf '{"mcpServers":{"showtell":%s}}' "$6" > "$list"; exit; }
shift 5
while [ "$1" != -- ]; do env="$env${env:+,}\"${2%%=*}\":\"${2#*=}\""; shift 2; done
printf '{"mcpServers":{"showtell":{"type":"stdio","command":"%s","args":["%s"],"env":{%s}}}}' "$2" "$3" "$env" > "$list"
"#;

const CODEX: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
if [ "$1" = plugin ]; then
	[ -e "$HOME/no-plugin-$2" ] && { echo "plugin $2 failed" >&2; exit 1; }
	market="$HOME/market"
	case "$2 $3" in
	"marketplace list") if [ -e "$market" ]; then printf '{"marketplaces":[{"name":"showtell","root":"%s"}]}\n' "$(cat "$market")"; else echo '{"marketplaces":[]}'; fi; exit ;;
	"marketplace add") echo "$4" > "$market"; exit ;;
	"marketplace remove") rm -f "$market"; exit ;;
	"list "*) if [ -e "$HOME/plugin" ]; then echo '{"installed":[{"pluginId":"showtell@showtell","version":"0.1.0"}]}'; else echo '{"installed":[]}'; fi; exit ;;
	"add "*) echo "$3" >> "$HOME/plugin"; exit ;;
	"remove "*) rm -f "$HOME/plugin"; exit ;;
	esac
	exit 2
fi
list="$HOME/codex.json"
case "$2" in
get)
	[ -e "$list" ] && { cat "$list"; exit; }
	# Codex lists the server of a plugin as its own.
	[ -e "$HOME/plugin" ] && { echo '{"name":"showtell","enabled":true,"transport":{"type":"stdio","command":"/in/the/plugin/showtell","args":["mcp"],"env":null}}'; exit; }
	echo "Error: No MCP server named 'showtell' found." >&2; exit 1 ;;
remove)
	rm -f "$list" "$HOME/.codex/config.toml"; exit ;;
esac
[ -e "$HOME/no-$2" ] && { echo "no space left" >&2; exit 1; }
shift 3
env=
while [ "$1" != -- ]; do env="$env${env:+,}\"${2%%=*}\":\"${2#*=}\""; shift 2; done
[ -n "$env" ] && env="{$env}"
printf '{"name":"showtell","enabled":true,"transport":{"type":"stdio","command":"%s","args":["%s"],"env":%s}}' "$2" "$3" "${env:-null}" > "$list"
mkdir -p "$HOME/.codex"; printf '[mcp_servers.showtell]\n' > "$HOME/.codex/config.toml"
"#;

/// Each app, its stand-in, where that keeps its list, the folder of the skill, and the commands
/// the spec names.
const APPS: [(&str, &str, &str, &str, &str, &str, &str); 2] = [
    ("claude-code", "claude", CLAUDE, ".claude.json", ".claude", "claude mcp add -s user showtell", "claude mcp remove -s user showtell"),
    ("codex", "codex", CODEX, "codex.json", ".codex", "codex mcp add showtell", "codex mcp remove showtell"),
];

struct Home {
    lib: Lib,
    home: PathBuf,
}

struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl Home {
    fn new() -> Home {
        let lib = Lib::new();
        let home = lib.0.join("no-home");
        std::fs::create_dir_all(lib.0.join("bin")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        Home { lib, home }
    }

    fn program(&self, name: &str, script: &str) {
        let path = self.lib.0.join("bin").join(name);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Runs `showtell integrate`, with only the stand-ins on PATH.
    fn integrate(&self, args: &[&str], library: Option<&str>) -> Ran {
        let mut c = self.lib.command(&[&["integrate"], args].concat());
        c.env("PATH", self.lib.0.join("bin"));
        for name in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "GEMINI_CLI_HOME", "COPILOT_HOME", "SHOWTELL_LIBRARY"] {
            c.env_remove(name);
        }
        if let Some(dir) = library {
            c.env("SHOWTELL_LIBRARY", dir);
        }
        let out = c.output().unwrap();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        Ran { code: out.status.code().unwrap(), out: text(out.stdout), err: text(out.stderr) }
    }
}

#[test]
fn integrate_registers_the_server_and_writes_the_skill_and_remove_undoes_both() {
    for (app, program, script, list, dir, add, remove) in APPS {
        let h = Home::new();
        h.program(program, script);
        let (list, skill) = (h.home.join(list), h.home.join(dir).join("skills/showtell/SKILL.md"));

        let dry = h.integrate(&[app, "--dry-run"], None);
        let start = format!("would run {add} -- {EXE} mcp\nwould create {}\n\n---\nname: showtell", skill.display());
        assert!(dry.out.starts_with(&start), "{}", dry.out);
        assert!(!list.exists() && !h.home.join(dir).exists(), "--dry-run writes nothing");

        let first = h.integrate(&[app], None);
        assert_eq!((first.code, first.out), (0, format!("ran {add} -- {EXE} mcp\ncreated {}\n", skill.display())));
        let (entry, text) = (std::fs::read_to_string(&list).unwrap(), std::fs::read_to_string(&skill).unwrap());
        assert!(dry.out.ends_with(&text) && text.contains("`search_transcripts`") && text.contains(&format!("run `{EXE}`")), "{text}");

        let again = h.integrate(&[app], None);
        assert_eq!(again.out, format!("the MCP server is already registered with {program}\nalready up to date: {}\n", skill.display()));
        assert_eq!((std::fs::read_to_string(&list).unwrap(), std::fs::read_to_string(&skill).unwrap()), (entry, text));

        let dry = h.integrate(&[app, "--remove", "--dry-run"], None);
        assert_eq!(dry.out, format!("would run {remove}\nwould delete {}\n", skill.display()));
        assert!(list.exists() && skill.exists());
        let gone = h.integrate(&[app, "--remove"], None);
        assert_eq!((gone.code, gone.out), (0, format!("ran {remove}\ndeleted {}\n", skill.display())));
        assert!(!list.exists() && !skill.parent().unwrap().exists());
        let again = h.integrate(&[app, "--remove"], None);
        assert_eq!(again.out, format!("the MCP server is not registered with {program}\nnothing to remove: {}\n", skill.display()));
    }
    assert_eq!(Home::new().integrate(&["emacs"], None).code, 2);
}

#[test]
fn an_entry_for_a_binary_that_moved_is_replaced_and_keeps_its_variables() {
    for (app, program, script, list, _, add, remove) in APPS {
        let h = Home::new();
        h.program(program, script);
        h.integrate(&[app], Some("/my recordings"));
        let list = h.home.join(list);
        let old = std::fs::read_to_string(&list).unwrap().replace(EXE, "/old/showtell");
        assert!(old.contains(r#"{"SHOWTELL_LIBRARY":"/my recordings"}"#), "{old}");
        std::fs::write(&list, &old).unwrap();

        let moved = h.integrate(&[app], None);
        // `codex mcp add` takes the place of the entry that is there.
        let remove = if app == "codex" { String::new() } else { format!("ran {remove}\n") };
        assert!(moved.out.starts_with(&format!("{remove}ran {add} --env 'SHOWTELL_LIBRARY=/my recordings' -- {EXE} mcp\n")), "{}", moved.out);
        assert_eq!(std::fs::read_to_string(&list).unwrap(), old.replace("/old/showtell", EXE));
        assert!(h.integrate(&[app], None).out.starts_with("the MCP server is already registered"));
    }
}

#[test]
fn an_entry_outlives_a_registration_that_fails() {
    for (app, program, script, list, _, add, _) in APPS {
        let h = Home::new();
        h.program(program, script);
        h.integrate(&[app], Some("/my recordings"));
        let list = h.home.join(list);
        let text = std::fs::read_to_string(&list).unwrap();
        // With a variable and a field that showtell does not write.
        let old = text.replace(EXE, "/old/showtell").replace(r#""env":{"#, r#""timeout":4000,"env":{"RUST_LOG":"it's debug","#);
        std::fs::write(&list, &old).unwrap();
        let entries = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&list).unwrap_or_default()).unwrap_or_default();
        let before = entries();

        std::fs::write(h.home.join("no-add"), "").unwrap();
        let ran = h.integrate(&[app], None);
        assert!(ran.code == 1 && ran.err.contains(&format!("{add} --env")) && ran.err.contains("no space left"), "{}", ran.err);
        assert_eq!(entries(), before, "{app}");

        if app == "claude-code" {
            // Nothing can put it back, so the user gets the command that does.
            std::fs::write(h.home.join("no-add-json"), "").unwrap();
            let ran = h.integrate(&[app], None);
            let command = ran.err.trim().split("run: ").nth(1).unwrap_or_else(|| panic!("{}", ran.err));
            assert!(ran.code == 1 && command.starts_with("claude mcp add-json -s user showtell '{"), "{command}");
            std::fs::remove_file(h.home.join("no-add-json")).unwrap();
            let path = format!("{}:/usr/bin:/bin", h.lib.0.join("bin").display());
            assert!(std::process::Command::new("sh").args(["-c", command]).env("HOME", &h.home).env("PATH", path).status().unwrap().success());
            assert_eq!(entries(), before);
        }

        std::fs::remove_file(h.home.join("no-add")).unwrap();
        assert_eq!(h.integrate(&[app], None).code, 0);
        let env = |v: serde_json::Value| v.pointer("/mcpServers/showtell/env").or(v.pointer("/transport/env")).cloned().unwrap();
        assert_eq!(env(entries()), env(before));
    }
}

#[test]
fn without_the_apps_program_the_skill_names_only_the_commands() {
    let h = Home::new();
    let ran = h.integrate(&["codex"], None);
    assert!(ran.code == 0 && ran.out.starts_with("codex is not on PATH, so the MCP server was not registered\ncreated "), "{}", ran.out);
    let text = std::fs::read_to_string(h.home.join(".codex/skills/showtell/SKILL.md")).unwrap();
    assert!(text.contains("showtell latest") && !text.contains("search_transcripts"), "{text}");
    assert!(h.integrate(&["codex", "--remove"], None).out.starts_with("codex is not on PATH, so its MCP servers were not checked\ndeleted "));
}

#[test]
fn a_registration_that_fails_is_reported_and_leaves_the_apps_list_alone() {
    let h = Home::new();
    h.program("codex", "#!/bin/sh\necho 'config.toml: unclosed array' >&2\nexit 1\n");
    for args in [&["codex"][..], &["codex", "--remove"]] {
        let ran = h.integrate(args, None);
        assert!(ran.code == 1 && ran.err.contains("unclosed array"), "{} {}", ran.out, ran.err);
    }

    h.program("claude", CLAUDE);
    let list = h.home.join(".claude.json");
    std::fs::write(&list, "{ not json").unwrap();
    let ran = h.integrate(&["claude-code"], None);
    assert!(ran.code == 1 && ran.err.contains(".claude.json is not valid JSON"), "{}", ran.err);
    assert_eq!(std::fs::read_to_string(&list).unwrap(), "{ not json");
    let text = std::fs::read_to_string(h.home.join(".claude/skills/showtell/SKILL.md")).unwrap();
    assert!(!text.contains("search_transcripts"), "{text}");
}

#[test]
fn nothing_is_registered_when_the_skill_file_is_someone_elses() {
    let h = Home::new();
    h.program("claude", CLAUDE);
    let skill = h.home.join(".claude/skills/showtell/SKILL.md");
    std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
    std::fs::write(&skill, "another tool's skill").unwrap();
    let ran = h.integrate(&["claude-code"], None);
    assert!(ran.code == 1 && ran.err.contains("does not have one showtell block"), "{}", ran.err);
    assert!(!h.home.join(".claude.json").exists());
}

// The apps whose file of servers showtell writes.

/// Each app, its file of servers and the folder of its skill in the home folder, and what its entry has besides
/// the command and its argument. They are where each app's documentation puts them.
const FILES: [(&str, &str, &str, &str); 4] = [
    ("cursor", ".cursor/mcp.json", ".cursor", r#"{"type":"stdio"}"#),
    ("gemini", ".gemini/settings.json", ".gemini", "{}"),
    ("windsurf", ".codeium/windsurf/mcp_config.json", ".codeium/windsurf", "{}"),
    ("vscode", ".copilot/mcp-config.json", ".copilot", r#"{"type":"stdio","tools":["*"]}"#),
];

/// A file of servers as a user has it: another server, and a setting that is not about servers.
const THEIRS: &str = "{\n    \"theme\": \"dark\",\n    \"mcpServers\": {\n        \"github\": { \"command\": \"github-mcp\", \"env\": { \"TOKEN\": \"secret\" } }\n    }\n}\n";

fn json(path: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&read(path)).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn the_server_goes_into_the_apps_file_beside_its_other_servers_and_remove_takes_only_it_out() {
    for (app, file, dir, fields) in FILES {
        let h = Home::new();
        let (list, skill) = (h.home.join(file), h.home.join(dir).join("skills/showtell/SKILL.md"));
        std::fs::create_dir_all(list.parent().unwrap()).unwrap();
        std::fs::write(&list, THEIRS).unwrap();
        let mut want: serde_json::Value = serde_json::from_str(fields).unwrap();
        want["command"] = EXE.into();
        want["args"] = serde_json::json!(["mcp"]);

        let dry = h.integrate(&[app, "--dry-run"], None);
        let shown: String = dry.out.lines().skip(1).take_while(|l| !l.starts_with("would create")).collect();
        assert!(dry.out.starts_with(&format!("would add the MCP server to {}\n\"showtell\": {{", list.display())), "{}", dry.out);
        assert_eq!(serde_json::from_str::<serde_json::Value>(shown.trim_start_matches("\"showtell\": ")).unwrap(), want, "{app}");
        assert!(dry.out.contains(&format!("would create {}\n\n---\nname: showtell", skill.display())) && !dry.out.contains("secret"), "{}", dry.out);
        assert!(read(&list) == THEIRS && !skill.exists(), "--dry-run writes nothing");

        let first = h.integrate(&[app], None);
        let backup = format!("{}.showtell-backup", list.display());
        assert_eq!((first.code, first.out), (0, format!("added the MCP server to {}\nkept the file as it was in {backup}\ncreated {}\n", list.display(), skill.display())), "{}", first.err);
        let (text, now) = (read(&list), json(&list));
        assert_eq!(now["mcpServers"]["showtell"], want, "{app}");
        assert_eq!((&now["theme"], &now["mcpServers"]["github"]), (&"dark".into(), &serde_json::json!({ "command": "github-mcp", "env": { "TOKEN": "secret" } })));
        assert!(text.starts_with("{\n    \"theme\": \"dark\",\n    \"mcpServers\": {\n        \"github\": {"), "the order and the indent stay: {text}");
        assert_eq!(read(&backup), THEIRS);
        assert!(read(&skill).contains("`get_brief`"), "the skill names the tools");

        let again = h.integrate(&[app], None);
        assert_eq!(again.out, format!("the MCP server is already in {}\nalready up to date: {}\n", list.display(), skill.display()));
        assert_eq!(read(&list), text);

        let dry = h.integrate(&[app, "--remove", "--dry-run"], None);
        assert_eq!(dry.out, format!("would take the MCP server out of {}\nwould delete {}\n", list.display(), skill.display()));
        assert!(read(&list) == text && skill.exists());
        let gone = h.integrate(&[app, "--remove"], None);
        assert_eq!((gone.code, gone.out), (0, format!("took the MCP server out of {}\ndeleted {}\n", list.display(), skill.display())), "{}", gone.err);
        assert_eq!(json(&list), serde_json::from_str::<serde_json::Value>(THEIRS).unwrap(), "only showtell's entry went");
        assert!(!skill.parent().unwrap().exists());
        let again = h.integrate(&[app, "--remove"], None);
        assert_eq!(again.out, format!("the MCP server is not in {}\nnothing to remove: {}\n", list.display(), skill.display()));
        assert_eq!(read(&backup), THEIRS, "the backup is the file as it was before showtell first changed it");
    }
}

#[test]
fn a_file_of_servers_that_showtell_made_goes_when_its_server_does() {
    for (app, file, _, _) in FILES {
        let h = Home::new();
        let list = h.home.join(file);
        let first = h.integrate(&[app], Some("/my recordings"));
        assert!(first.code == 0 && first.out.starts_with(&format!("added the MCP server to {}\ncreated ", list.display())), "{}", first.err);
        assert_eq!(json(&list)["mcpServers"]["showtell"]["env"], serde_json::json!({ "SHOWTELL_LIBRARY": "/my recordings" }), "{app}");

        // A run without the variable, as from another shell, keeps it. A moved binary is replaced.
        std::fs::write(&list, read(&list).replace(EXE, "/old/showtell")).unwrap();
        let moved = h.integrate(&[app], None);
        assert!(moved.out.starts_with(&format!("added the MCP server to {}\nkept the file as it was in ", list.display())), "{}", moved.out);
        let entry = &json(&list)["mcpServers"]["showtell"];
        assert_eq!((&entry["command"], &entry["env"]["SHOWTELL_LIBRARY"]), (&EXE.into(), &"/my recordings".into()));

        let gone = h.integrate(&[app, "--remove"], None);
        assert!(gone.out.starts_with(&format!("took the MCP server out of {} and deleted the file, which held nothing else\n", list.display())), "{}", gone.out);
        assert!(!list.exists());
    }
}

#[test]
fn a_file_of_servers_that_is_not_plain_json_is_left_alone_and_the_skill_names_only_the_commands() {
    for (app, file, dir, _) in FILES {
        let h = Home::new();
        let list = h.home.join(file);
        std::fs::create_dir_all(list.parent().unwrap()).unwrap();
        let mine = "{\n  // my servers\n  \"mcpServers\": {},\n}\n";
        std::fs::write(&list, mine).unwrap();
        let ran = h.integrate(&[app], None);
        assert!(ran.code == 1 && ran.err.contains(&format!("{} is not plain JSON, so showtell left it alone", list.display())), "{}", ran.err);
        assert_eq!(read(&list), mine);
        let text = read(h.home.join(dir).join("skills/showtell/SKILL.md"));
        assert!(text.contains("showtell latest") && !text.contains("get_brief"), "{text}");
        let ran = h.integrate(&[app, "--remove"], None);
        assert!(ran.code == 1 && ran.err.contains("is not plain JSON"), "{}", ran.err);
        assert_eq!(read(&list), mine);
        assert!(!list.with_extension("json.showtell-backup").exists());
    }
}

#[test]
fn nothing_goes_into_the_file_of_servers_when_the_skill_file_is_someone_elses() {
    for (app, file, dir, _) in FILES {
        let h = Home::new();
        let skill = h.home.join(dir).join("skills/showtell/SKILL.md");
        std::fs::create_dir_all(skill.parent().unwrap()).unwrap();
        std::fs::write(&skill, "another tool's skill").unwrap();
        let ran = h.integrate(&[app], None);
        assert!(ran.code == 1 && ran.err.contains("does not have one showtell block"), "{}", ran.err);
        assert!(!h.home.join(file).exists() && read(&skill) == "another tool's skill");
        assert_eq!(h.integrate(&[app, "--plugin"], None).code, 1, "only Claude Code and Codex have a plugin");
    }
}

#[test]
fn the_apps_variable_moves_its_folder() {
    let h = Home::new();
    let moved = h.home.join("elsewhere");
    for (app, var, file) in [("gemini", "GEMINI_CLI_HOME", ".gemini/settings.json"), ("vscode", "COPILOT_HOME", "mcp-config.json")] {
        let mut c = h.lib.command(&["integrate", app]);
        c.env("PATH", h.lib.0.join("bin")).env(var, &moved);
        let out = c.output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(json(&moved.join(file))["mcpServers"]["showtell"]["command"], EXE);
    }
    assert!(!h.home.join(".gemini").exists() && !h.home.join(".copilot").exists());
}

// `showtell integrate <app> --plugin`

/// Each app, its program, the folder its plugin is in, the files showtell writes there in the order it names
/// them, and the commands the spec names.
struct Plug {
    app: &'static str,
    program: &'static str,
    script: &'static str,
    root: &'static str,
    files: [&'static str; 7],
    add: &'static str,
    install: &'static str,
    uninstall: &'static str,
    unmarket: &'static str,
}

const PLUGS: [Plug; 2] = [
    Plug {
        app: "claude-code",
        program: "claude",
        script: CLAUDE,
        root: ".claude/showtell-plugin",
        files: [
            ".claude-plugin/marketplace.json",
            "plugins/claude-code/.claude-plugin/plugin.json",
            "plugins/claude-code/skills/showtell/SKILL.md",
            "plugins/claude-code/commands/latest.md",
            "plugins/claude-code/commands/find.md",
            "plugins/claude-code/commands/marks.md",
            "plugins/claude-code/.mcp.json",
        ],
        add: "claude plugin marketplace add",
        install: "claude plugin install showtell@showtell",
        uninstall: "claude plugin uninstall showtell@showtell",
        unmarket: "claude plugin marketplace remove showtell",
    },
    Plug {
        app: "codex",
        program: "codex",
        script: CODEX,
        root: ".codex/showtell-plugin",
        // Codex has no commands of a plugin, so three files fewer than Claude Code's six, and one more for its server.
        files: [
            ".agents/plugins/marketplace.json",
            "plugins/codex/.codex-plugin/plugin.json",
            "plugins/codex/skills/showtell/SKILL.md",
            "plugins/codex/.mcp.json",
            "",
            "",
            "",
        ],
        add: "codex plugin marketplace add",
        install: "codex plugin add showtell@showtell",
        uninstall: "codex plugin remove showtell@showtell",
        unmarket: "codex plugin marketplace remove showtell",
    },
];

impl Plug {
    fn files(&self) -> Vec<&'static str> {
        self.files.iter().copied().filter(|f| !f.is_empty()).collect()
    }

    fn setup(&self) -> (Home, PathBuf) {
        let h = Home::new();
        h.program(self.program, self.script);
        let root = h.home.join(self.root);
        (h, root)
    }

    /// What a first install prints.
    fn created(&self, root: &std::path::Path) -> String {
        self.files().iter().map(|f| format!("created {}\n", root.join(f).display())).collect()
    }

    fn installed(&self, h: &Home) -> bool {
        h.home.join("plugin").exists()
    }
}

fn read(path: impl AsRef<std::path::Path>) -> String {
    std::fs::read_to_string(path.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", path.as_ref().display()))
}

#[test]
fn a_plugin_is_written_and_installed_and_remove_takes_it_out_again() {
    for p in PLUGS {
        let (h, root) = p.setup();
        let (r, market) = (root.display(), h.home.join("market"));

        let dry = h.integrate(&[p.app, "--plugin", "--dry-run"], None);
        let would: String = p.files().iter().map(|f| format!("would create {}\n", root.join(f).display())).collect();
        assert_eq!((dry.code, dry.out), (0, format!("{would}would run {} {r}\nwould run {}\n", p.add, p.install)), "{}", dry.err);
        assert!(!h.home.join(p.root.split('/').next().unwrap()).exists() && !market.exists(), "--dry-run writes nothing");

        let first = h.integrate(&[p.app, "--plugin"], None);
        assert_eq!((first.code, first.out), (0, format!("{}ran {} {r}\nran {}\n", p.created(&root), p.add, p.install)), "{}", first.err);
        assert_eq!(read(&market).trim(), root.display().to_string());
        assert!(p.installed(&h));
        let server: serde_json::Value = serde_json::from_str(&read(root.join(p.files().last().unwrap()))).unwrap();
        assert_eq!(server["mcpServers"]["showtell"], serde_json::json!({ "command": EXE, "args": ["mcp"] }));
        let skill = read(root.join(p.files()[2]));
        assert!(skill.starts_with("---\nname: showtell\n") && skill.contains("showtell marks"), "{skill}");

        let again = h.integrate(&[p.app, "--plugin"], None);
        assert_eq!((again.code, again.out), (0, format!("already up to date: {r}\nthe plugin is already installed in {}\n", p.program)));

        let dry = h.integrate(&[p.app, "--plugin", "--remove", "--dry-run"], None);
        let would: String = p.files().iter().map(|f| format!("would delete {}\n", root.join(f).display())).collect();
        assert_eq!(dry.out, format!("would run {}\nwould run {}\n{would}", p.uninstall, p.unmarket));
        assert!(p.installed(&h) && root.join(p.files()[0]).exists());

        let gone = h.integrate(&[p.app, "--plugin", "--remove"], None);
        let deleted: String = p.files().iter().map(|f| format!("deleted {}\n", root.join(f).display())).collect();
        assert_eq!((gone.code, gone.out), (0, format!("ran {}\nran {}\n{deleted}", p.uninstall, p.unmarket)), "{}", gone.err);
        assert!(!p.installed(&h) && !market.exists() && !root.exists(), "nothing is left of the plugin");

        let again = h.integrate(&[p.app, "--plugin", "--remove"], None);
        assert_eq!(again.out, format!("the plugin is not installed in {}\nnothing to remove: {r}\n", p.program));
    }
}

#[test]
fn the_plugin_replaces_the_server_and_skill_file_that_integrate_wrote() {
    for (p, (_, _, _, list, _, _, remove)) in PLUGS.iter().zip(APPS) {
        let (h, root) = p.setup();
        let (list, skill) = (h.home.join(list), h.home.join(p.root.split('/').next().unwrap()).join("skills/showtell/SKILL.md"));
        h.integrate(&[p.app], None);
        assert!(list.exists() && skill.exists());

        let ran = h.integrate(&[p.app, "--plugin"], None);
        let tail = format!("ran {}\nran {remove}\ndeleted {}\n", p.install, skill.display());
        assert!(ran.code == 0 && ran.out.starts_with(&p.created(&root)) && ran.out.ends_with(&tail.replacen(&format!("ran {}\n", p.install), &format!("ran {} {}\nran {}\n", p.add, root.display(), p.install), 1)), "{}\n{}", ran.out, ran.err);
        assert!(!list.exists() && !skill.exists() && p.installed(&h));

        // Nothing is left to replace, and `integrate` without the flag is the way back.
        assert!(h.integrate(&[p.app, "--plugin"], None).out.starts_with("already up to date"));
        let back = h.integrate(&[p.app], None);
        assert_eq!(back.code, 0, "{}", back.err);
        assert!(list.exists() && skill.exists());
    }
}

#[test]
fn a_moved_binary_changes_the_server_in_the_plugin_and_codex_installs_the_plugin_again() {
    for p in PLUGS {
        let (h, root) = p.setup();
        h.integrate(&[p.app, "--plugin"], Some("/my recordings"));
        let server = root.join(p.files().last().unwrap());
        let old = read(&server).replace(EXE, "/old/showtell");
        assert!(old.contains(r#""SHOWTELL_LIBRARY": "/my recordings""#), "{old}");
        std::fs::write(&server, &old).unwrap();

        let moved = h.integrate(&[p.app, "--plugin"], None);
        let reinstall = if p.app == "codex" { format!("ran {}\n", p.install) } else { format!("the plugin is already installed in {}\n", p.program) };
        let backup = format!("{}.showtell-backup", server.display());
        assert_eq!((moved.code, moved.out), (0, format!("updated {}\nkept the file as it was in {backup}\n{reinstall}", server.display())), "{}", moved.err);
        assert_eq!(read(&server), old.replace("/old/showtell", EXE), "the library is kept");
        assert_eq!(read(&backup), old);
        assert!(h.integrate(&[p.app, "--plugin"], None).out.starts_with("already up to date"));
    }
}

#[test]
fn a_marketplace_or_folder_that_is_someone_elses_stops_the_install_with_nothing_changed() {
    for p in PLUGS {
        let (h, root) = p.setup();
        std::fs::write(h.home.join("market"), "/elsewhere").unwrap();
        let ran = h.integrate(&[p.app, "--plugin"], None);
        assert!(ran.code == 1 && ran.err.contains("marketplace named showtell from /elsewhere") && ran.out.is_empty(), "{} {}", ran.out, ran.err);
        assert!(!root.exists() && !p.installed(&h));
        // Removing leaves a marketplace that showtell did not add.
        let gone = h.integrate(&[p.app, "--plugin", "--remove"], None);
        assert_eq!((gone.code, read(h.home.join("market"))), (0, "/elsewhere".into()), "{}", gone.err);
        std::fs::remove_file(h.home.join("market")).unwrap();

        let manifest = root.join(p.files()[0]);
        std::fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        std::fs::write(&manifest, r#"{"name":"another"}"#).unwrap();
        let ran = h.integrate(&[p.app, "--plugin"], None);
        assert!(ran.code == 1 && ran.err.contains("is not showtell's") && ran.out.is_empty(), "{} {}", ran.out, ran.err);
        assert_eq!(read(&manifest), r#"{"name":"another"}"#);
        assert!(!h.home.join("market").exists() && !root.join(p.files()[2]).exists());
    }
}

#[test]
fn a_failed_command_is_reported_and_the_next_run_does_what_is_left() {
    for p in PLUGS {
        let (h, root) = p.setup();
        // The stand-ins fail a command when a file is there that has its name.
        let verb = p.install.split(' ').nth(2).unwrap();
        std::fs::write(h.home.join(format!("no-plugin-{verb}")), "").unwrap();
        let ran = h.integrate(&[p.app, "--plugin"], None);
        assert!(ran.code == 1 && ran.err.contains(&format!("`{}` failed: plugin {verb} failed", p.install)), "{}\n{}", ran.out, ran.err);
        assert!(root.join(p.files()[0]).exists() && h.home.join("market").exists() && !p.installed(&h));

        std::fs::remove_file(h.home.join(format!("no-plugin-{verb}"))).unwrap();
        let ran = h.integrate(&[p.app, "--plugin"], None);
        assert_eq!((ran.code, ran.out), (0, format!("already up to date: {}\nran {}\n", root.display(), p.install)), "{}", ran.err);

        // The app cannot say what it has: nothing is changed, and the files stay put.
        std::fs::write(h.home.join("no-plugin-marketplace"), "").unwrap();
        let before = read(root.join(p.files()[2]));
        let ran = h.integrate(&[p.app, "--plugin"], None);
        assert!(ran.code == 1 && ran.err.contains("failed: plugin marketplace failed"), "{}", ran.err);
        assert_eq!(read(root.join(p.files()[2])), before);
    }
}

#[test]
fn without_the_apps_program_the_files_are_written_and_the_user_is_told() {
    for p in PLUGS {
        let h = Home::new();
        let root = h.home.join(p.root);
        let ran = h.integrate(&[p.app, "--plugin"], None);
        assert_eq!(ran.code, 0, "{}", ran.err);
        assert_eq!(ran.out, format!("{}{} is not on PATH, so the plugin was not installed. Run this again once it is\n", p.created(&root), p.program));

        let ran = h.integrate(&[p.app, "--plugin", "--remove"], None);
        let deleted: String = p.files().iter().map(|f| format!("deleted {}\n", root.join(f).display())).collect();
        assert_eq!(ran.out, format!("{} is not on PATH, so its plugins were not checked\n{deleted}", p.program));
        assert!(!root.exists());
    }
}

#[test]
fn a_file_of_the_plugin_that_was_edited_stays_when_the_plugin_is_removed() {
    for p in PLUGS {
        let (h, root) = p.setup();
        h.integrate(&[p.app, "--plugin"], None);
        let skill = root.join(p.files()[2]);
        std::fs::write(&skill, read(&skill) + "\nMy own line.\n").unwrap();

        let gone = h.integrate(&[p.app, "--plugin", "--remove"], None);
        assert_eq!(gone.code, 0, "{}", gone.err);
        assert!(gone.out.ends_with(&format!("kept {}, which is not as showtell wrote it\n", skill.display())), "{}", gone.out);
        assert!(!p.installed(&h) && read(&skill).ends_with("My own line.\n"));
        assert!(p.files().iter().filter(|f| root.join(f) != skill).all(|f| !root.join(f).exists()));
    }
}

#[test]
fn the_apps_variable_moves_the_plugin_folder_and_the_library_goes_into_its_server() {
    for p in PLUGS {
        let (h, _) = p.setup();
        let moved = h.home.join("elsewhere");
        let var = if p.app == "codex" { "CODEX_HOME" } else { "CLAUDE_CONFIG_DIR" };
        let mut c = h.lib.command(&["integrate", p.app, "--plugin"]);
        c.env("PATH", h.lib.0.join("bin")).env_remove("CLAUDE_CONFIG_DIR").env_remove("CODEX_HOME").env(var, &moved).env("SHOWTELL_LIBRARY", "/my recordings");
        let out = c.output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let server = moved.join("showtell-plugin").join(p.files().last().unwrap());
        assert!(read(&server).contains("/my recordings"), "{}", read(&server));
        assert!(!h.home.join(p.root).exists());
        assert_eq!(read(h.home.join("market")).trim(), moved.join("showtell-plugin").display().to_string());
    }
}

#[test]
fn the_plugin_skill_names_only_commands_flags_and_tools_that_exist() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let skill = read(repo.join("plugins/claude-code/skills/showtell/SKILL.md"));
    assert_eq!(skill, read(repo.join("plugins/codex/skills/showtell/SKILL.md")));
    let lib = Lib::new();
    let help = |args: &[&str]| lib.run(&[args, &["--help"]].concat()).out;

    // Every `showtell <command> ...` line of the skill, with the flags it passes, is a command that takes them.
    let mut seen = 0;
    for code in skill.split('`').skip(1).step_by(2).filter(|c| c.starts_with("showtell ")) {
        let words: Vec<&str> = code.split_whitespace().skip(1).collect();
        let help = help(&words[..1]);
        assert!(help.contains("Usage: showtell"), "{code}: {help}");
        for flag in words.iter().filter(|w| w.starts_with("--")) {
            assert!(help.contains(flag), "{code}: `showtell {} --help` has no {flag}", words[0]);
        }
        seen += 1;
    }
    assert!(seen >= 9, "{seen} commands");

    // Every tool of the server is in the skill, and nothing else that looks like one, but four arguments.
    // `tests/mcp.rs` holds this list against what the server says.
    let tools: std::collections::BTreeSet<&str> = skill.split('`').skip(1).step_by(2).filter(|c| c.contains('_') && c.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_')).collect();
    let mut want: std::collections::BTreeSet<&str> = ["get_brief", "wait_for_recording", "list_recordings", "latest_recording", "get_recording", "get_transcript", "get_annotations", "get_frame", "get_frames_near", "search_transcripts"].into();
    want.extend(["start_ms", "end_ms", "budget_tokens", "timeout_ms"]);
    assert_eq!(tools, want);
}
