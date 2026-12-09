//! The recovery terminal is read-only on purpose.
//!
//! A root shell that will run anything is a way to lose a phone; every write in
//! Vela goes through a flow that backs up first and asks twice. So the terminal
//! only runs programs that look at things, and refuses anything that could
//! chain, redirect or substitute its way into a write.

/// Programs that only look at things.
const LOOKERS: &[&str] = &[
    "ls",
    "cat",
    "head",
    "tail",
    "dmesg",
    "df",
    "du",
    "mount",
    "getprop",
    "ps",
    "free",
    "uname",
    "id",
    "pwd",
    "stat",
    "file",
    "find",
    "grep",
    "wc",
    "lsblk",
    "blkid",
    "date",
    "uptime",
    "echo",
    "sha256sum",
    "md5sum",
    "cmp",
    "diff",
    "hexdump",
    "xxd",
    "strings",
    "which",
    "env",
    "printenv",
    "lsmod",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "getenforce",
    "lpdump",
    "logcat",
    "zcat",
    "sort",
    "uniq",
];

/// Arguments that turn a looker into a writer.
const WRITING_ARGS: &[&str] = &[
    "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprintf", "-fls",
];

/// May this command run in the read-only terminal?
pub fn check_read_only(command: &str) -> Result<(), String> {
    let line = command.trim();
    if line.is_empty() {
        return Err("只读终端：没有命令".to_string());
    }
    // the shell must not be able to smuggle a write past the program check
    for bad in [";", "&", ">", "<", "`", "$(", "\n", "\r"] {
        if line.contains(bad) {
            return Err(format!("只读终端：不执行 {bad:?}"));
        }
    }
    for segment in line.split('|') {
        let segment = segment.trim();
        if segment.is_empty() {
            return Err("只读终端：管道一侧是空的".to_string());
        }
        let mut words = segment.split_whitespace();
        let program = words.next().unwrap_or_default();
        let base = program.rsplit('/').next().unwrap_or(program);
        if !LOOKERS.contains(&base) {
            return Err(format!("只读终端：不放行 {base}"));
        }
        // `mount` only lists what is mounted when it has no arguments
        if base == "mount" && segment.split_whitespace().count() > 1 {
            return Err("只读终端：mount 只能不带参数".to_string());
        }
        for arg in words {
            if WRITING_ARGS.contains(&arg) {
                return Err(format!("只读终端：{base} {arg} 会改文件"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_at_things_is_allowed() {
        for command in [
            "ls -l /data/vela",
            "cat /proc/version",
            "dmesg | tail -20",
            "getprop ro.boot.slot_suffix",
            "df -h",
            "sha256sum /data/vela/in/boot.img",
        ] {
            assert!(check_read_only(command).is_ok(), "{command}");
        }
    }

    #[test]
    fn writing_is_refused() {
        for command in [
            "rm -rf /data/vela",
            "dd if=/dev/zero of=/dev/block/by-name/boot_b",
            "reboot",
            "gsi_tool wipe",
            "sh",
            "su",
        ] {
            let err = check_read_only(command).expect_err(command);
            assert!(err.contains("只读"), "{command}: {err}");
        }
    }

    #[test]
    fn the_shell_cannot_smuggle_a_write() {
        for command in [
            "ls; reboot",
            "cat a > b",
            "ls && rm -rf /data",
            "echo $(reboot)",
            "echo `reboot`",
            "ls & reboot",
        ] {
            assert!(check_read_only(command).is_err(), "{command}");
        }
    }

    #[test]
    fn a_looker_with_a_writing_argument_is_refused() {
        assert!(check_read_only("find /data -delete").is_err());
        assert!(check_read_only("find /data -exec rm {} +").is_err());
        assert!(check_read_only("mount /dev/block/sda1 /mnt").is_err());
        assert!(check_read_only("mount").is_ok());
    }

    #[test]
    fn a_pipe_must_be_lookers_on_both_sides() {
        assert!(check_read_only("dmesg | tail -5").is_ok());
        assert!(check_read_only("dmesg | reboot").is_err());
        assert!(check_read_only("dmesg | ").is_err());
    }
}
