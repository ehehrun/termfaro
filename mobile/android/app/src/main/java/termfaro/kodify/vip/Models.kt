package termfaro.kodify.vip

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement

@Serializable
data class Host(
    val id: String,
    val name: String,
    val hostname: String,
    val port: Int,
    val username: String,
    val group: String,
    val tags: List<String>,
    val identityFile: String,
    val credentialId: String? = null,
    val jumpserver: Jumpserver? = null,
    val jumpserverMenu: Boolean? = null,
    val proxyJump: String,
    val note: String,
    val favorite: Boolean,
    val theme: JsonElement? = null,
    val createdAt: Long? = null,
    val lastUsedAt: Long? = null,
    val icon: String? = null,
    val detectedIcon: String? = null,
    val startupCommand: String? = null,
    val idleTimeoutMinutes: Int? = null,
) {
    init {
        require(idleTimeoutMinutes == null || idleTimeoutMinutes in 0..1440) {
            "空闲自动断开时间需要为 0–1440 分钟，0 表示关闭。"
        }
    }
}

@Serializable data class Jumpserver(val asset: String, val username: String)

@Serializable
data class Credential(
    val kind: String,
    val id: String,
    val name: String,
    val username: String,
    val identityFile: String? = null,
    val storedPrivateKey: Boolean? = null,
    val publicKey: String? = null,
)

@Serializable
data class Workspace(
    val version: Int = 1,
    val hosts: List<Host> = emptyList(),
    val snippets: JsonArray = JsonArray(emptyList()),
    val tunnels: JsonArray = JsonArray(emptyList()),
    val groups: JsonArray? = null,
    val localTerminals: JsonArray? = null,
    val serialConnections: JsonArray? = null,
    val savedWorkspaces: JsonArray? = null,
    val healthScans: JsonArray? = null,
)

@Serializable
data class CredentialStore(
    val version: Int = 1,
    val credentials: List<Credential> = emptyList(),
    val passwords: Map<String, String> = emptyMap(),
    val private_keys: Map<String, String> = emptyMap(),
)

@Serializable data class TrustedKey(val host: String, val type: String, val key: String)

@Serializable data class HostTrust(val keys: List<TrustedKey> = emptyList())

data class RemoteFile(val name: String, val size: Long, val directory: Boolean, val modified: Long)
