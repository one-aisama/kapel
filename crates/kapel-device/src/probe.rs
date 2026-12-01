//! Device probe plan (commands per OS as data) and parsing of what a device printed (R-062).

use crate::card::Os;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeStep {
    pub key: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probed {
    pub os: Os,
    pub os_version: String,
    pub memory_mib: u64,
    pub cores: u32,
    pub cpu_model: String,
    pub programs: BTreeMap<String, String>,
    pub claude_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    BadProgramName(String),
    UnsupportedOs,
    MissingKey(&'static str),
    BadValue(&'static str),
    DuplicateKey(String),
    Malformed(String),
}

const PS: &str = "powershell -NoProfile -Command";

fn step(key: &str, command: String) -> ProbeStep {
    ProbeStep {
        key: key.into(),
        command,
    }
}

/// Program names go into a command line, so only a safe alphabet is accepted.
fn check_name(name: &str) -> Result<(), ProbeError> {
    let ok = |c: char| c.is_ascii_alphanumeric() || "._+-".contains(c);
    if name.is_empty() || name.starts_with('-') || name == "." || name == ".." || !name.chars().all(ok) {
        return Err(ProbeError::BadProgramName(name.into()));
    }
    Ok(())
}

pub fn probe_plan(os: Os, programs: &[String]) -> Result<Vec<ProbeStep>, ProbeError> {
    let mut steps = match os {
        Os::Linux => vec![
            step("os", r#"printf 'os=linux\nos_version=%s\n' "$(uname -r)""#.into()),
            step("memory", r#"awk '/MemTotal/ {printf "memory_mib=%d\n", $2/1024}' /proc/meminfo"#.into()),
            step("cpu", r#"printf 'cores=%s\ncpu_model=%s\n' "$(nproc)" "$(sed -n 's/^model name.*: //p' /proc/cpuinfo | head -n 1)""#.into()),
        ],
        Os::Windows => vec![
            step("os", format!(r#"{PS} "'os=windows'; 'os_version=' + [Environment]::OSVersion.Version""#)),
            step("memory", format!(r#"{PS} "'memory_mib=' + [int]((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1MB)""#)),
            step("cpu", format!(r#"{PS} "$p = @(Get-CimInstance Win32_Processor); 'cores=' + ($p | Measure-Object NumberOfLogicalProcessors -Sum).Sum; 'cpu_model=' + $p[0].Name""#)),
        ],
        Os::Macos => return Err(ProbeError::UnsupportedOs),
    };
    let mut names: Vec<&str> = programs.iter().map(String::as_str).filter(|n| *n != "claude").collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        check_name(name)?;
        steps.push(step(
            &format!("program:{name}"),
            version_command(os, &format!("program:{name}"), name),
        ));
    }
    steps.push(step("claude_version", version_command(os, "claude_version", "claude")));
    Ok(steps)
}

fn version_command(os: Os, key: &str, name: &str) -> String {
    if os == Os::Windows {
        format!(
            r#"{PS} "if (Get-Command {name} -ErrorAction SilentlyContinue) {{ '{key}=' + ({name} --version 2>&1 | Select-Object -First 1) }}""#
        )
    } else {
        // socat documents -V, not --version, and its version line is not necessarily the first.
        let ask = if name == "socat" {
            "socat -V 2>&1 | grep '^socat version' | head -n 1".to_string()
        } else {
            format!("{name} --version 2>&1 | head -n 1")
        };
        format!(r#"if command -v {name} >/dev/null 2>&1; then printf '{key}=%s\n' "$({ask})"; fi"#)
    }
}

fn text(map: &BTreeMap<String, String>, key: &'static str) -> Result<String, ProbeError> {
    map.get(key).cloned().ok_or(ProbeError::MissingKey(key))
}

fn number<T: std::str::FromStr>(map: &BTreeMap<String, String>, key: &'static str) -> Result<T, ProbeError> {
    text(map, key)?.parse().map_err(|_| ProbeError::BadValue(key))
}

/// Lines are `key=value`; blank lines and `#` comments are skipped; `\r\n` is accepted.
pub fn parse_probe(output: &str) -> Result<Probed, ProbeError> {
    let mut map = BTreeMap::new();
    for line in output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let (key, value) = line
            .split_once('=')
            .filter(|(k, _)| !k.trim().is_empty())
            .ok_or_else(|| ProbeError::Malformed(line.into()))?;
        if map.insert(key.trim().to_string(), value.trim().to_string()).is_some() {
            return Err(ProbeError::DuplicateKey(key.trim().into()));
        }
    }
    let os = match text(&map, "os")?.as_str() {
        "linux" => Os::Linux,
        "windows" => Os::Windows,
        "macos" => Os::Macos,
        _ => return Err(ProbeError::BadValue("os")),
    };
    let programs = map
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix("program:")?.to_string(), v.clone())))
        .collect();
    Ok(Probed {
        os,
        os_version: text(&map, "os_version")?,
        memory_mib: number(&map, "memory_mib")?,
        cores: number(&map, "cores")?,
        cpu_model: text(&map, "cpu_model")?,
        programs,
        claude_version: map.get("claude_version").cloned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::parse_devices;
    use crate::confirm::{ClaudePin, Verdict, confirm};

    const LINUX: &str = "# probe\nos=linux\nos_version=6.1\n\nmemory_mib=16384\ncores=8\ncpu_model=cpu-x\nprogram:git=git version 2.50\nclaude_version=2.1\n";

    fn keys(os: Os, programs: &[&str]) -> Vec<String> {
        let programs: Vec<String> = programs.iter().map(|p| (*p).to_string()).collect();
        probe_plan(os, &programs).unwrap().into_iter().map(|s| s.key).collect()
    }

    #[test]
    fn plans_have_expected_keys() {
        let want = ["os", "memory", "cpu", "program:git", "program:node", "claude_version"];
        assert_eq!(keys(Os::Linux, &["git", "node"]), want);
        assert_eq!(keys(Os::Windows, &["git", "node"]), want);
        for os in [Os::Linux, Os::Windows] {
            let cmds: Vec<String> = probe_plan(os, &["git".to_string()])
                .unwrap()
                .into_iter()
                .map(|s| s.command)
                .collect();
            let has = |i: usize, parts: &[&str]| parts.iter().all(|p| cmds[i].contains(p));
            assert!(has(0, &["os=", "os_version="]) && has(1, &["memory_mib="]) && has(2, &["cores=", "cpu_model="]));
            assert!(has(3, &["git --version", "program:git="]));
            assert!(has(4, &["claude --version", "claude_version="]));
            let guard = if os == Os::Windows { "Get-Command" } else { "command -v" };
            assert!(has(3, &[guard]) && has(4, &[guard]));
        }
        assert!(
            probe_plan(Os::Windows, &[]).unwrap()[0]
                .command
                .starts_with("powershell")
        );
    }

    #[test]
    fn linux_socat_is_asked_with_capital_v_and_the_version_line() {
        let command = |os, name: &str| probe_plan(os, &[name.to_string()]).unwrap().swap_remove(3).command;
        let socat = command(Os::Linux, "socat");
        let parts = [
            "command -v socat",
            "program:socat=",
            "$(socat -V 2>&1 | grep '^socat version' | head -n 1)",
        ];
        assert!(parts.iter().all(|p| socat.contains(p)), "{socat}");
        assert!(!socat.contains("--version"), "{socat}");
        assert!(command(Os::Linux, "bwrap").contains("$(bwrap --version 2>&1 | head -n 1)"));
        assert!(command(Os::Windows, "socat").contains("socat --version"));
    }

    #[test]
    fn socat_version_line_confirms_the_card() {
        let card = "[[device]]\nid = \"dev-a\"\nos = \"linux\"\nos_version = \"6.1\"\nmemory_mib = 16384\nenv_version = \"0.1\"\nprojects = []\nkind = \"own\"\n[device.processor]\ncores = 8\nmodel = \"cpu-x\"\n[device.programs]\nsocat = \"1.8.0\"\n";
        let probe = LINUX.replace(
            "program:git=git version 2.50",
            "program:socat=socat version 1.8.0 on 01 Jan 2000 00:00:00",
        );
        let cards = parse_devices(card).unwrap();
        let pin = ClaudePin("2.1".into());
        assert_eq!(
            confirm(&cards[0], &parse_probe(&probe).unwrap(), &pin),
            Verdict::Confirmed
        );
    }

    #[test]
    fn program_names_are_sorted_and_unique() {
        assert_eq!(
            keys(Os::Linux, &["node", "git", "git"])[3..5],
            ["program:git", "program:node"]
        );
    }

    #[test]
    fn bad_program_names_are_rejected() {
        for bad in ["git; rm -rf /", "$(x)", "a b", ""] {
            assert_eq!(
                probe_plan(Os::Linux, &[bad.into()]),
                Err(ProbeError::BadProgramName(bad.into()))
            );
        }
    }

    #[test]
    fn claude_appears_once() {
        let k = keys(Os::Linux, &["claude", "git", "claude"]);
        assert_eq!(k.iter().filter(|k| k.contains("claude")).count(), 1);
        assert_eq!(k.last().map(String::as_str), Some("claude_version"));
    }

    #[test]
    fn macos_is_unsupported() {
        assert_eq!(probe_plan(Os::Macos, &[]), Err(ProbeError::UnsupportedOs));
    }

    #[test]
    fn odd_program_names() {
        for bad in ["-rf", "-", ".", ".."] {
            assert_eq!(
                probe_plan(Os::Linux, &[bad.into()]),
                Err(ProbeError::BadProgramName(bad.into()))
            );
        }
        let ok = ["g++".to_string(), "python3.12".to_string()];
        assert!(probe_plan(Os::Linux, &ok).is_ok());
    }

    #[test]
    fn linux_and_windows_output_parse() {
        let p = parse_probe(LINUX).unwrap();
        assert_eq!((p.os, p.memory_mib, p.cores), (Os::Linux, 16384, 8));
        assert_eq!(p.programs.get("git").map(String::as_str), Some("git version 2.50"));
        assert_eq!(p.claude_version.as_deref(), Some("2.1"));
        let win = "os=windows\r\nos_version=10.0\r\nmemory_mib=8192\r\ncores=4\r\ncpu_model=cpu-y\r\n";
        let w = parse_probe(win).unwrap();
        assert_eq!(
            (w.os, w.os_version.as_str(), w.cpu_model.as_str()),
            (Os::Windows, "10.0", "cpu-y")
        );
        assert_eq!(w.claude_version, None);
    }

    #[test]
    fn broken_output_is_an_error() {
        let no_mem = LINUX.replace("memory_mib=16384\n", "");
        assert_eq!(parse_probe(&no_mem), Err(ProbeError::MissingKey("memory_mib")));
        let bad_mem = LINUX.replace("16384", "lots");
        assert_eq!(parse_probe(&bad_mem), Err(ProbeError::BadValue("memory_mib")));
        let twice = format!("{LINUX}cores=2\n");
        assert_eq!(parse_probe(&twice), Err(ProbeError::DuplicateKey("cores".into())));
        assert_eq!(parse_probe("garbage"), Err(ProbeError::Malformed("garbage".into())));
    }
}
