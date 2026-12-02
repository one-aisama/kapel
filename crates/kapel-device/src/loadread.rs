//! The load of a device read from what its system printed: the command per OS and its parser (R-067, R-072).

use crate::card::Os;
use crate::fit::Load;

const LINUX: &str = "cat /proc/meminfo /proc/loadavg";

const WINDOWS: &str = r#"powershell -NoProfile -Command "$o = Get-CimInstance Win32_OperatingSystem; if ($o) { 'total_mib=' + [int64]($o.TotalVisibleMemorySize / 1KB); 'free_mib=' + [int64]($o.FreePhysicalMemory / 1KB) }; 'cpu_percent=' + (Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average""#;

/// The command that prints the load of a device; `None` for a system whose load is not read.
pub fn load_command(os: Os) -> Option<&'static str> {
    match os {
        Os::Linux => Some(LINUX),
        Os::Windows => Some(WINDOWS),
        Os::Macos => None,
    }
}

/// A printed number that is finite and not negative.
fn amount(text: &str) -> Option<f64> {
    text.trim().parse().ok().filter(|n: &f64| n.is_finite() && *n >= 0.0)
}

/// Used memory in MiB and the busy cores before rounding, from /proc/meminfo and /proc/loadavg.
fn linux(output: &str) -> Option<(u64, f64)> {
    let kib = |key: &str| -> Option<u64> {
        let value = output.lines().find_map(|l| l.strip_prefix(key))?;
        value.trim().strip_suffix("kB")?.trim().parse().ok()
    };
    let used = kib("MemTotal:")?.checked_sub(kib("MemAvailable:")?)?;
    // The loadavg line is the one whose fourth word is `running/total`.
    let average = output.lines().find_map(|l| {
        let words: Vec<&str> = l.split_whitespace().collect();
        (words.len() == 5 && words[3].contains('/')).then(|| words[0])
    })?;
    Some((used / 1024, amount(average)?))
}

/// The same from the `key=value` lines of the Windows command.
fn windows(output: &str, cores: u32) -> Option<(u64, f64)> {
    let value = |key: &str| output.lines().find_map(|l| l.trim().strip_prefix(key));
    let mib = |key: &str| -> Option<u64> { value(key)?.trim().parse().ok() };
    let used = mib("total_mib=")?.checked_sub(mib("free_mib=")?)?;
    let percent = amount(value("cpu_percent=")?)?;
    Some((used, percent * f64::from(cores) / 100.0))
}

/// The load in what `load_command` printed on a device with `cores` cores; `None` when a value is
/// missing or unreadable. Sessions are not read from the system and stay 0.
pub fn read_load(os: Os, output: &str, cores: u32) -> Option<Load> {
    let (used_memory_mib, busy) = match os {
        Os::Linux => linux(output)?,
        Os::Windows => windows(output, cores)?,
        Os::Macos => return None,
    };
    Some(Load {
        used_memory_mib,
        busy_cores: busy.round().min(f64::from(cores)) as u32,
        sessions: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "MemTotal:       16384000 kB\nMemFree:         1024000 kB\n\
        MemAvailable:   12288000 kB\n2.60 1.10 0.90 3/467 12345\n";

    fn load(used_memory_mib: u64, busy_cores: u32) -> Option<Load> {
        Some(Load {
            used_memory_mib,
            busy_cores,
            sessions: 0,
        })
    }

    #[test]
    fn linux_sample_is_read() {
        assert_eq!(load_command(Os::Linux), Some("cat /proc/meminfo /proc/loadavg"));
        assert_eq!(read_load(Os::Linux, SAMPLE, 8), load(4000, 3));
    }

    #[test]
    fn windows_sample_with_crlf_lines_is_read() {
        let command = load_command(Os::Windows).unwrap_or_default();
        assert!(command.starts_with("powershell -NoProfile -Command"));
        for key in ["total_mib=", "free_mib=", "cpu_percent="] {
            assert!(command.contains(key), "{key}");
        }
        let output = "total_mib=16000\r\nfree_mib=6000\r\ncpu_percent=40\r\n";
        assert_eq!(read_load(Os::Windows, output, 8), load(10000, 3));
        assert_eq!(load_command(Os::Macos), None);
        assert_eq!(read_load(Os::Macos, output, 8), None);
    }

    #[test]
    fn load_average_above_the_cores_is_capped() {
        assert_eq!(read_load(Os::Linux, SAMPLE, 2), load(4000, 2));
    }

    #[test]
    fn missing_mem_available_gives_none() {
        let output = SAMPLE.replace("MemAvailable:", "Other:");
        assert_eq!(read_load(Os::Linux, &output, 8), None);
    }
}
