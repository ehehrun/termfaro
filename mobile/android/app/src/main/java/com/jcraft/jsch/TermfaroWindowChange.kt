package com.jcraft.jsch

object TermfaroWindowChange {
    fun resize(channel: ChannelShell, columns: Int, rows: Int) {
        check(channel.isConnected) { "SSH 终端已断开" }
        val request =
            object : RequestWindowChange() {
                // RFC 4254 §6.7 requires want_reply=false, including after connect(timeout).
                override fun setReply(reply: Boolean) {
                    super.setReply(false)
                }
            }
        request.setSize(columns, rows, 0, 0)
        request.request(channel.getSession(), channel)
    }
}
