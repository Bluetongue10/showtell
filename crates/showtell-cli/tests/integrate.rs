//! `showtell integrate`, run against stand-ins for the apps' programs. They keep their list of
//! servers where the real ones do, in the shape the real ones gave it (Claude Code 2.1.353 and
//! codex-cli 0.177.4).
#![cfg(unix)]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use common::Lib;

const EXE: &str = env!("CARGO_BIN_EXE_showtell");

const CLAUDE: &str = r#"#!/bin/sh
PATH=/usr/bin:/bin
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
list="$HOME/codex.json"
case "$2" in
get)
	[ -e "$list" ] || { echo "Error: No MCP server named 'showtell' found." >&2; exit 1; }
	cat "$list"; exit ;;
remove)
	rm -f "$list"; exit ;;
esac
[ -e "$HOME/no-$2" ] && { echo "no space left" >&2; exit 1; }
shift 3
env=
while [ "$1" != -- ]; do env="$env${env:+,}\"${2%%=*}\":\"${2#*=}\""; shift 2; done
[ -n "$env" ] && env="{$env}"
printf '{"name":"showtell","enabled":true,"transport":{"type":"stdio","command":"%s","args":["%s"],"env":%s}}' "$2" "$3" "${env:-null}" > "$list"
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
        c.env("PATH", self.lib.0.join("bin")).env_remove("CLAUDE_CONFIG_DIR").env_remove("CODEX_HOME").env_remove("SHOWTELL_LIBRARY");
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
