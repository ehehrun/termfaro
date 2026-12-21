package termfaro.kodify.vip

data class ImportPreview(
    val payload: TransferPayload,
    val revision: String,
    val warnings: List<String>,
    val localCredentials: List<Credential>,
    val hostsToInsert: List<Host>,
    val credentialsToInsert: List<Credential>,
) {
    val newHosts: Int get() = hostsToInsert.size
    val newCredentials: Int get() = credentialsToInsert.size
    val skippedHosts: Int get() = payload.hosts.size - newHosts
    val skippedCredentials: Int get() = payload.credentials.size - newCredentials
}

internal fun mergeImport(
    workspace: Workspace,
    credentials: CredentialStore,
    payload: TransferPayload,
): Pair<Workspace, CredentialStore> {
    require(payload.version == 1) { "不支持的导入版本" }
    val incomingCredentials = payload.credentials.associateBy { it.id }
    require(
        payload.hosts.map { it.id }.toSet().size == payload.hosts.size &&
            incomingCredentials.size == payload.credentials.size
    ) {
        "导入记录 ID 重复"
    }
    require(payload.hosts.isNotEmpty() || payload.credentials.isNotEmpty()) { "没有可导入的记录" }
    val incomingIds = incomingCredentials.keys
    val currentHostIds = workspace.hosts.map { it.id }.toSet()
    val currentCredentials = credentials.credentials.associateBy { it.id }
    require(
        payload.passwords.keys.all { it in incomingIds } &&
            payload.private_keys.keys.all { it in incomingIds }
    ) {
        "凭据内容引用未知 ID"
    }
    payload.credentials.forEach { credential ->
        require(
            credential.id.isNotBlank() &&
                credential.name.isNotBlank() &&
                credential.kind in setOf("password", "sshKey")
        ) {
            "凭据记录无效"
        }
        if (credential.kind == "password") {
            require(
                credential.username.isNotBlank() &&
                    payload.passwords.containsKey(credential.id) &&
                    !payload.private_keys.containsKey(credential.id) &&
                    credential.identityFile == null &&
                    credential.storedPrivateKey == null &&
                    credential.publicKey == null
            ) {
                "密码凭据内容不完整"
            }
        } else {
            require(credential.identityFile != null) { "私钥凭据缺少 identityFile 字段" }
            require(!payload.passwords.containsKey(credential.id)) { "私钥凭据包含错误的密码字段" }
            if (credential.storedPrivateKey == true) {
                val key =
                    checkNotNull(payload.private_keys[credential.id]) { "已保存的私钥内容缺失" }
                        .toByteArray(Charsets.UTF_8)
                require(key.size <= 65536) { "私钥超过64 KiB" }
                try {
                    com.jcraft.jsch.JSch().apply {
                        addIdentity(credential.id, key, null, null)
                        removeAllIdentity()
                    }
                } finally {
                    key.fill(0)
                }
            } else
                require(!payload.private_keys.containsKey(credential.id)) { "文件引用私钥不能隐式转换为已保存私钥" }
        }
        check(credential.id !in currentHostIds) { "跨类型 ID 冲突：${credential.id}" }
        if (credential.id !in currentCredentials) {
            check(credential.id !in credentials.passwords && credential.id !in credentials.private_keys) {
                "本机同 ID 已有秘密，无法覆盖：${credential.name}"
            }
        }
    }
    payload.hosts.forEach { host ->
        require(
            host.id.isNotBlank() &&
                host.name.isNotBlank() &&
                host.hostname.isNotBlank() &&
                host.port in 1..65535
        ) {
            "主机记录无效"
        }
        host.jumpserver?.let {
            require(listOf(it.asset, it.username).all { part -> part.isNotBlank() && '@' !in part }) {
                "JumpServer 组件无效"
            }
            if (host.id !in currentHostIds || host.credentialId == null) {
                val bound =
                    host.credentialId?.let { id -> currentCredentials[id] ?: incomingCredentials[id] }
                val username = if (bound?.kind == "password") bound.username else host.username
                require(username.isNotBlank() && '@' !in username) { "JumpServer 组件无效" }
            }
        }
        check(host.id !in currentCredentials && host.id !in incomingIds) {
            "跨类型 ID 冲突：${host.id}"
        }
    }
    val hostsToInsert = payload.hosts.filter { it.id !in currentHostIds }
    val credentialsToInsert = payload.credentials.filter { it.id !in currentCredentials }
    val credentialIdsToInsert = credentialsToInsert.map { it.id }.toSet()
    return workspace.copy(hosts = workspace.hosts + hostsToInsert) to
        credentials.copy(
            credentials = credentials.credentials + credentialsToInsert,
            passwords = credentials.passwords + payload.passwords.filterKeys(credentialIdsToInsert::contains),
            private_keys = credentials.private_keys + payload.private_keys.filterKeys(credentialIdsToInsert::contains),
        )
}
