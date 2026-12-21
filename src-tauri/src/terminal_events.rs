use crate::terminal::TerminalEvent;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Condvar, Mutex,
};
use std::time::{Duration, Instant};
use tauri::ipc::Channel;

#[derive(Clone)]
pub(crate) struct WindowOwner {
    pub label: String,
    alive: Arc<AtomicBool>,
}

impl WindowOwner {
    pub fn new(label: String) -> Self {
        Self {
            label,
            alive: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::Acquire)
    }
    pub fn close(&self) {
        self.alive.store(false, Ordering::Release);
    }
}

struct Binding {
    owner: WindowOwner,
    channel: Channel<TerminalEvent>,
    paused: Option<String>,
    pending: usize,
    authenticating: Option<String>,
    closed: bool,
}

struct Inner {
    binding: Mutex<Binding>,
    available: Condvar,
}

/// All producers retain this shared binding, rather than a window-specific Channel clone.
#[derive(Clone)]
pub(crate) struct TerminalEvents(Arc<Inner>);

impl TerminalEvents {
    pub fn new(owner: WindowOwner, channel: Channel<TerminalEvent>) -> Self {
        Self(Arc::new(Inner {
            binding: Mutex::new(Binding {
                owner,
                channel,
                paused: None,
                pending: 0,
                authenticating: None,
                closed: false,
            }),
            available: Condvar::new(),
        }))
    }

    pub fn send(&self, event: TerminalEvent) -> Result<(), String> {
        self.send_with_output_limit(event, usize::MAX)
    }

    pub fn send_bounded_output(&self, data: Vec<u8>, limit: usize) -> Result<(), String> {
        if data.len() > limit {
            return Err("Terminal output chunk exceeds the pending output limit".into());
        }
        self.send_with_output_limit(TerminalEvent::Output { data }, limit)
    }

    fn send_with_output_limit(&self, event: TerminalEvent, limit: usize) -> Result<(), String> {
        let bytes = match &event {
            TerminalEvent::Output { data } => data.len(),
            _ => 0,
        };
        let mut binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        while (binding.paused.is_some() || binding.pending > limit - bytes)
            && !binding.closed
            && binding.owner.is_alive()
        {
            binding = self
                .0
                .available
                .wait(binding)
                .map_err(|error| error.to_string())?;
        }
        if binding.closed || !binding.owner.is_alive() {
            return Err("会话窗口已关闭。".into());
        }
        let authenticating = match &event {
            TerminalEvent::Auth { prompt_id, .. } => Some(prompt_id.clone()),
            _ => None,
        };
        binding
            .channel
            .send(event)
            .map_err(|error| error.to_string())?;
        binding.pending += bytes;
        if authenticating.is_some() {
            binding.authenticating = authenticating;
        }
        Ok(())
    }

    pub fn authorize(&self, label: &str, allow_paused: bool) -> Result<(), String> {
        self.with_owner(label, allow_paused, || Ok(()))
    }

    pub fn with_owner<T>(
        &self,
        label: &str,
        allow_paused: bool,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        if binding.closed || !binding.owner.is_alive() {
            return Err("会话已经结束。".into());
        }
        if binding.owner.label != label {
            return Err("此会话已不属于当前窗口。".into());
        }
        if !allow_paused && binding.paused.is_some() {
            return Err("会话正在移动到独立窗口。".into());
        }
        operation()
    }

    pub fn close_if_owned(&self, label: &str) -> Result<bool, String> {
        let mut binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        if binding.owner.label != label {
            return Ok(false);
        }
        binding.closed = true;
        self.0.available.notify_all();
        Ok(true)
    }

    pub fn owner_alive(&self) -> Result<bool, String> {
        let binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        Ok(!binding.closed && binding.owner.is_alive())
    }

    pub fn acknowledge(&self, label: &str, bytes: usize) -> Result<(), String> {
        let mut binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        if binding.owner.label != label {
            return Err("此会话已不属于当前窗口。".into());
        }
        if bytes > binding.pending {
            return Err("Invalid terminal output acknowledgement".into());
        }
        binding.pending -= bytes;
        self.0.available.notify_all();
        Ok(())
    }

    pub fn authentication_answered(&self, prompt: &str) -> Result<(), String> {
        let mut binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        if binding.authenticating.as_deref() == Some(prompt) {
            binding.authenticating = None;
        }
        Ok(())
    }

    pub fn pause(&self, label: &str, transfer: &str) -> Result<(), String> {
        let mut binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        if binding.owner.label != label || !binding.owner.is_alive() || binding.closed {
            return Err("此会话已不属于当前窗口。".into());
        }
        if binding.paused.is_some() {
            return Err("会话已经在移动中。".into());
        }
        if binding.authenticating.is_some() {
            return Err("请完成当前身份验证后再移动会话。".into());
        }
        binding.paused = Some(transfer.to_owned());
        let deadline = Instant::now() + Duration::from_secs(5);
        while binding.pending > 0 && !binding.closed && binding.owner.is_alive() {
            let timeout = deadline.saturating_duration_since(Instant::now());
            if timeout.is_zero() {
                binding.paused = None;
                self.0.available.notify_all();
                return Err("终端画面尚未完成接收，请稍后再移动。".into());
            }
            binding = self
                .0
                .available
                .wait_timeout(binding, timeout)
                .map_err(|error| error.to_string())?
                .0;
        }
        if binding.closed || !binding.owner.is_alive() {
            binding.paused = None;
            self.0.available.notify_all();
            return Err("会话窗口已关闭。".into());
        }
        if let Err(error) = binding.channel.send(TerminalEvent::TransferPaused {
            transfer_id: transfer.to_owned(),
        }) {
            binding.paused = None;
            self.0.available.notify_all();
            return Err(format!("无法确认终端画面暂停：{error}"));
        }
        Ok(())
    }

    pub fn cancel(&self, transfer: &str) -> Result<(), String> {
        let mut binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        if binding.paused.as_deref() != Some(transfer) {
            return Err("会话移动请求已结束。".into());
        }
        binding.paused = None;
        self.0.available.notify_all();
        Ok(())
    }

    pub fn commit(
        &self,
        transfer: &str,
        owner: WindowOwner,
        channel: Channel<TerminalEvent>,
        notify_source: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut binding = self.0.binding.lock().map_err(|error| error.to_string())?;
        if binding.paused.as_deref() != Some(transfer)
            || binding.closed
            || !binding.owner.is_alive()
            || !owner.is_alive()
        {
            return Err("会话移动请求已结束。".into());
        }
        if binding.pending != 0 {
            return Err("终端画面尚未完成接收。".into());
        }
        notify_source()?;
        binding.owner = owner;
        binding.channel = channel;
        binding.paused = None;
        self.0.available.notify_all();
        Ok(())
    }

    pub fn close(&self) -> Result<(), String> {
        self.0
            .binding
            .lock()
            .map_err(|error| error.to_string())?
            .closed = true;
        self.0.available.notify_all();
        Ok(())
    }

    #[cfg(test)]
    pub fn testing(channel: Channel<TerminalEvent>) -> Self {
        Self::new(WindowOwner::new("main".into()), channel)
    }

    #[cfg(test)]
    pub fn silent() -> Self {
        Self::testing(Channel::new(|_| Ok(())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn owned_close_before_commit_rejects_transfer_without_notifying_source() {
        let events = TerminalEvents::silent();
        events.pause("main", "transfer").unwrap();
        let closing = events.clone();
        assert!(std::thread::spawn(move || closing.close_if_owned("main"))
            .join()
            .unwrap()
            .unwrap());
        let moving = events.clone();
        assert!(std::thread::spawn(move || moving.commit(
            "transfer",
            WindowOwner::new("session-target".into()),
            Channel::new(|_| Ok(())),
            || panic!("A closed session must never announce a transfer"),
        ))
        .join()
        .unwrap()
        .is_err());
        assert!(!events.owner_alive().unwrap());
        assert!(events.authorize("main", true).is_err());
        assert!(events.authorize("session-target", true).is_err());
    }

    #[test]
    fn commit_serializes_with_a_waiting_old_owner_close_and_keeps_the_target_open() {
        let events = TerminalEvents::silent();
        events.pause("main", "transfer").unwrap();
        let (notifying, notified) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let moving = events.clone();
        let commit = std::thread::spawn(move || {
            moving.commit(
                "transfer",
                WindowOwner::new("session-target".into()),
                Channel::new(|_| Ok(())),
                || {
                    notifying.send(()).unwrap();
                    resume.recv().unwrap();
                    Ok(())
                },
            )
        });
        notified.recv_timeout(Duration::from_secs(1)).unwrap();
        let (starting, started) = mpsc::channel();
        let (closed, result) = mpsc::channel();
        let closing = events.clone();
        let close = std::thread::spawn(move || {
            starting.send(()).unwrap();
            closed.send(closing.close_if_owned("main")).unwrap();
        });
        started.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(result.recv_timeout(Duration::from_millis(20)).is_err());
        release.send(()).unwrap();
        commit.join().unwrap().unwrap();
        assert!(!result
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap());
        close.join().unwrap();
        events.authorize("session-target", false).unwrap();
        assert!(events.owner_alive().unwrap());
        assert!(!events.close_if_owned("main").unwrap());
        assert!(events.close_if_owned("session-target").unwrap());
        assert!(!events.owner_alive().unwrap());
    }

    #[test]
    fn destroyed_owner_can_still_claim_its_own_session_for_cleanup() {
        let owner = WindowOwner::new("session-closed".into());
        let events = TerminalEvents::new(owner.clone(), Channel::new(|_| Ok(())));
        owner.close();
        assert!(!events.close_if_owned("main").unwrap());
        assert!(events.close_if_owned("session-closed").unwrap());
        assert!(events.0.binding.lock().unwrap().closed);
    }

    #[test]
    fn bounded_output_waits_for_acknowledgement_and_unblocks_on_close() {
        let events = TerminalEvents::silent();
        assert!(events.send_bounded_output(vec![0; 5], 4).is_err());
        events.send_bounded_output(vec![0; 4], 4).unwrap();

        let output = events.clone();
        let (done, result) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            done.send(output.send_bounded_output(vec![1], 4)).unwrap();
        });
        assert!(result.recv_timeout(Duration::from_millis(20)).is_err());
        events.acknowledge("main", 1).unwrap();
        result
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap();
        worker.join().unwrap();

        let output = events.clone();
        let worker = std::thread::spawn(move || output.send_bounded_output(vec![1], 4));
        events.close().unwrap();
        assert!(worker.join().unwrap().is_err());
    }

    #[test]
    fn transfer_waits_for_old_ack_then_delivers_new_output_only_to_target() {
        let (old_send, old_receive) = mpsc::channel();
        let events = TerminalEvents::testing(Channel::new(move |value| {
            old_send.send(value).unwrap();
            Ok(())
        }));
        events
            .send(TerminalEvent::Output {
                data: b"before".to_vec(),
            })
            .unwrap();
        old_receive.recv().unwrap();
        let moving = events.clone();
        let (ready, prepared) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            moving.pause("main", "transfer").unwrap();
            ready.send(()).unwrap();
        });
        assert!(prepared.recv_timeout(Duration::from_millis(20)).is_err());
        events.acknowledge("main", 6).unwrap();
        prepared.recv_timeout(Duration::from_secs(1)).unwrap();
        worker.join().unwrap();
        let tauri::ipc::InvokeResponseBody::Json(barrier) = old_receive.recv().unwrap() else {
            panic!("Expected JSON barrier");
        };
        let barrier: serde_json::Value = serde_json::from_str(&barrier).unwrap();
        assert_eq!(barrier["type"], "transferPaused");
        assert_eq!(barrier["transferId"], "transfer");
        let output = events.clone();
        let blocked = std::thread::spawn(move || {
            output.send(TerminalEvent::Output {
                data: b"after".to_vec(),
            })
        });
        let (target_send, target_receive) = mpsc::channel();
        events
            .commit(
                "transfer",
                WindowOwner::new("session-one".into()),
                Channel::new(move |value| {
                    target_send.send(value).unwrap();
                    Ok(())
                }),
                || Ok(()),
            )
            .unwrap();
        blocked.join().unwrap().unwrap();
        assert!(old_receive.try_recv().is_err());
        assert!(target_receive.recv_timeout(Duration::from_secs(1)).is_ok());
        assert!(events.authorize("main", true).is_err());
        events.acknowledge("session-one", 5).unwrap();
    }

    #[test]
    fn failed_commit_and_cancellation_keep_the_original_channel() {
        let (send, receive) = mpsc::channel();
        let events = TerminalEvents::testing(Channel::new(move |value| {
            send.send(value).unwrap();
            Ok(())
        }));
        events.pause("main", "transfer").unwrap();
        receive.recv().unwrap();
        assert!(events
            .commit(
                "transfer",
                WindowOwner::new("session-one".into()),
                Channel::new(|_| Ok(())),
                || Err("notification failed".into())
            )
            .is_err());
        events.cancel("transfer").unwrap();
        events
            .send(TerminalEvent::Output { data: vec![1] })
            .unwrap();
        receive.recv_timeout(Duration::from_secs(1)).unwrap();
        events.authorize("main", false).unwrap();
        assert!(events.authorize("session-one", false).is_err());
    }

    #[test]
    fn authentication_and_closed_owners_reject_transfer_and_close_unblocks_paused_sender() {
        let events = TerminalEvents::silent();
        events
            .send(TerminalEvent::Auth {
                session_id: "id".into(),
                prompt_id: "prompt".into(),
                prompt: "OTP".into(),
                kind: crate::askpass::AuthKind::Secret,
                can_use_credential: false,
                error: None,
            })
            .unwrap();
        assert!(events.pause("main", "transfer").is_err());
        events.authentication_answered("prompt").unwrap();
        events.pause("main", "transfer").unwrap();
        let sending = events.clone();
        let blocked = std::thread::spawn(move || sending.send(TerminalEvent::Exit { code: 0 }));
        events.close().unwrap();
        assert!(blocked.join().unwrap().is_err());
    }
}
