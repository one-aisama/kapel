//! Device probe plan: the commands that read a device, as data; nothing is executed here (R-062).

use crate::card::Os;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeStep {
    pub key: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    BadProgramName(String),
    UnsupportedOs,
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
    if name.is_empty() || !name.chars().all(ok) {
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
        format!(
            r#"if command -v {name} >/dev/null 2>&1; then printf '{key}=%s\n' "$({name} --version 2>&1 | head -n 1)"; fi"#
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
