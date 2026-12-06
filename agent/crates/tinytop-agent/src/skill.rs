//! Built-in AI agent skill installer (`tinytop skill` / `tinytop integration`).
//!
//! Embeds `skills/tinytop/SKILL.md` directly inside the `tinytop` binary so any
//! machine can install, update, inspect, or remove TinyTop's Agent Skill across
//! Claude Code, Codex, Antigravity, Cursor, Grok, OpenCode, Copilot, or the
//! shared `~/.agents/skills` standard without needing a source checkout.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{help, writer};

/// The TinyTop Agent Skill compiled directly into the binary.
pub(crate) const EMBEDDED_SKILL: &str = include_str!("../../../assets/SKILL.md");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SkillTarget {
    pub(crate) id: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) label: &'static str,
    /// Path relative to the user's home directory pointing at the harness root
    /// directory used to detect whether the harness is present on this machine.
    pub(crate) detect_rel: &'static [&'static str],
    /// Path relative to the user's home directory pointing at the installed
    /// `SKILL.md` file.
    pub(crate) skill_rel: &'static [&'static str],
}

pub(crate) const TARGETS: &[SkillTarget] = &[
    SkillTarget {
        id: "agents",
        aliases: &["shared", "default"],
        label: "Shared Agent Skills standard (Antigravity, Codex, OpenCode, Amp)",
        detect_rel: &[".agents"],
        skill_rel: &[".agents", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "claude",
        aliases: &["claude-code"],
        label: "Claude Code",
        detect_rel: &[".claude"],
        skill_rel: &[".claude", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "codex",
        aliases: &["openai-codex"],
        label: "OpenAI Codex CLI",
        detect_rel: &[".codex"],
        skill_rel: &[".codex", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "antigravity",
        aliases: &["antigravity-cli", "agy", "gemini"],
        label: "Google Antigravity / Gemini CLI",
        detect_rel: &[".gemini", "config"],
        skill_rel: &[".gemini", "config", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "cursor",
        aliases: &["cursor-agent"],
        label: "Cursor Agent",
        detect_rel: &[".cursor"],
        skill_rel: &[".cursor", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "grok",
        aliases: &[],
        label: "Grok CLI",
        detect_rel: &[".grok"],
        skill_rel: &[".grok", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "opencode",
        aliases: &[],
        label: "OpenCode",
        detect_rel: &[".config", "opencode"],
        skill_rel: &[".config", "opencode", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "copilot",
        aliases: &["github-copilot"],
        label: "GitHub Copilot CLI",
        detect_rel: &[".copilot"],
        skill_rel: &[".copilot", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "windsurf",
        aliases: &["codeium"],
        label: "Windsurf",
        detect_rel: &[".codeium", "windsurf"],
        skill_rel: &[".codeium", "windsurf", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "roo",
        aliases: &["roo-code"],
        label: "Roo Code",
        detect_rel: &[".roo"],
        skill_rel: &[".roo", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "cline",
        aliases: &[],
        label: "Cline",
        detect_rel: &[".cline"],
        skill_rel: &[".cline", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "amp",
        aliases: &[],
        label: "Amp",
        detect_rel: &[".config", "amp"],
        skill_rel: &[".config", "amp", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "goose",
        aliases: &[],
        label: "Block Goose",
        detect_rel: &[".config", "goose"],
        skill_rel: &[".config", "goose", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "droid",
        aliases: &["factory"],
        label: "Factory Droid",
        detect_rel: &[".factory"],
        skill_rel: &[".factory", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "qwen",
        aliases: &["qwen-code"],
        label: "Qwen Code",
        detect_rel: &[".qwen"],
        skill_rel: &[".qwen", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "kimi",
        aliases: &["kimi-code"],
        label: "Kimi Code",
        detect_rel: &[".kimi-code"],
        skill_rel: &[".kimi-code", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "kilo",
        aliases: &["kilo-code"],
        label: "Kilo Code",
        detect_rel: &[".config", "kilo"],
        skill_rel: &[".config", "kilo", "skills", "tinytop", "SKILL.md"],
    },
    SkillTarget {
        id: "pi",
        aliases: &[],
        label: "Pi Coding Agent",
        detect_rel: &[".pi"],
        skill_rel: &[".pi", "agent", "skills", "tinytop", "SKILL.md"],
    },
];

pub(crate) fn target_names_csv() -> String {
    TARGETS
        .iter()
        .map(|t| t.id)
        .chain(std::iter::once("all"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn home_dir() -> Result<PathBuf, Box<dyn std::error::Error>> {
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Ok(PathBuf::from(home));
    }
    if let Ok(profile) = std::env::var("USERPROFILE")
        && !profile.trim().is_empty()
    {
        return Ok(PathBuf::from(profile));
    }
    Err("HOME (or USERPROFILE) is not set; pass --dir <path> explicitly".into())
}

fn join_rel(base: &Path, segments: &[&str]) -> PathBuf {
    let mut out = base.to_path_buf();
    for seg in segments {
        out.push(seg);
    }
    out
}

fn resolve_target(name: &str) -> Option<&'static SkillTarget> {
    let lower = name.trim().to_ascii_lowercase();
    TARGETS
        .iter()
        .find(|t| t.id == lower || t.aliases.contains(&lower.as_str()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SkillState {
    Current,
    Outdated,
    NotInstalled,
}

impl SkillState {
    fn as_label(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Outdated => "outdated",
            Self::NotInstalled => "not installed",
        }
    }
}

fn inspect_skill_file(path: &Path) -> SkillState {
    match fs::read(path) {
        Ok(bytes) if bytes == EMBEDDED_SKILL.as_bytes() => SkillState::Current,
        Ok(_) => SkillState::Outdated,
        Err(_) => SkillState::NotInstalled,
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusEntry {
    target: String,
    label: String,
    detected: bool,
    state: SkillState,
    path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ActionEntry {
    target: String,
    action: &'static str,
    path: String,
}

fn write_atomic(path: &Path, content: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let Some(parent) = path.parent() else {
        return Err(format!("invalid skill path: {}", path.display()).into());
    };
    fs::create_dir_all(parent)?;
    let tmp_name = format!(".SKILL.md.tmp.{}", std::process::id());
    let tmp_path = parent.join(tmp_name);
    fs::write(&tmp_path, content)?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

fn resolve_destinations(
    target_arg: Option<&str>,
    custom_dir: Option<&Path>,
    for_uninstall: bool,
) -> Result<Vec<(String, PathBuf)>, Box<dyn std::error::Error>> {
    if let Some(dir) = custom_dir {
        if target_arg.is_some() {
            return Err("cannot combine a named target with --dir".into());
        }
        return Ok(vec![(
            "custom".to_string(),
            dir.join("tinytop").join("SKILL.md"),
        )]);
    }

    let Some(name) = target_arg else {
        return Err(format!(
            "missing target (expected one of: {}, or --dir <path>)",
            target_names_csv()
        )
        .into());
    };

    let home = home_dir()?;
    if name.eq_ignore_ascii_case("all") {
        let mut out = Vec::new();
        for t in TARGETS {
            let skill_path = join_rel(&home, t.skill_rel);
            let detected = join_rel(&home, t.detect_rel).exists();
            if for_uninstall {
                if skill_path.exists() {
                    out.push((t.id.to_string(), skill_path));
                }
            } else if detected || t.id == "agents" {
                out.push((t.id.to_string(), skill_path));
            }
        }
        return Ok(out);
    }

    let Some(target) = resolve_target(name) else {
        return Err(format!(
            "unknown skill target {name:?} (expected one of: {}, or --dir <path>)",
            target_names_csv()
        )
        .into());
    };

    Ok(vec![(
        target.id.to_string(),
        join_rel(&home, target.skill_rel),
    )])
}

pub(crate) fn run_skill_cmd(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    let rest = if args.is_empty() { &[] } else { &args[1..] };

    match sub {
        "print" | "show" => {
            print!("{EMBEDDED_SKILL}");
            Ok(())
        }
        "status" => run_status(rest),
        "install" => run_install(rest),
        "uninstall" | "remove" => run_uninstall(rest),
        other => Err(format!(
            "unknown skill subcommand: {other} (expected status, install, uninstall, or print)"
        )
        .into()),
    }
}

fn run_status(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut outdated_only = false;
    let mut json_output = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--outdated-only" => {
                outdated_only = true;
                index += 1;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            other => return Err(format!("unknown skill status option: {other}").into()),
        }
    }

    let home = home_dir()?;
    let mut entries = Vec::with_capacity(TARGETS.len());
    for t in TARGETS {
        let path = join_rel(&home, t.skill_rel);
        let state = inspect_skill_file(&path);
        if outdated_only && state != SkillState::Outdated {
            continue;
        }
        entries.push(StatusEntry {
            target: t.id.to_string(),
            label: t.label.to_string(),
            detected: join_rel(&home, t.detect_rel).exists(),
            state,
            path: path.display().to_string(),
        });
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "name": "tinytop",
                "version": writer::product_version(),
                "skillSha256": env!("TINYTOP_SKILL_SHA256"),
                "targets": entries,
            }))?
        );
        return Ok(());
    }

    let color = help::Presentation::active().stdout_colored();
    if entries.is_empty() && outdated_only {
        println!(
            "{}",
            help::paint(
                "All installed TinyTop skills are up to date.",
                help::GOOD,
                color
            )
        );
        return Ok(());
    }

    for entry in &entries {
        let state_str = match entry.state {
            SkillState::Current => help::paint(
                &format!("current (v{})", writer::product_version()),
                help::GOOD,
                color,
            ),
            SkillState::Outdated => help::paint("outdated", help::WARN, color),
            SkillState::NotInstalled => help::paint(entry.state.as_label(), help::DIM, color),
        };
        let detected_tag = if entry.detected {
            ""
        } else {
            " [harness not detected]"
        };
        println!(
            "{}: {} ({}){}",
            help::paint(&entry.target, help::COMMAND, color),
            state_str,
            entry.path,
            help::paint(detected_tag, help::DIM, color),
        );
    }

    Ok(())
}

fn run_install(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut target_arg: Option<String> = None;
    let mut custom_dir: Option<PathBuf> = None;
    let mut dry_run = false;
    let mut json_output = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--dir" => {
                let Some(val) = args.get(index + 1) else {
                    return Err("--dir requires a directory path".into());
                };
                custom_dir = Some(PathBuf::from(val));
                index += 2;
            }
            "--dry-run" => {
                dry_run = true;
                index += 1;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown skill install option: {other}").into());
            }
            other => {
                if target_arg.is_some() {
                    return Err(format!("unexpected extra argument: {other}").into());
                }
                target_arg = Some(other.to_string());
                index += 1;
            }
        }
    }

    let destinations = resolve_destinations(target_arg.as_deref(), custom_dir.as_deref(), false)?;
    let mut results = Vec::with_capacity(destinations.len());

    for (target, path) in destinations {
        let prior = inspect_skill_file(&path);
        let action = match (prior, dry_run) {
            (SkillState::Current, _) => "already_current",
            (SkillState::Outdated, true) => "would_update",
            (SkillState::NotInstalled, true) => "would_install",
            (SkillState::Outdated, false) => {
                write_atomic(&path, EMBEDDED_SKILL.as_bytes())?;
                "updated"
            }
            (SkillState::NotInstalled, false) => {
                write_atomic(&path, EMBEDDED_SKILL.as_bytes())?;
                "installed"
            }
        };
        results.push(ActionEntry {
            target,
            action,
            path: path.display().to_string(),
        });
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "name": "tinytop",
                "version": writer::product_version(),
                "dryRun": dry_run,
                "skillSha256": env!("TINYTOP_SKILL_SHA256"),
                "results": results,
            }))?
        );
        return Ok(());
    }

    let color = help::Presentation::active().stdout_colored();
    for r in &results {
        let verb = match r.action {
            "installed" => help::paint("installed", help::GOOD, color),
            "updated" => help::paint("updated", help::GOOD, color),
            "already_current" => help::paint("already current", help::DIM, color),
            "would_install" => help::paint("would install", help::WARN, color),
            "would_update" => help::paint("would update", help::WARN, color),
            other => other.to_string(),
        };
        println!(
            "{}: {} ({})",
            help::paint(&r.target, help::COMMAND, color),
            verb,
            r.path
        );
    }

    Ok(())
}

fn run_uninstall(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let mut target_arg: Option<String> = None;
    let mut custom_dir: Option<PathBuf> = None;
    let mut dry_run = false;
    let mut json_output = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--dir" => {
                let Some(val) = args.get(index + 1) else {
                    return Err("--dir requires a directory path".into());
                };
                custom_dir = Some(PathBuf::from(val));
                index += 2;
            }
            "--dry-run" => {
                dry_run = true;
                index += 1;
            }
            "--json" => {
                json_output = true;
                index += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown skill uninstall option: {other}").into());
            }
            other => {
                if target_arg.is_some() {
                    return Err(format!("unexpected extra argument: {other}").into());
                }
                target_arg = Some(other.to_string());
                index += 1;
            }
        }
    }

    let destinations = resolve_destinations(target_arg.as_deref(), custom_dir.as_deref(), true)?;
    let mut results = Vec::with_capacity(destinations.len());

    for (target, path) in destinations {
        let action = if !path.exists() {
            "not_installed"
        } else if dry_run {
            "would_remove"
        } else {
            fs::remove_file(&path)?;
            if let Some(parent) = path.parent() {
                // Remove the `tinytop/` directory only if it is now empty.
                let _ = fs::remove_dir(parent);
            }
            "removed"
        };
        results.push(ActionEntry {
            target,
            action,
            path: path.display().to_string(),
        });
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "name": "tinytop",
                "version": writer::product_version(),
                "dryRun": dry_run,
                "results": results,
            }))?
        );
        return Ok(());
    }

    let color = help::Presentation::active().stdout_colored();
    if results.is_empty() {
        println!(
            "{}",
            help::paint(
                "No installed TinyTop skills found to remove.",
                help::DIM,
                color
            )
        );
        return Ok(());
    }
    for r in &results {
        let verb = match r.action {
            "removed" => help::paint("removed", help::GOOD, color),
            "not_installed" => help::paint("not installed", help::DIM, color),
            "would_remove" => help::paint("would remove", help::WARN, color),
            other => other.to_string(),
        };
        println!(
            "{}: {} ({})",
            help::paint(&r.target, help::COMMAND, color),
            verb,
            r.path
        );
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_skill_has_yaml_frontmatter_and_tinytop_guidance() {
        assert!(EMBEDDED_SKILL.starts_with("---\n"));
        assert!(EMBEDDED_SKILL.contains("name: tinytop"));
        assert!(EMBEDDED_SKILL.contains("2026-07-28"));
    }

    #[test]
    fn target_aliases_resolve_cleanly() {
        assert_eq!(resolve_target("claude").map(|t| t.id), Some("claude"));
        assert_eq!(resolve_target("claude-code").map(|t| t.id), Some("claude"));
        assert_eq!(
            resolve_target("antigravity-cli").map(|t| t.id),
            Some("antigravity")
        );
        assert_eq!(resolve_target("agy").map(|t| t.id), Some("antigravity"));
        assert_eq!(resolve_target("agents").map(|t| t.id), Some("agents"));
        assert!(resolve_target("unknown-harness").is_none());
    }

    #[test]
    fn install_status_and_uninstall_roundtrip_in_custom_dir() {
        let tmp = std::env::temp_dir().join(format!(
            "tinytop-skill-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let skill_file = tmp.join("tinytop").join("SKILL.md");
        assert_eq!(inspect_skill_file(&skill_file), SkillState::NotInstalled);

        write_atomic(&skill_file, b"stale content").expect("write stale");
        assert_eq!(inspect_skill_file(&skill_file), SkillState::Outdated);

        write_atomic(&skill_file, EMBEDDED_SKILL.as_bytes()).expect("write current");
        assert_eq!(inspect_skill_file(&skill_file), SkillState::Current);

        fs::remove_file(&skill_file).expect("remove skill");
        let _ = fs::remove_dir(skill_file.parent().unwrap());
        let _ = fs::remove_dir_all(&tmp);
    }
}
