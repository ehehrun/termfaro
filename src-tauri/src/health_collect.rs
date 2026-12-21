use crate::{
    health_scan::{HealthCheckKind, HealthCheckResult, HealthCheckStatus, HealthDockerSample},
    models::{HealthNginxKind, HealthScanChecks, HealthThreshold},
};
use std::collections::{HashMap, HashSet};

pub(crate) const MAX_OUTPUT: usize = 1024 * 1024;
const MAX_CONTAINERS: usize = 256;

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

pub(crate) fn script(checks: &HealthScanChecks, nonce: &str) -> String {
    let docker = checks.docker.is_some()
        || checks
            .nginx
            .as_ref()
            .is_some_and(|check| check.kind == HealthNginxKind::Container);
    let service = checks
        .nginx
        .as_ref()
        .filter(|check| check.kind == HealthNginxKind::Service);
    let url = checks.nginx.as_ref().filter(|check| !check.url.is_empty());
    let mut script = format!(
        "LC_ALL=C\nexport LC_ALL\nprintf '%s\\n' {}\nkernel=$(uname -s) || exit 1\nprintf 'SYSTEM\\t%s\\n' \"$kernel\"\nif [ \"$kernel\" != Linux ]; then printf '%s\\n' {}; exit 0; fi\n",
        quote(&format!("TERMFARO_HEALTH_{nonce}_BEGIN")),
        quote(&format!("TERMFARO_HEALTH_{nonce}_END")),
    );
    if checks.cpu.is_some() {
        script.push_str("if IFS= read -r cpu < /proc/stat; then printf 'CPU0\\t%s\\n' \"$cpu\"; else printf 'ERR\\tcpu\\t无法读取 /proc/stat\\n'; fi\n");
    }
    if checks.cpu.is_some() {
        script.push_str("if sleep 1; then if IFS= read -r cpu < /proc/stat; then printf 'CPU1\\t%s\\n' \"$cpu\"; else printf 'ERR\\tcpu\\t无法读取第二次 CPU 采样\\n'; fi; else printf 'ERR\\tcpu\\tCPU 采样等待失败\\n'; fi\n");
    }
    if checks.memory.is_some() {
        script.push_str("if [ -r /proc/meminfo ]; then while read -r key value rest; do case \"$key\" in MemTotal:|MemAvailable:) printf 'MEM\\t%s\\t%s\\n' \"$key\" \"$value\";; esac; done < /proc/meminfo; else printf 'ERR\\tmemory\\t无法读取 /proc/meminfo\\n'; fi\n");
    }
    if checks.disk.is_some() {
        script.push_str("if disk=$(df -Pk 2>/dev/null); then printf '%s\\n' \"$disk\" | while IFS= read -r line; do printf 'DISK\\t%s\\n' \"$line\"; done; else printf 'ERR\\tdisk\\tdf -Pk 执行失败\\n'; fi\n");
    }
    if docker {
        script.push_str("if command -v docker >/dev/null 2>&1; then\n if ids=$(docker container ls -aq --no-trunc 2>/dev/null); then\n  set -- $ids\n  valid=1\n  if [ \"$#\" -gt 256 ]; then valid=0; fi\n  for id do case \"$id\" in ''|*[!a-f0-9]*) valid=0;; esac; done\n  if [ \"$valid\" -eq 0 ]; then printf 'ERR\\tdocker\\t容器数量超过 256 或标识无效\\n';\n  elif [ \"$#\" -eq 0 ]; then printf 'DOCKER_EMPTY\\n';\n  elif containers=$(docker inspect --type container --format '{{.Id}}\t{{.Name}}\t{{.State.Status}}\t{{.State.ExitCode}}\t{{.RestartCount}}\t{{.State.OOMKilled}}\t{{if .State.Health}}{{.State.Health.Status}}{{end}}' \"$@\" 2>/dev/null); then printf '%s\\n' \"$containers\" | while IFS= read -r line; do printf 'DOCKER\\t%s\\n' \"$line\"; done;\n  else printf 'ERR\\tdocker\\t无法读取容器状态，请检查 Docker 服务及权限\\n'; fi\n else printf 'ERR\\tdocker\\t无法列出容器，请检查 Docker 服务及权限\\n'; fi\nelse printf 'ERR\\tdocker\\t未安装 Docker 命令\\n'; fi\n");
    }
    if let Some(check) = service {
        script.push_str(&format!("if command -v systemctl >/dev/null 2>&1; then\n if service=$(systemctl show --no-pager --property=ActiveState,SubState,MainPID -- {} 2>/dev/null); then printf '%s\\n' \"$service\" | while IFS= read -r line; do printf 'SERVICE\\t%s\\n' \"$line\"; done; else printf 'ERR\\tnginx\\t无法读取系统服务状态\\n'; fi\nelse printf 'ERR\\tnginx\\t未安装 systemctl 命令\\n'; fi\n", quote(&check.name)));
    }
    if let Some(check) = url {
        script.push_str(&format!("if command -v curl >/dev/null 2>&1; then\n if http=$(curl --silent --show-error --connect-timeout 3 --max-time 5 --output /dev/null --write-out '%{{http_code}}' -- {} 2>/dev/null); then printf 'HTTP\\t%s\\n' \"$http\"; else printf 'ERR\\thttp\\tHTTP 探测失败或超时\\n'; fi\nelse printf 'ERR\\thttp\\t未安装 curl 命令\\n'; fi\n", quote(&check.url)));
    }
    if !checks.ports.is_empty() {
        script.push_str("if command -v ss >/dev/null 2>&1; then\n if ports=$(ss -H -lnt 2>/dev/null); then printf 'PORTS_BEGIN\\n'; if [ -n \"$ports\" ]; then printf '%s\\n' \"$ports\" | while IFS= read -r line; do printf 'PORT\\t%s\\n' \"$line\"; done; fi\n else printf 'ERR\\tport\\tss 执行失败\\n'; fi\nelse printf 'ERR\\tport\\t未安装 ss 命令\\n'; fi\n");
    }
    script.push_str(&format!(
        "printf '%s\\n' {}\n",
        quote(&format!("TERMFARO_HEALTH_{nonce}_END"))
    ));
    script
}

#[derive(Debug)]
struct Container {
    id: String,
    name: String,
    status: String,
    exit_code: i32,
    restart_count: u32,
    oom: bool,
    health: String,
}

#[derive(Default)]
struct Collected {
    system: Option<String>,
    cpu: [Option<Vec<u64>>; 2],
    memory: HashMap<String, u64>,
    disks: Vec<String>,
    containers: Vec<Container>,
    docker_seen: bool,
    service: HashMap<String, String>,
    http: Option<u16>,
    ports_seen: bool,
    ports: HashSet<u16>,
    errors: HashMap<String, String>,
}

pub(crate) struct Collection {
    pub checks: Vec<HealthCheckResult>,
    pub docker: Vec<HealthDockerSample>,
    pub unsupported: bool,
}

fn number<T: std::str::FromStr>(value: &str, what: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("健康扫描的{what}不是有效数值。"))
}

fn collect(bytes: &[u8], nonce: &str) -> Result<Collected, String> {
    if bytes.len() > MAX_OUTPUT {
        return Err("健康扫描输出超过 1 MiB。".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "健康扫描输出不是 UTF-8 文本。")?;
    let begin = format!("TERMFARO_HEALTH_{nonce}_BEGIN");
    let end = format!("TERMFARO_HEALTH_{nonce}_END");
    let mut started = false;
    let mut finished = false;
    let mut output = Collected::default();
    for line in text.lines() {
        if line == begin {
            if started {
                return Err("健康扫描收到重复的数据起始标识。".into());
            }
            started = true;
            continue;
        }
        if line == end {
            if !started || finished {
                return Err("健康扫描的数据结束标识无效。".into());
            }
            finished = true;
            continue;
        }
        if !started || finished {
            continue;
        }
        let (kind, value) = line.split_once('\t').unwrap_or((line, ""));
        match kind {
            "SYSTEM" => {
                if output.system.replace(value.to_owned()).is_some() {
                    return Err("健康扫描系统标识重复。".into());
                }
            }
            "CPU0" | "CPU1" => {
                let mut fields = value.split_whitespace();
                if fields.next() != Some("cpu") {
                    return Err("CPU 采样缺少汇总标识。".into());
                }
                let counters: Vec<u64> = fields
                    .map(|field| number(field, "CPU 计数"))
                    .collect::<Result<_, _>>()?;
                if counters.len() < 8 || counters.len() > 10 {
                    return Err("CPU 采样字段数量无效。".into());
                }
                let index = usize::from(kind == "CPU1");
                if output.cpu[index].replace(counters).is_some() {
                    return Err("CPU 采样重复。".into());
                }
            }
            "MEM" => {
                let (key, value) = value.split_once('\t').ok_or("内存采样字段不完整。")?;
                if !matches!(key, "MemTotal:" | "MemAvailable:")
                    || output
                        .memory
                        .insert(key.to_owned(), number(value, "内存容量")?)
                        .is_some()
                {
                    return Err("内存采样字段无效或重复。".into());
                }
            }
            "DISK" => {
                if output.disks.len() >= 1025 {
                    return Err("磁盘挂载点超过 1024 个。".into());
                }
                output.disks.push(value.to_owned());
            }
            "DOCKER_EMPTY" => output.docker_seen = true,
            "DOCKER" => {
                let fields: Vec<_> = value.split('\t').collect();
                if fields.len() != 7
                    || fields[0].len() != 64
                    || !fields[0].bytes().all(|byte| byte.is_ascii_hexdigit())
                    || fields[1].is_empty()
                    || fields[1].len() > 256
                    || output.containers.len() >= MAX_CONTAINERS
                {
                    return Err("Docker 状态字段无效或超过限制。".into());
                }
                if !matches!(
                    fields[2],
                    "created"
                        | "running"
                        | "paused"
                        | "restarting"
                        | "removing"
                        | "exited"
                        | "dead"
                ) || !matches!(fields[5], "true" | "false")
                    || !matches!(
                        fields[6],
                        "" | "none" | "starting" | "healthy" | "unhealthy"
                    )
                {
                    return Err("Docker 状态值无效。".into());
                }
                if output
                    .containers
                    .iter()
                    .any(|container| container.id == fields[0])
                {
                    return Err("Docker 容器标识重复。".into());
                }
                output.containers.push(Container {
                    id: fields[0].into(),
                    name: fields[1].into(),
                    status: fields[2].into(),
                    exit_code: number(fields[3], "容器退出码")?,
                    restart_count: number(fields[4], "容器重启次数")?,
                    oom: fields[5] == "true",
                    health: fields[6].into(),
                });
                output.docker_seen = true;
            }
            "SERVICE" => {
                let (key, value) = value.split_once('=').ok_or("服务状态字段无效。")?;
                if !matches!(key, "ActiveState" | "SubState" | "MainPID")
                    || output
                        .service
                        .insert(key.to_owned(), value.to_owned())
                        .is_some()
                {
                    return Err("服务状态字段无效或重复。".into());
                }
            }
            "HTTP" => {
                let status: u16 = number(value, "HTTP 状态码")?;
                if !(100..=599).contains(&status) || output.http.replace(status).is_some() {
                    return Err("HTTP 状态码无效或重复。".into());
                }
            }
            "PORTS_BEGIN" => output.ports_seen = true,
            "PORT" => {
                let fields: Vec<_> = value.split_whitespace().collect();
                if fields.len() < 5 || fields[0] != "LISTEN" {
                    return Err("TCP 监听状态字段无效。".into());
                }
                let (_, port) = fields[3].rsplit_once(':').ok_or("TCP 监听地址缺少端口。")?;
                output.ports.insert(number(port, "监听端口")?);
            }
            "ERR" => {
                let (key, message) = value.split_once('\t').ok_or("检查错误信息不完整。")?;
                if !matches!(
                    key,
                    "cpu" | "memory" | "disk" | "docker" | "nginx" | "http" | "port"
                ) || message.is_empty()
                    || message.len() > 1024
                {
                    return Err("检查错误信息无效。".into());
                }
                output.errors.insert(key.to_owned(), message.to_owned());
            }
            _ => return Err("健康扫描包含未知的数据字段。".into()),
        }
    }
    if !started || !finished || output.system.is_none() {
        return Err("健康扫描未收到完整的数据边界。".into());
    }
    Ok(output)
}

fn result(
    kind: HealthCheckKind,
    name: impl Into<String>,
    status: HealthCheckStatus,
    value: Option<f64>,
    unit: Option<&str>,
    detail: impl Into<String>,
) -> HealthCheckResult {
    HealthCheckResult {
        kind,
        name: name.into(),
        status,
        value,
        unit: unit.map(str::to_owned),
        detail: detail.into(),
    }
}
fn unknown(
    kind: HealthCheckKind,
    name: impl Into<String>,
    message: impl Into<String>,
) -> HealthCheckResult {
    result(kind, name, HealthCheckStatus::Unknown, None, None, message)
}
fn usage(value: f64, threshold: &HealthThreshold) -> HealthCheckStatus {
    if value >= threshold.critical {
        HealthCheckStatus::Critical
    } else if value >= threshold.warning {
        HealthCheckStatus::Warning
    } else {
        HealthCheckStatus::Normal
    }
}
fn container_matches(name: &str, expected: &str) -> bool {
    name == expected || name.strip_prefix('/').is_some_and(|name| name == expected)
}

pub(crate) fn evaluate(
    bytes: &[u8],
    nonce: &str,
    checks: &HealthScanChecks,
    previous: &[HealthDockerSample],
    observed_at: u64,
) -> Result<Collection, String> {
    let raw = collect(bytes, nonce)?;
    if raw.system.as_deref() != Some("Linux") {
        return Ok(Collection {
            checks: vec![result(
                HealthCheckKind::Cpu,
                "操作系统",
                HealthCheckStatus::Unsupported,
                None,
                None,
                "首版健康扫描仅支持 Linux 远端主机。",
            )],
            docker: Vec::new(),
            unsupported: true,
        });
    }
    let mut results = Vec::new();
    if let Some(threshold) = &checks.cpu {
        let value = (|| -> Result<f64, String> {
            if let Some(error) = raw.errors.get("cpu") {
                return Err(error.clone());
            }
            let before = raw.cpu[0].as_ref().ok_or("缺少第一次 CPU 采样。")?;
            let after = raw.cpu[1].as_ref().ok_or("缺少第二次 CPU 采样。")?;
            let deltas: Vec<u64> = (0..8)
                .map(|index| {
                    after[index]
                        .checked_sub(before[index])
                        .ok_or_else(|| "CPU 计数发生重置。".to_owned())
                })
                .collect::<Result<_, _>>()?;
            let total = deltas
                .iter()
                .try_fold(0u64, |sum, value| sum.checked_add(*value))
                .ok_or("CPU 计数溢出。")?;
            let idle = deltas[3]
                .checked_add(deltas[4])
                .ok_or("CPU 空闲计数溢出。")?;
            if total == 0 {
                return Err("CPU 采样间隔内没有可用计数。".into());
            }
            Ok((total - idle) as f64 / total as f64 * 100.0)
        })();
        results.push(match value {
            Ok(value) => result(
                HealthCheckKind::Cpu,
                "CPU",
                usage(value, threshold),
                Some(value),
                Some("%"),
                "约 1 秒采样窗口的 CPU 利用率。",
            ),
            Err(error) => unknown(HealthCheckKind::Cpu, "CPU", error),
        });
    }
    if let Some(threshold) = &checks.memory {
        let value = (|| -> Result<f64, String> {
            if let Some(error) = raw.errors.get("memory") {
                return Err(error.clone());
            }
            let total = *raw.memory.get("MemTotal:").ok_or("缺少 MemTotal。")?;
            let available = *raw
                .memory
                .get("MemAvailable:")
                .ok_or("缺少 MemAvailable，无法判断可用内存。")?;
            if total == 0 || available > total {
                return Err("内存容量采样无效。".into());
            }
            Ok((total - available) as f64 / total as f64 * 100.0)
        })();
        results.push(match value {
            Ok(value) => result(
                HealthCheckKind::Memory,
                "内存",
                usage(value, threshold),
                Some(value),
                Some("%"),
                "按 MemAvailable 估计可用内存后计算已用比例。",
            ),
            Err(error) => unknown(HealthCheckKind::Memory, "内存", error),
        });
    }
    if let Some(check) = &checks.disk {
        if let Some(error) = raw.errors.get("disk") {
            results.push(unknown(HealthCheckKind::Disk, "磁盘", error));
        } else {
            let mut seen = HashSet::new();
            for line in raw.disks.iter().skip(1) {
                let fields: Vec<_> = line.split_whitespace().take(5).collect();
                if fields.len() != 5 {
                    return Err("磁盘采样字段数量无效。".into());
                }
                if check.mounts.is_empty()
                    && matches!(fields[0], "tmpfs" | "devtmpfs" | "udev" | "shm" | "none")
                {
                    continue;
                }
                let mut end = 0;
                let mut tokens = 0;
                let mut in_token = false;
                for (index, ch) in line.char_indices() {
                    if ch.is_whitespace() {
                        if in_token {
                            tokens += 1;
                            in_token = false;
                            if tokens == 5 {
                                end = index;
                                break;
                            }
                        }
                    } else {
                        in_token = true;
                    }
                }
                if end == 0 {
                    return Err("磁盘采样缺少挂载点。".into());
                }
                let mount = line[end..].trim_start();
                if !mount.starts_with('/') || mount.len() > 4096 || !seen.insert(mount.to_owned()) {
                    return Err("磁盘挂载点无效或重复。".into());
                }
                if !check.mounts.is_empty() && !check.mounts.iter().any(|value| value == mount) {
                    continue;
                }
                if check.mounts.is_empty() && fields[0] == "overlay" && mount != "/" {
                    continue;
                }
                let blocks: u64 = number(fields[1], "磁盘总容量")?;
                let available: i64 = number(fields[3], "磁盘可用容量")?;
                if blocks == 0 {
                    results.push(unknown(
                        HealthCheckKind::Disk,
                        mount,
                        "磁盘容量为零，无法计算可用率。",
                    ));
                    continue;
                }
                if available >= 0 && available as u64 > blocks {
                    return Err("磁盘可用容量超过总容量。".into());
                }
                let percentage = available.max(0) as f64 / blocks as f64 * 100.0;
                let status = if percentage <= check.critical {
                    HealthCheckStatus::Critical
                } else if percentage <= check.warning {
                    HealthCheckStatus::Warning
                } else {
                    HealthCheckStatus::Normal
                };
                results.push(result(
                    HealthCheckKind::Disk,
                    mount,
                    status,
                    Some(percentage),
                    Some("%"),
                    format!(
                        "可用 {:.2} GiB / {:.2} GiB。",
                        available.max(0) as f64 / 1048576.0,
                        blocks as f64 / 1048576.0
                    ),
                ));
            }
            for mount in &check.mounts {
                if !seen.contains(mount) {
                    results.push(unknown(
                        HealthCheckKind::Disk,
                        mount,
                        "未找到指定的挂载点。",
                    ));
                }
            }
            if !results
                .iter()
                .any(|item| item.kind == HealthCheckKind::Disk)
            {
                results.push(unknown(
                    HealthCheckKind::Disk,
                    "磁盘",
                    "没有可检查的磁盘挂载点。",
                ));
            }
        }
    }
    let mut samples = Vec::new();
    if let Some(check) = &checks.docker {
        if let Some(error) = raw.errors.get("docker") {
            results.push(unknown(HealthCheckKind::Docker, "Docker", error));
        } else if !raw.docker_seen {
            results.push(unknown(
                HealthCheckKind::Docker,
                "Docker",
                "缺少 Docker 检查结果。",
            ));
        } else {
            for container in &raw.containers {
                if check
                    .ignored
                    .iter()
                    .any(|name| container_matches(&container.name, name))
                {
                    continue;
                }
                let required = check
                    .required
                    .iter()
                    .any(|name| container_matches(&container.name, name));
                let abnormal = matches!(container.status.as_str(), "restarting" | "dead")
                    || container.health == "unhealthy"
                    || container.oom
                    || (container.status == "exited" && container.exit_code != 0)
                    || (required && container.status != "running");
                let status = if abnormal {
                    HealthCheckStatus::Critical
                } else if container.health == "starting" {
                    HealthCheckStatus::Unknown
                } else if matches!(container.status.as_str(), "created" | "paused" | "removing") {
                    HealthCheckStatus::Warning
                } else {
                    HealthCheckStatus::Normal
                };
                results.push(result(
                    HealthCheckKind::Docker,
                    &container.name,
                    status,
                    None,
                    None,
                    format!(
                        "状态 {}，退出码 {}，累计重启 {}，健康检查 {}{}。",
                        container.status,
                        container.exit_code,
                        container.restart_count,
                        if container.health.is_empty() {
                            "未配置"
                        } else {
                            &container.health
                        },
                        if container.oom {
                            "，曾发生 OOM"
                        } else {
                            ""
                        }
                    ),
                ));
                let previous = previous.iter().find(|sample| sample.id == container.id);
                let recent = previous.filter(|sample| {
                    observed_at > sample.observed_at
                        && observed_at - sample.observed_at
                            <= u64::from(check.restart_window_seconds) * 1000
                        && container.restart_count >= sample.restart_count
                });
                let (status, detail) = match recent {
                    Some(sample) => {
                        let count = container.restart_count - sample.restart_count;
                        let elapsed = (observed_at - sample.observed_at) / 1000;
                        (
                            if count >= check.restart_warning {
                                HealthCheckStatus::Warning
                            } else {
                                HealthCheckStatus::Normal
                            },
                            format!("过去 {elapsed} 秒重启增加 {count} 次。"),
                        )
                    }
                    None => (
                        HealthCheckStatus::Unknown,
                        "观察不足：缺少同一容器在配置窗口内的有效重启基线。".to_owned(),
                    ),
                };
                results.push(result(
                    HealthCheckKind::Docker,
                    format!("{} · 重启频率", container.name),
                    status,
                    None,
                    None,
                    detail,
                ));
                samples.push(HealthDockerSample {
                    id: container.id.clone(),
                    name: container.name.clone(),
                    restart_count: container.restart_count,
                    observed_at,
                });
            }
            for name in &check.required {
                if !raw
                    .containers
                    .iter()
                    .any(|container| container_matches(&container.name, name))
                {
                    results.push(result(
                        HealthCheckKind::Docker,
                        name,
                        HealthCheckStatus::Critical,
                        None,
                        None,
                        "要求运行的容器不存在。",
                    ));
                }
            }
            if samples.is_empty() && check.required.is_empty() {
                results.push(result(
                    HealthCheckKind::Docker,
                    "Docker",
                    HealthCheckStatus::Normal,
                    Some(0.0),
                    Some("containers"),
                    if raw.containers.is_empty() {
                        "当前没有容器。"
                    } else {
                        "全部容器已在忽略列表中。"
                    },
                ));
            }
        }
    }
    if let Some(check) = &checks.nginx {
        let service = match check.kind {
            HealthNginxKind::Service => {
                if let Some(error) = raw.errors.get("nginx") {
                    unknown(HealthCheckKind::Nginx, &check.name, error)
                } else if let (Some(active), Some(sub), Some(pid)) = (
                    raw.service.get("ActiveState"),
                    raw.service.get("SubState"),
                    raw.service.get("MainPID"),
                ) {
                    let pid: u64 = number(pid, "服务进程 ID")?;
                    result(
                        HealthCheckKind::Nginx,
                        &check.name,
                        if active == "active" && sub == "running" && pid > 0 {
                            HealthCheckStatus::Normal
                        } else {
                            HealthCheckStatus::Critical
                        },
                        None,
                        None,
                        format!("服务状态 {active}/{sub}，主进程 {pid}。"),
                    )
                } else {
                    unknown(
                        HealthCheckKind::Nginx,
                        &check.name,
                        "缺少完整的系统服务状态。",
                    )
                }
            }
            HealthNginxKind::Container => {
                if let Some(error) = raw.errors.get("docker") {
                    unknown(HealthCheckKind::Nginx, &check.name, error)
                } else if let Some(container) = raw
                    .containers
                    .iter()
                    .find(|container| container_matches(&container.name, &check.name))
                {
                    result(
                        HealthCheckKind::Nginx,
                        &check.name,
                        if container.status != "running"
                            || container.health == "unhealthy"
                            || container.oom
                        {
                            HealthCheckStatus::Critical
                        } else if container.health == "starting" {
                            HealthCheckStatus::Unknown
                        } else {
                            HealthCheckStatus::Normal
                        },
                        None,
                        None,
                        format!(
                            "容器状态 {}，健康检查 {}。",
                            container.status,
                            if container.health.is_empty() {
                                "未配置"
                            } else {
                                &container.health
                            }
                        ),
                    )
                } else if raw.docker_seen {
                    result(
                        HealthCheckKind::Nginx,
                        &check.name,
                        HealthCheckStatus::Critical,
                        None,
                        None,
                        "指定的 Nginx 容器不存在。",
                    )
                } else {
                    unknown(
                        HealthCheckKind::Nginx,
                        &check.name,
                        "缺少 Docker 检查结果。",
                    )
                }
            }
        };
        results.push(service);
        if !check.url.is_empty() {
            results.push(if let Some(error) = raw.errors.get("http") {
                unknown(HealthCheckKind::Nginx, "HTTP 探测", error)
            } else if let Some(status) = raw.http {
                result(
                    HealthCheckKind::Nginx,
                    "HTTP 探测",
                    if status == check.expected_status {
                        HealthCheckStatus::Normal
                    } else {
                        HealthCheckStatus::Critical
                    },
                    Some(f64::from(status)),
                    Some("HTTP"),
                    format!("期望 HTTP {}，实际 HTTP {status}。", check.expected_status),
                )
            } else {
                unknown(HealthCheckKind::Nginx, "HTTP 探测", "缺少 HTTP 状态码。")
            });
        }
    }
    for port in &checks.ports {
        results.push(if let Some(error) = raw.errors.get("port") {
            unknown(HealthCheckKind::Port, port.to_string(), error)
        } else if !raw.ports_seen {
            unknown(
                HealthCheckKind::Port,
                port.to_string(),
                "缺少 TCP 监听检查结果。",
            )
        } else {
            result(
                HealthCheckKind::Port,
                port.to_string(),
                if raw.ports.contains(port) {
                    HealthCheckStatus::Normal
                } else {
                    HealthCheckStatus::Critical
                },
                Some(f64::from(*port)),
                Some("TCP"),
                if raw.ports.contains(port) {
                    "存在 TCP 监听；此检查不代表外部可访问。"
                } else {
                    "未发现指定端口的 TCP 监听。"
                },
            )
        });
    }
    Ok(Collection {
        checks: results,
        docker: samples,
        unsupported: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{HealthDiskCheck, HealthDockerCheck, HealthNginxCheck};
    fn checks() -> HealthScanChecks {
        HealthScanChecks {
            cpu: None,
            memory: None,
            disk: None,
            docker: None,
            nginx: None,
            ports: Vec::new(),
        }
    }
    fn frame(body: &str) -> Vec<u8> {
        format!("unrelated login banner\nTERMFARO_HEALTH_fixture_BEGIN\nSYSTEM\tLinux\n{body}TERMFARO_HEALTH_fixture_END\n").into_bytes()
    }
    fn docker(status: &str, code: i32, restarts: u32) -> String {
        format!(
            "DOCKER\t{}\t/service\t{status}\t{code}\t{restarts}\tfalse\t\n",
            "a".repeat(64)
        )
    }
    fn docker_checks() -> HealthScanChecks {
        HealthScanChecks {
            docker: Some(HealthDockerCheck {
                required: Vec::new(),
                ignored: Vec::new(),
                restart_warning: 3,
                restart_window_seconds: 120,
            }),
            ..checks()
        }
    }

    #[test]
    fn cpu_memory_disk_use_real_counters_and_preserve_mount_names() {
        let options = HealthScanChecks {
            cpu: Some(HealthThreshold {
                warning: 80.0,
                critical: 95.0,
            }),
            memory: Some(HealthThreshold {
                warning: 80.0,
                critical: 95.0,
            }),
            disk: Some(HealthDiskCheck {
                warning: 15.0,
                critical: 5.0,
                mounts: Vec::new(),
            }),
            ..checks()
        };
        let result=evaluate(&frame("CPU0\tcpu 100 0 100 800 0 0 0 0 0 0\nCPU1\tcpu 150 0 125 825 0 0 0 0 0 0\nMEM\tMemTotal:\t1000\nMEM\tMemAvailable:\t200\nDISK\tFilesystem 1024-blocks Used Available Capacity Mounted on\nDISK\t/dev/disk 1000 970 30 97% /data two  spaces\nDISK\ttmpfs 1000 0 1000 0% /run\n"),"fixture",&options,&[],42).unwrap();
        assert_eq!(result.checks.len(), 3);
        assert_eq!(result.checks[0].value, Some(75.0));
        assert_eq!(result.checks[1].value, Some(80.0));
        assert_eq!(result.checks[1].status, HealthCheckStatus::Warning);
        assert_eq!(result.checks[2].name, "/data two  spaces");
        assert_eq!(result.checks[2].value, Some(3.0));
        assert_eq!(result.checks[2].status, HealthCheckStatus::Critical);
    }
    #[test]
    fn reset_cpu_and_missing_memavailable_are_unknown_not_zero_or_healthy() {
        let options = HealthScanChecks {
            cpu: Some(HealthThreshold {
                warning: 80.0,
                critical: 95.0,
            }),
            memory: Some(HealthThreshold {
                warning: 80.0,
                critical: 95.0,
            }),
            ..checks()
        };
        let result=evaluate(&frame("CPU0\tcpu 100 0 100 800 0 0 0 0\nCPU1\tcpu 1 0 1 8 0 0 0 0\nMEM\tMemTotal:\t1000\n"),"fixture",&options,&[],42).unwrap();
        assert!(result
            .checks
            .iter()
            .all(|check| check.status == HealthCheckStatus::Unknown && check.value.is_none()));
        assert!(result.checks[0].detail.contains("重置"));
        assert!(result.checks[1].detail.contains("MemAvailable"));
    }
    #[test]
    fn disk_explicit_virtual_mount_and_missing_mount_remain_visible() {
        let options = HealthScanChecks {
            disk: Some(HealthDiskCheck {
                warning: 15.0,
                critical: 5.0,
                mounts: vec!["/run".into(), "/not-mounted".into()],
            }),
            ..checks()
        };
        let result=evaluate(&frame("DISK\tFilesystem 1024-blocks Used Available Capacity Mounted on\nDISK\ttmpfs 1000 0 1000 0% /run\n"),"fixture",&options,&[],42).unwrap();
        assert_eq!(result.checks.len(), 2);
        assert_eq!(result.checks[0].name, "/run");
        assert_eq!(result.checks[0].status, HealthCheckStatus::Normal);
        assert_eq!(result.checks[1].name, "/not-mounted");
        assert_eq!(result.checks[1].status, HealthCheckStatus::Unknown);
    }
    #[test]
    fn docker_ignored_containers_are_explicit_and_pending_health_is_unknown() {
        let mut options = docker_checks();
        options
            .docker
            .as_mut()
            .unwrap()
            .ignored
            .push("service".into());
        let collected = evaluate(
            &frame(&docker("running", 0, 0)),
            "fixture",
            &options,
            &[],
            1000,
        )
        .unwrap();
        assert_eq!(collected.checks.len(), 1);
        assert!(collected.checks[0].detail.contains("忽略"));
        assert!(collected.docker.is_empty());
        options.docker.as_mut().unwrap().ignored.clear();
        let body = format!(
            "DOCKER\t{}\t/service\trunning\t0\t0\tfalse\tstarting\n",
            "a".repeat(64)
        );
        let collected = evaluate(&frame(&body), "fixture", &options, &[], 1000).unwrap();
        assert_eq!(collected.checks[0].status, HealthCheckStatus::Unknown);
    }

    #[test]
    fn docker_exited_zero_is_info_unless_explicitly_required() {
        let mut options = docker_checks();
        let bytes = frame(&docker("exited", 0, 100));
        let result = evaluate(&bytes, "fixture", &options, &[], 1000).unwrap();
        assert_eq!(result.checks[0].status, HealthCheckStatus::Normal);
        assert_eq!(result.checks[1].status, HealthCheckStatus::Unknown);
        assert_eq!(result.docker[0].name, "/service");
        options
            .docker
            .as_mut()
            .unwrap()
            .required
            .push("service".into());
        let result = evaluate(&bytes, "fixture", &options, &[], 1000).unwrap();
        assert_eq!(result.checks[0].status, HealthCheckStatus::Critical);
    }
    #[test]
    fn docker_restart_frequency_uses_same_id_recent_delta_and_resets_baselines() {
        let options = docker_checks();
        let baseline = HealthDockerSample {
            id: "a".repeat(64),
            name: "/service".into(),
            restart_count: 100,
            observed_at: 1000,
        };
        let recent = evaluate(
            &frame(&docker("running", 0, 103)),
            "fixture",
            &options,
            std::slice::from_ref(&baseline),
            61000,
        )
        .unwrap();
        assert_eq!(recent.checks[1].status, HealthCheckStatus::Warning);
        assert!(recent.checks[1].detail.contains("增加 3 次"));
        for (count, time) in [(99, 61000), (103, 500000)] {
            let result = evaluate(
                &frame(&docker("running", 0, count)),
                "fixture",
                &options,
                std::slice::from_ref(&baseline),
                time,
            )
            .unwrap();
            assert_eq!(result.checks[1].status, HealthCheckStatus::Unknown);
        }
        let other = HealthDockerSample {
            id: "b".repeat(64),
            ..baseline
        };
        let result = evaluate(
            &frame(&docker("running", 0, 1000)),
            "fixture",
            &options,
            &[other],
            61000,
        )
        .unwrap();
        assert_eq!(result.checks[1].status, HealthCheckStatus::Unknown);
    }
    #[test]
    fn docker_failed_exit_restarting_and_missing_required_are_abnormal() {
        let mut options = docker_checks();
        options
            .docker
            .as_mut()
            .unwrap()
            .required
            .push("absent".into());
        for (status, code) in [("exited", 1), ("restarting", 0)] {
            let result = evaluate(
                &frame(&docker(status, code, 0)),
                "fixture",
                &options,
                &[],
                1000,
            )
            .unwrap();
            assert_eq!(result.checks[0].status, HealthCheckStatus::Critical);
            assert_eq!(result.checks.last().unwrap().name, "absent");
            assert_eq!(
                result.checks.last().unwrap().status,
                HealthCheckStatus::Critical
            );
        }
    }
    #[test]
    fn nginx_service_active_exited_is_not_a_running_nginx_and_http_is_separate() {
        let options = HealthScanChecks {
            nginx: Some(HealthNginxCheck {
                kind: HealthNginxKind::Service,
                name: "nginx.service".into(),
                url: "http://127.0.0.1/health".into(),
                expected_status: 200,
            }),
            ..checks()
        };
        let result=evaluate(&frame("SERVICE\tActiveState=active\nSERVICE\tSubState=exited\nSERVICE\tMainPID=0\nHTTP\t200\n"),"fixture",&options,&[],1000).unwrap();
        assert_eq!(result.checks[0].status, HealthCheckStatus::Critical);
        assert_eq!(result.checks[1].status, HealthCheckStatus::Normal);
        let result = evaluate(
            &frame("ERR\tnginx\tpermission denied\nERR\thttp\tcurl missing\n"),
            "fixture",
            &options,
            &[],
            1000,
        )
        .unwrap();
        assert!(result
            .checks
            .iter()
            .all(|check| check.status == HealthCheckStatus::Unknown));
    }
    #[test]
    fn nginx_container_mode_works_without_enabling_generic_docker_checks() {
        let options = HealthScanChecks {
            nginx: Some(HealthNginxCheck {
                kind: HealthNginxKind::Container,
                name: "service".into(),
                url: String::new(),
                expected_status: 200,
            }),
            ..checks()
        };
        let result = evaluate(
            &frame(&docker("running", 0, 0)),
            "fixture",
            &options,
            &[],
            1000,
        )
        .unwrap();
        assert_eq!(result.checks.len(), 1);
        assert_eq!(result.checks[0].kind, HealthCheckKind::Nginx);
        assert_eq!(result.checks[0].status, HealthCheckStatus::Normal);
        assert!(result.docker.is_empty());
    }
    #[test]
    fn ports_support_ipv4_and_ipv6_and_never_claim_external_reachability() {
        let options = HealthScanChecks {
            ports: vec![22, 443, 8080],
            ..checks()
        };
        let result=evaluate(&frame("PORTS_BEGIN\nPORT\tLISTEN 0 128 0.0.0.0:22 0.0.0.0:*\nPORT\tLISTEN 0 128 [::]:443 [::]:*\n"),"fixture",&options,&[],1000).unwrap();
        assert_eq!(result.checks[0].status, HealthCheckStatus::Normal);
        assert_eq!(result.checks[1].status, HealthCheckStatus::Normal);
        assert_eq!(result.checks[2].status, HealthCheckStatus::Critical);
        assert!(result.checks[0].detail.contains("不代表外部可访问"));
    }
    #[test]
    fn framing_duplicate_records_invalid_numbers_and_oversize_never_become_healthy() {
        let options = checks();
        assert!(evaluate(b"server banner only", "fixture", &options, &[], 0).is_err());
        assert!(evaluate(&frame("CPU0\tcpu invalid\n"), "fixture", &options, &[], 0).is_err());
        assert!(evaluate(&frame("SYSTEM\tLinux\n"), "fixture", &options, &[], 0).is_err());
        assert!(evaluate(&vec![b'a'; MAX_OUTPUT + 1], "fixture", &options, &[], 0).is_err());
        let result = evaluate(
            b"TERMFARO_HEALTH_fixture_BEGIN\nSYSTEM\tDarwin\nTERMFARO_HEALTH_fixture_END\n",
            "fixture",
            &options,
            &[],
            0,
        )
        .unwrap();
        assert!(result.unsupported);
        assert!(result
            .checks
            .iter()
            .all(|check| check.status == HealthCheckStatus::Unsupported));
    }
    #[test]
    #[cfg(unix)]
    fn real_shell_script_passes_dynamic_values_literally_without_network_or_configuration_dumps() {
        use std::{
            fs,
            io::Write,
            os::unix::fs::PermissionsExt,
            process::{Command, Stdio},
        };
        let directory = tempfile::tempdir().unwrap();
        let executable = |name: &str, body: &str| {
            let file = directory.path().join(name);
            fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
        };
        executable("uname", "printf 'Linux\\n'");
        executable("systemctl","for argument do last=$argument; done; printf '%s' \"$last\" > \"$UNIT_CAPTURE\"; printf 'ActiveState=active\\nSubState=running\\nMainPID=42\\n'");
        executable("curl","for argument do last=$argument; done; printf '%s' \"$last\" > \"$URL_CAPTURE\"; printf '200'");
        let unit = "nginx'; exit 42; #";
        let url = "https://health.invalid/a'$(touch injected)";
        let options = HealthScanChecks {
            nginx: Some(HealthNginxCheck {
                kind: HealthNginxKind::Service,
                name: unit.into(),
                url: url.into(),
                expected_status: 200,
            }),
            ..checks()
        };
        let input = script(&options, "fixture");
        assert!(!input.contains("nginx -T"));
        assert!(!input.contains("Config.Env"));
        assert!(!input.contains("sudo"));
        let mut process = Command::new("/bin/sh")
            .arg("-s")
            .env("PATH", directory.path())
            .env("UNIT_CAPTURE", directory.path().join("unit"))
            .env("URL_CAPTURE", directory.path().join("url"))
            .current_dir(directory.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        process
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = process.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("unit")).unwrap(),
            unit
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("url")).unwrap(),
            url
        );
        assert!(!directory.path().join("injected").exists());
        let result = evaluate(&output.stdout, "fixture", &options, &[], 1000).unwrap();
        assert!(result
            .checks
            .iter()
            .all(|check| check.status == HealthCheckStatus::Normal));
    }
}
