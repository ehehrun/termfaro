const MAX_BYTES: usize = 65_536;
const BLOCKED_COMMANDS: &str = "rm rmdir unlink shred srm trash dd truncate format diskpart diskutil fdisk
sfdisk parted wipefs mkswap swapon swapoff mount umount losetup cryptsetup reboot shutdown
halt poweroff init telinit sudo su doas runuser pkexec gosu chroot setpriv
chmod chown chgrp chattr passwd useradd userdel usermod groupadd groupdel groupmod kill
killall pkill del erase rd remove-item clear-content restart-computer stop-computer stop-process start-process invoke-expression
iex eval exec source . alias unalias function sh bash dash zsh
ksh fish csh tcsh cmd powershell pwsh awk gawk mawk nawk sed
node nodejs deno ruby irb php lua luajit tclsh wish osascript
env command builtin xargs parallel nohup setsid timeout nice ionice stdbuf watch
busybox toybox ssh scp sftp rsync screen tmux expect if then else
elif fi for while until do done case esac select coproc time
cp mv tee install ln touch tar gtar bsdtar cpio unzip zip
7z 7za unrar unar ar make gmake ninja cmake meson npm npx
pnpm yarn bun pip pip3 gem cargo go dotnet composer rake bundle
gradle mvn ansible ansible-playbook terraform vagrant wget psql mysql mariadb sqlite3 redis-cli
mongo mongosh apt apt-get aptitude yum dnf pacman zypper apk brew snap
flatpak read readarray mapfile set shopt typeset declare local let getopts enable
hash fc history bind trap ulimit umask readonly jobs compgen complete commandline
autoload zmodload emulate zle setopt unsetopt setenv unsetenv noglob nocorrect crontab
at batch systemd-run man less more most vi vim nvim view ex
emacs nano pico ed code codium subl ssh-keygen ssh-add openssl nc netcat
ncat socat tcpdump wsl wscript cscript mshta rundll32 regsvr32 schtasks wmic";
const SHELL_SYNTAX: &str = "启动命令仅支持普通命令、引号、管道、分号、换行和 &&／||；不能自动执行重定向、后台任务、变量展开或脚本语法。";

/// Check the literal shell commands that may be sent automatically after SSH authentication.
/// Remote aliases, executables and their configuration remain outside this static filter.
pub fn validate(command: &str) -> Result<(), String> {
    if command.len() > MAX_BYTES {
        return Err("启动命令不能超过 65536 个 UTF-8 字节。".into());
    }
    let mut chars = command.chars().peekable();
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote = None;
    let mut needs_command = false;

    while let Some(ch) = chars.next() {
        if ch.is_control() && !matches!(ch, '\n' | '\r' | '\t') {
            return Err("启动命令不能包含终端控制字符。".into());
        }
        if ch == '\r' {
            if chars.next() != Some('\n') {
                return Err("启动命令中的回车必须使用 CRLF 换行。".into());
            }
            if quote.is_some() {
                word.push('\n');
                continue;
            }
            finish_word(&mut words, &mut word, &mut started);
            if !words.is_empty() {
                validate_words(&words)?;
                words.clear();
                needs_command = false;
            }
            continue;
        }
        if quote == Some('\'') {
            if ch == '\'' {
                quote = None;
            } else {
                word.push(ch);
            }
            continue;
        }
        if ch == '\\' {
            let escaped = chars
                .next()
                .ok_or_else(|| "启动命令末尾不能是未完成的转义符。".to_string())?;
            if escaped == '\n' {
                continue;
            }
            if escaped == '\r' && chars.next() == Some('\n') {
                continue;
            }
            if escaped.is_control() && escaped != '\t' {
                return Err("启动命令不能包含终端控制字符。".into());
            }
            if quote == Some('"') && !matches!(escaped, '$' | '`' | '"' | '\\') {
                word.push('\\');
            }
            word.push(escaped);
            started = true;
            continue;
        }
        if matches!(ch, '$' | '`' | '!') {
            return Err(
                "启动命令不能包含变量展开、命令替换或历史展开；请填写明确的命令与路径。".into(),
            );
        }
        if quote == Some('"') {
            if ch == '"' {
                quote = None;
            } else {
                word.push(ch);
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                started = true;
            }
            '#' if !started => {
                while chars
                    .peek()
                    .is_some_and(|next| *next != '\n' && *next != '\r')
                {
                    let skipped = chars.next().unwrap();
                    if skipped.is_control() && skipped != '\t' {
                        return Err("启动命令不能包含终端控制字符。".into());
                    }
                }
            }
            ' ' | '\t' => finish_word(&mut words, &mut word, &mut started),
            '\n' | ';' | '&' | '|' => {
                finish_word(&mut words, &mut word, &mut started);
                if ch == '\n' && words.is_empty() {
                    continue;
                }
                if words.is_empty() {
                    return Err("启动命令包含空命令或未完成的连接符。".into());
                }
                validate_words(&words)?;
                words.clear();
                needs_command = matches!(ch, '&' | '|');
                if ch == '&' && chars.next() != Some('&') {
                    return Err(SHELL_SYNTAX.into());
                }
                if ch == '|' && chars.peek() == Some(&'|') {
                    chars.next();
                }
            }
            '<' | '>' | '(' | ')' | '{' | '}' => return Err(SHELL_SYNTAX.into()),
            _ => {
                word.push(ch);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err("启动命令的引号未闭合。".into());
    }
    finish_word(&mut words, &mut word, &mut started);
    if words.is_empty() {
        if needs_command {
            return Err("启动命令不能以未完成的管道或 &&／|| 结尾。".into());
        }
        return Ok(());
    }
    validate_words(&words)
}

fn finish_word(words: &mut Vec<String>, word: &mut String, started: &mut bool) {
    if *started {
        words.push(std::mem::take(word));
        *started = false;
    }
}

fn assignment(word: &str) -> Option<&str> {
    let (name, _) = word.split_once('=')?;
    let name = name.strip_suffix('+').unwrap_or(name);
    let mut chars = name.chars();
    if !chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        || !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return None;
    }
    Some(name)
}

fn validate_variable(name: &str) -> Result<(), String> {
    if matches!(
        name,
        "PATH"
            | "IFS"
            | "ENV"
            | "BASH_ENV"
            | "SHELLOPTS"
            | "BASHOPTS"
            | "PROMPT_COMMAND"
            | "PS0"
            | "PS1"
            | "PS2"
            | "PS4"
            | "CDPATH"
            | "ZDOTDIR"
            | "SHELL"
            | "PAGER"
            | "MANPAGER"
            | "EDITOR"
            | "VISUAL"
            | "FCEDIT"
            | "LESSOPEN"
            | "LESSCLOSE"
            | "INPUTRC"
            | "PROMPT"
            | "RPROMPT"
            | "RPS1"
            | "RPS2"
            | "precmd_functions"
            | "preexec_functions"
            | "chpwd_functions"
            | "zshaddhistory_functions"
            | "zshexit_functions"
            | "periodic_functions"
    ) || name.starts_with("LD_")
        || name.starts_with("DYLD_")
        || name.starts_with("GIT_")
        || name.starts_with("SYSTEMD_")
    {
        return Err(format!("启动命令不能修改影响命令执行的环境变量“{name}”。"));
    }
    Ok(())
}

fn validate_words(words: &[String]) -> Result<(), String> {
    let mut position = 0;
    while let Some(name) = words.get(position).and_then(|word| assignment(word)) {
        validate_variable(name)?;
        position += 1;
    }
    let Some(executable) = words.get(position) else {
        return Ok(());
    };
    if executable.is_empty()
        || executable.starts_with('=')
        || executable.contains(['*', '?', '[', ']'])
    {
        return Err("启动命令需要明确的可执行命令名，不能使用空名称或通配符。".into());
    }
    if executable.contains('\\') || (executable != ":" && executable.contains(':')) {
        return Err("启动命令仅支持 POSIX 命令路径，不能使用 Windows 盘符或反斜杠路径。".into());
    }
    let filename = executable.rsplit('/').next().unwrap().to_ascii_lowercase();
    let name = filename.strip_suffix(".exe").unwrap_or(&filename);
    let args = &words[position + 1..];
    if BLOCKED_COMMANDS
        .split_ascii_whitespace()
        .any(|blocked| blocked == name)
        || name.starts_with("mkfs")
        || name.starts_with("fsck")
        || name.starts_with("python")
        || name.starts_with("perl")
        || name.starts_with("ruby")
        || name.starts_with("php")
        || name.starts_with("lua")
        || name.starts_with("tclsh")
        || name.starts_with("wipe")
    {
        return Err(format!(
            "启动命令包含禁止自动执行的高风险或间接执行指令“{name}”。"
        ));
    }
    if name == "export" || name == "unset" {
        for argument in args {
            validate_variable(assignment(argument).unwrap_or(argument))?;
            if argument.starts_with('-') && argument != "-p" {
                return Err("启动命令中的 export／unset 仅支持普通环境变量。".into());
            }
        }
    }
    if name == "find"
        && args.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "-delete"
                    | "-exec"
                    | "-execdir"
                    | "-ok"
                    | "-okdir"
                    | "-fls"
                    | "-fprint"
                    | "-fprint0"
                    | "-fprintf"
            )
        })
    {
        return Err("启动命令中的 find 不能删除、执行其他程序或写文件。".into());
    }
    if name == "printf"
        && args
            .first()
            .is_some_and(|argument| argument.starts_with("-v"))
    {
        return Err("启动命令中的 printf 不能设置 Shell 变量。".into());
    }
    match name {
        "docker" | "podman" => validate_subcommand(
            name,
            args,
            &[
                "ps", "images", "inspect", "logs", "stats", "top", "info", "version", "port",
                "events", "diff", "history",
            ],
        )?,
        "kubectl" => validate_subcommand(
            name,
            args,
            &[
                "get",
                "describe",
                "logs",
                "top",
                "version",
                "cluster-info",
                "api-resources",
                "api-versions",
                "explain",
            ],
        )?,
        "systemctl" => validate_subcommand(
            name,
            args,
            &[
                "status",
                "is-active",
                "is-failed",
                "is-enabled",
                "list-units",
                "list-unit-files",
                "show",
                "cat",
                "get-default",
                "list-jobs",
                "show-environment",
                "help",
                "--version",
            ],
        )?,
        "service" if args.len() != 2 || args[1] != "status" => {
            return Err("启动命令中的 service 仅支持查看服务状态。".into());
        }
        "journalctl" => {
            for argument in args {
                let safe = if argument.starts_with("--") {
                    matches!(
                        argument.split('=').next().unwrap(),
                        "--all"
                            | "--boot"
                            | "--catalog"
                            | "--cursor"
                            | "--after-cursor"
                            | "--directory"
                            | "--file"
                            | "--follow"
                            | "--facility"
                            | "--field"
                            | "--grep"
                            | "--header"
                            | "--identifier"
                            | "--kernel"
                            | "--lines"
                            | "--list-boots"
                            | "--no-hostname"
                            | "--no-full"
                            | "--no-pager"
                            | "--no-tail"
                            | "--output"
                            | "--output-fields"
                            | "--pager-end"
                            | "--priority"
                            | "--quiet"
                            | "--reverse"
                            | "--since"
                            | "--system"
                            | "--unit"
                            | "--user"
                            | "--user-unit"
                            | "--utc"
                            | "--until"
                            | "--verify"
                            | "--version"
                            | "--help"
                            | "--disk-usage"
                            | "--merge"
                    )
                } else {
                    !argument.starts_with('-')
                        || argument
                            .chars()
                            .nth(1)
                            .is_some_and(|option| "abDfgknoepqrtuSUFx".contains(option))
                };
                if !safe {
                    return Err(
                        "启动命令中的 journalctl 仅支持查看日志的选项，不能轮转、清理或修改日志。"
                            .into(),
                    );
                }
            }
        }
        "git" => {
            validate_subcommand(
                name,
                args,
                &[
                    "status",
                    "log",
                    "show",
                    "diff",
                    "rev-parse",
                    "ls-files",
                    "ls-tree",
                    "for-each-ref",
                ],
            )?;
            if args.iter().any(|argument| {
                matches!(
                    argument.split('=').next().unwrap(),
                    "--output" | "--ext-diff" | "--textconv"
                )
            }) {
                return Err("启动命令中的 git 不能写文件或调用外部处理程序。".into());
            }
        }
        "curl" => {
            for argument in args {
                let safe = if argument.starts_with("--") {
                    matches!(
                        argument.split('=').next().unwrap(),
                        "--silent"
                            | "--show-error"
                            | "--fail"
                            | "--fail-with-body"
                            | "--head"
                            | "--include"
                            | "--location"
                            | "--verbose"
                            | "--compressed"
                            | "--ipv4"
                            | "--ipv6"
                            | "--insecure"
                            | "--connect-timeout"
                            | "--max-time"
                            | "--retry"
                            | "--retry-delay"
                            | "--retry-max-time"
                            | "--url"
                            | "--version"
                            | "--help"
                    )
                } else {
                    !argument.starts_with('-')
                        || argument.chars().skip(1).all(|ch| "sSfLIivk46".contains(ch))
                };
                if !safe {
                    return Err("启动命令中的 curl 仅支持查看响应的选项，不能写文件、加载配置或发送修改请求。".into());
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_subcommand(name: &str, args: &[String], allowed: &[&str]) -> Result<(), String> {
    if !args
        .first()
        .is_some_and(|argument| allowed.contains(&argument.as_str()))
    {
        return Err(format!(
            "启动命令中的 {name} 仅支持直接填写查看状态的子命令；不能自动启动、删除或修改资源。"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permits_literal_setup_commands_and_readonly_pipelines_without_changing_them() {
        for value in [
            "",
            " \n# setup\n",
            "cd ~/项目 && pwd\nls -la",
            "cd '/srv/a dir'; printf '%s\\n' ready | head -n 1",
            "export APP_ENV=production\ncd /srv/api\nclear",
            "APP_ENV=production pwd",
            "APP_ENV+=production\nexport EXTRA_FLAGS+='mode=trace'",
            "printf 'rm -rf /; $(danger) `command`'",
            "docker ps -a\n systemctl status nginx",
            "kubectl get pods",
            "find /srv -name '*.log'",
            "git status --short",
            "git log --oneline -5",
            "curl -sSfL --max-time 5 https://example.com/health",
            "journalctl -u nginx -n 20 --no-pager",
            "journalctl --since='2026-01-01' --priority=err",
            "cd /srv \\\n&& pwd",
            "pwd\r\nls",
        ] {
            assert!(validate(value).is_ok(), "{value:?}: {:?}", validate(value));
        }
    }

    #[test]
    fn blocks_direct_quoted_escaped_absolute_and_chained_dangerous_commands() {
        for value in [
            "rm -rf /",
            "/bin/rm file",
            "'rm' file",
            "r\\m file",
            "r\"m\" file",
            "A=one rm file",
            "pwd; reboot",
            "pwd && sudo id",
            "pwd || dd if=/dev/zero of=/dev/sda",
            "printf x | /sbin/mkfs.ext4 /dev/sda",
            "shutdown -h now",
            "kill -9 1",
            "chmod -R 777 /",
            "Remove-Item file",
            "PATH=/tmp pwd",
            "export BASH_ENV=/tmp/payload",
            "python3 -c 'print(1)'",
            "env rm file",
            "command rm file",
            "sh -c 'rm file'",
            "find . -delete",
            "find . -exec rm file +",
            "docker rm server",
            "docker compose up -d",
            "kubectl delete pods --all",
            "systemctl restart nginx",
            "service nginx stop",
            "git clean -fdx",
            "git reset --hard",
            "git checkout main",
            "git -c alias.erase='!rm -rf /' erase",
            "git diff --output=/etc/profile",
            "git log --ext-diff",
            "export GIT_PAGER='/tmp/launch'; git log",
            "printf -v PAGER /tmp/launch; git log",
            "curl -sSo/tmp/payload https://example.com",
            "curl --output=/etc/profile https://example.com",
            "curl --conf /tmp/curl-options https://example.com",
            "curl --write-out '%output{/tmp/file}x' https://example.com",
            "curl -XDELETE https://example.com",
            "wget -O /etc/profile https://example.com",
            "tar -cf /tmp/a --checkpoint-action=exec=rm .",
            "mv file /etc/profile",
            "cp payload /etc/profile",
            "printf x | tee /etc/profile",
            "psql -c '\\! rm file'",
            "mysql -e 'system rm file'",
            "lua5.4 -e 'os.execute(\"rm file\")'",
            "/bin/rm.exe file",
        ] {
            assert!(validate(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn rejects_hidden_execution_write_redirection_and_unfinished_shell_input() {
        for value in [
            "echo $(rm file)",
            "echo \"`rm file`\"",
            "echo ${command}",
            "echo <(rm file)",
            "echo data > file",
            "pwd >> file",
            "pwd &",
            "pwd &&",
            "pwd ||\n# pending",
            "pwd |",
            "pwd;;ls",
            ";pwd",
            "pwd; | ls",
            "echo '",
            "echo \\",
            "f() { rm file; }",
            "r* file",
            "echo hello\rreboot",
            "echo \u{1b}[31m",
            "echo x\n# comment\u{0}",
            "!!",
            "echo \"!rm\"",
        ] {
            assert!(validate(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn rejects_prompt_setters_completion_callbacks_and_scheduling() {
        for value in [
            "printf -vPROMPT_COMMAND 'printf marker'",
            "PROMPT_COMMAND+='printf marker'",
            "export PROMPT+='printf marker'",
            "RPROMPT='printf marker'",
            "export RPS1=marker",
            "RPS2+=marker",
            "precmd_functions+=marker",
            "readonly PS1='printf marker'",
            "jobs -x printf marker",
            "compgen -C 'printf marker' -- x",
            "complete -C 'printf marker' x",
            "commandline --function execute",
            "autoload /tmp/function",
            "zmodload /tmp/module",
            "emulate sh -c 'printf marker'",
            "zle execute-line",
            "=rm file",
            "crontab /tmp/jobs",
            "at now",
            "batch",
            "systemd-run printf marker",
            "journalctl --rotate",
            "journalctl --rot",
            "journalctl --vacuum-time=1s",
            "journalctl --setup-keys",
            "journalctl --cursor-file=/tmp/cursor",
        ] {
            assert!(validate(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn rejects_editor_pager_library_and_network_execution_hooks() {
        for value in [
            "man -P 'printf marker' ls",
            "less /tmp/file",
            "more /tmp/file",
            "vi -u NONE -c 'printf marker'",
            "vim -u /tmp/config /tmp/file",
            "nvim --headless -c 'printf marker'",
            "ex -c 'printf marker'",
            "emacs --batch --eval '(print 1)'",
            "nano /tmp/file",
            "code --extensions-dir /tmp/extension",
            "openssl engine dynamic",
            "ssh-keygen -D /tmp/module.so",
            "ssh-add -s /tmp/module.so",
            "nc -e /tmp/program 127.0.0.1 22",
            "netcat -e /tmp/program 127.0.0.1 22",
            "ncat --exec /tmp/program 127.0.0.1 22",
            "socat - EXEC:/tmp/program",
            "tcpdump -z /tmp/program -w /tmp/capture",
        ] {
            assert!(validate(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn rejects_windows_executable_paths_and_wrappers_but_preserves_literal_arguments() {
        for value in [
            r#""C:\Windows\System32\cmd.exe" /c "echo marker""#,
            r#""C:\Tools\custom.exe" argument"#,
            r"C:\Tools\custom.exe argument",
            r#"'\\server\share\custom.exe' argument"#,
            r#"'..\custom.exe' argument"#,
            "custom:command argument",
            "wsl.exe printf marker",
            "wscript.exe /tmp/script",
            "cscript.exe /tmp/script",
            "mshta.exe /tmp/script",
            "rundll32.exe /tmp/library,entry",
            "regsvr32.exe /s /tmp/library",
            "schtasks.exe /run /tn job",
            "wmic.exe process call create marker",
        ] {
            assert!(validate(value).is_err(), "{value:?}");
        }
        for value in [
            ":",
            ": ready; pwd",
            "/usr/bin/printf marker",
            r"printf '%s' 'C:\Windows\System32\cmd.exe'",
            "printf '%s' 'custom:command'",
        ] {
            assert!(validate(value).is_ok(), "{value:?}: {:?}", validate(value));
        }
    }

    #[test]
    fn bounds_utf8_bytes_and_preserves_empty_quoted_arguments() {
        assert!(validate(&"x".repeat(MAX_BYTES + 1)).is_err());
        assert!(validate(&format!("printf '{}'", "界".repeat(MAX_BYTES / 3))).is_err());
        assert!(validate("printf ''").is_ok());
        assert!(validate("'' rm file").is_err());
        assert!(validate("printf \\\u{1b}").is_err());
    }
}
