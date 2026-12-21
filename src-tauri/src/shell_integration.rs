#[cfg(any(target_os = "macos", target_os = "linux"))]
use portable_pty::CommandBuilder;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::path::Path;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn configure(
    command: &mut CommandBuilder,
    resource_root: &Path,
) -> Result<Option<String>, String> {
    if Path::new(&command.get_shell()).file_name() != Some(std::ffi::OsStr::new("zsh")) {
        return Ok(None);
    }
    let directory = resource_root.join("shell-integration/zsh");
    for name in [".zshenv", "integration.zsh"] {
        if !directory.join(name).is_file() {
            return Err(format!("Termfaro Shell 集成资源缺失：{name}"));
        }
    }
    let original = command.get_env("ZDOTDIR").map(|value| value.to_owned());
    match original {
        Some(directory) => {
            command.env("TERMFARO_ORIGINAL_ZDOTDIR_SET", "1");
            command.env("TERMFARO_ORIGINAL_ZDOTDIR", directory);
        }
        None => {
            command.env("TERMFARO_ORIGINAL_ZDOTDIR_SET", "0");
            command.env_remove("TERMFARO_ORIGINAL_ZDOTDIR");
        }
    }
    let nonce = uuid::Uuid::new_v4().to_string();
    command.env("ZDOTDIR", directory);
    command.env("TERMFARO_SHELL_NONCE", &nonce);
    Ok(Some(nonce))
}

#[cfg(all(test, unix))]
mod tests {
    use super::configure;
    use portable_pty::CommandBuilder;
    use std::{
        io::Write,
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };

    fn resources(root: &Path) -> PathBuf {
        let resources = root.join("bundled assets");
        let directory = resources.join("shell-integration/zsh");
        std::fs::create_dir_all(&directory).unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/shell-integration/zsh");
        for name in [".zshenv", "integration.zsh"] {
            std::fs::copy(source.join(name), directory.join(name)).unwrap();
        }
        resources
    }

    fn run_zsh(
        resources: &Path,
        home: &Path,
        original_zdotdir: Option<&Path>,
        login: bool,
        input: &str,
    ) -> (String, String) {
        let integration = resources.join("shell-integration/zsh");
        let before = [".zshenv", "integration.zsh"]
            .map(|name| (name, std::fs::read(integration.join(name)).unwrap()));
        let mut builder = CommandBuilder::new_default_prog();
        builder.env_clear();
        builder.env("SHELL", "/bin/zsh");
        builder.env("HOME", home);
        builder.env("PATH", "/usr/bin:/bin");
        builder.env("TERM", "xterm-256color");
        builder.env("TERM_PROGRAM", "Termfaro");
        builder.env("TERMFARO_TEST_TRACE", home.join("startup-trace"));
        builder.env("TERMFARO_TEST_HOOK", home.join("hook-trace"));
        builder.env("TERMFARO_TEST_ENV_CAPTURE", home.join("child-env"));
        if let Some(directory) = original_zdotdir {
            builder.env("ZDOTDIR", directory);
        }
        let nonce = configure(&mut builder, resources).unwrap().unwrap();
        let mut command = Command::new("/bin/zsh");
        command.arg("-i");
        if login {
            command.arg("-l");
        }
        let mut child = command
            .env_clear()
            .envs(builder.iter_full_env_as_str())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = format!("print -r -- \"TERMFARO_TEST_HISTFILE=${{HISTFILE-}}\"\n{input}");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "zsh failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stderr.contains("__termfaro_"),
            "Shell integration helper error: {stderr}"
        );
        for file in [
            ".zshenv:",
            ".zprofile:",
            ".zshrc:",
            ".zlogin:",
            "integration.zsh:",
        ] {
            assert!(
                !stderr.contains(file),
                "Shell integration startup error: {stderr}"
            );
        }
        assert_eq!(std::fs::read_dir(&integration).unwrap().count(), 2);
        for (name, bytes) in before {
            assert_eq!(std::fs::read(integration.join(name)).unwrap(), bytes);
        }
        let output = String::from_utf8(output.stdout).unwrap();
        let history_file = output
            .rsplit_once("TERMFARO_TEST_HISTFILE=")
            .unwrap()
            .1
            .split('\n')
            .next()
            .unwrap();
        assert!(!Path::new(history_file).starts_with(&integration));
        (output, nonce)
    }

    fn reported_commands(output: &str, nonce: &str) -> Vec<String> {
        output
            .split("\x1b]633;E;")
            .skip(1)
            .map(|part| {
                let (encoded, tail) = part.split_once(';').unwrap();
                assert!(tail.starts_with(&format!("{nonce}\x07")));
                let bytes = encoded.as_bytes();
                let mut decoded = Vec::new();
                let mut index = 0;
                while index < bytes.len() {
                    if bytes[index] != b'\\' {
                        decoded.push(bytes[index]);
                        index += 1;
                    } else if bytes[index + 1] == b'\\' {
                        decoded.push(b'\\');
                        index += 2;
                    } else {
                        assert_eq!(bytes[index + 1], b'x');
                        decoded
                            .push(u8::from_str_radix(&encoded[index + 2..index + 4], 16).unwrap());
                        index += 4;
                    }
                }
                String::from_utf8(decoded).unwrap()
            })
            .collect()
    }

    #[test]
    fn preserves_login_startup_order_top_level_typeset_user_hooks_and_original_zdotdir() {
        if !Path::new("/bin/zsh").is_file() {
            return;
        }
        for login in [false, true] {
            for custom in [false, true] {
                let temporary = tempfile::tempdir().unwrap();
                let home = temporary.path().join("home dir");
                let original = temporary.path().join("original zsh dir");
                std::fs::create_dir(&home).unwrap();
                std::fs::create_dir(&original).unwrap();
                let directory = if custom { &original } else { &home };
                for (name, label) in [
                    (".zshenv", "env"),
                    (".zprofile", "profile"),
                    (".zshrc", "rc"),
                    (".zlogin", "login"),
                ] {
                    let mut text =
                        format!("builtin print -r -- {label} >> \"$TERMFARO_TEST_TRACE\"\n");
                    if name == ".zshenv" {
                        text.push_str("setopt nounset shwordsplit\n");
                    }
                    if name == ".zshrc" {
                        text.push_str("typeset TERMINAL_RC_TOPLEVEL=visible\npreexec() { builtin print -r -- user-hook >> \"$TERMFARO_TEST_HOOK\"; }\nlate_user_hook() { builtin print -r -- late-array-hook >> \"$TERMFARO_TEST_HOOK\"; }\npreexec_functions+=(late_user_hook)\nHISTFILE=\"$HOME/configured-history\"\n");
                    }
                    std::fs::write(directory.join(name), text).unwrap();
                }
                let (output, nonce) = run_zsh(
                    &resources(temporary.path()),
                    &home,
                    custom.then_some(original.as_path()),
                    login,
                    "print -rl -- \"ZDIR_SET=${+ZDOTDIR}\" \"ZDIR_VALUE=${ZDOTDIR-}\" \"RC_TOP=$TERMINAL_RC_TOPLEVEL\"\nexit\n",
                );
                assert_eq!(
                    std::fs::read_to_string(home.join("startup-trace")).unwrap(),
                    if login {
                        "env\nprofile\nrc\nlogin\n"
                    } else {
                        "env\nrc\n"
                    }
                );
                assert!(output.contains("RC_TOP=visible"));
                assert!(output.contains(&format!("ZDIR_SET={}\n", usize::from(custom))));
                assert!(output.contains(&format!(
                    "ZDIR_VALUE={}\n",
                    if custom {
                        original.to_str().unwrap()
                    } else {
                        ""
                    }
                )));
                assert!(output.contains(&format!("\x1b]633;P;TermfaroHistory=1;{nonce}\x07")));
                assert!(!reported_commands(&output, &nonce).is_empty());
                assert!(std::fs::read_to_string(home.join("hook-trace"))
                    .unwrap()
                    .contains("user-hook"));
                assert!(std::fs::read_to_string(home.join("hook-trace"))
                    .unwrap()
                    .contains("late-array-hook"));
            }
        }
    }

    #[test]
    fn reports_escaped_actual_commands_without_hidden_history_password_tui_or_nonce_environment() {
        if !Path::new("/bin/zsh").is_file() {
            return;
        }
        let temporary = tempfile::tempdir().unwrap();
        let home = temporary.path().join("home");
        std::fs::create_dir(&home).unwrap();
        std::fs::write(
            home.join(".zshrc"),
            "setopt histignorespace\nHISTSIZE=100\n",
        )
        .unwrap();
        let multiline = "printf '%s' '终端 quote \" ; \\ line\nnext\u{9c}\u{1b}\u{7}'";
        let input = format!("{multiline}\nread -r -s termfaro_secret\nPASSWORD_NOT_A_COMMAND\n/bin/sh -c 'IFS= read -r tui; printf \"%s\" \"$tui\" >/dev/null'\nTUI_INPUT_NOT_A_COMMAND\n printf 'concealed-command'\n/usr/bin/env > \"$TERMFARO_TEST_ENV_CAPTURE\"\nexit\n");
        let (output, nonce) = run_zsh(&resources(temporary.path()), &home, None, false, &input);
        let commands = reported_commands(&output, &nonce);
        assert!(
            commands.iter().any(|command| command == multiline),
            "{commands:?}"
        );
        assert!(commands
            .iter()
            .any(|command| command == "read -r -s termfaro_secret"));
        assert!(!commands
            .iter()
            .any(|command| command.contains("PASSWORD_NOT_A_COMMAND")));
        assert!(!commands
            .iter()
            .any(|command| command.contains("TUI_INPUT_NOT_A_COMMAND")));
        assert!(!commands
            .iter()
            .any(|command| command.contains("concealed-command")));
        let environment = std::fs::read_to_string(home.join("child-env")).unwrap();
        for name in [
            "TERMFARO_SHELL_NONCE=",
            "TERMFARO_ORIGINAL_ZDOTDIR=",
            "TERMFARO_ORIGINAL_ZDOTDIR_SET=",
            "__termfaro_history_nonce=",
        ] {
            assert!(
                !environment.lines().any(|line| line.starts_with(name)),
                "{name}"
            );
        }
        assert!(output.contains("\\x1b"));
        assert!(output.contains("\\x07"));
        assert!(output.contains("\\x9c"));
    }

    #[test]
    fn tracks_user_zdotdir_changes_preserves_empty_and_leaves_other_shells_untouched() {
        if !Path::new("/bin/zsh").is_file() {
            return;
        }
        let temporary = tempfile::tempdir().unwrap();
        let resources = resources(temporary.path());
        let home = temporary.path().join("home");
        let changed = home.join("changed dir");
        std::fs::create_dir_all(&changed).unwrap();
        std::fs::write(
            home.join(".zshenv"),
            "ZDOTDIR=\"$HOME/changed dir\"\ntypeset +x ZDOTDIR\n",
        )
        .unwrap();
        std::fs::write(
            changed.join(".zshrc"),
            "typeset TERMINAL_CHANGED_RC=visible\n",
        )
        .unwrap();
        let (output, _) = run_zsh(&resources, &home, None, false, "print -rl -- \"CHANGED=$TERMINAL_CHANGED_RC\" \"ZDIR=$ZDOTDIR\" \"ATTR=${(t)ZDOTDIR}\"\nexit\n");
        assert!(output.contains("CHANGED=visible"));
        assert!(output.contains(&format!("ZDIR={}\n", changed.display())));
        assert!(output.contains("ATTR=scalar\n"));
        let (output, _) = run_zsh(
            &resources,
            &home,
            Some(Path::new("")),
            false,
            "print -rl -- \"EMPTY_SET=${+ZDOTDIR}\" \"EMPTY_VALUE=$ZDOTDIR\"\nexit\n",
        );
        assert!(output.contains("EMPTY_SET=1\n"));
        assert!(output.contains("EMPTY_VALUE=\n"));

        let mut other = CommandBuilder::new_default_prog();
        other.env("SHELL", "/bin/bash");
        other.env("ZDOTDIR", &changed);
        let original = other
            .iter_full_env_as_str()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect::<Vec<_>>();
        assert!(configure(&mut other, &resources).unwrap().is_none());
        assert_eq!(
            other
                .iter_full_env_as_str()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect::<Vec<_>>(),
            original
        );
    }

    #[test]
    fn late_user_hook_array_replacement_disables_reports_without_overriding_user_configuration() {
        if !Path::new("/bin/zsh").is_file() {
            return;
        }
        for array in ["preexec_functions", "precmd_functions"] {
            let temporary = tempfile::tempdir().unwrap();
            let home = temporary.path().join("home");
            std::fs::create_dir(&home).unwrap();
            std::fs::write(home.join(".zshrc"), format!("{array}=()\n")).unwrap();
            let (output, nonce) = run_zsh(
                &resources(temporary.path()),
                &home,
                None,
                true,
                "print -r -- user-command-still-runs\nexit\n",
            );
            assert!(output.contains("user-command-still-runs\n"));
            assert!(!output.contains("\x1b]633;P;TermfaroHistory=1;"));
            assert!(reported_commands(&output, &nonce).is_empty());
        }
    }
}
