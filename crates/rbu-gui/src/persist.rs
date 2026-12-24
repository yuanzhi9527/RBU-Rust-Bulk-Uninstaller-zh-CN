use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::state::settings::{save_state, PersistedState};

pub enum PersistMessage {
    Save(PersistedState),
    /// Write this state now, after every earlier queued message, and report the
    /// result on the channel.
    Flush(PersistedState, Sender<Result<(), String>>),
    Shutdown,
}

pub struct PersistService {
    pub sender: Sender<PersistMessage>,
    pub errors: Receiver<String>,
}

impl PersistService {
    pub fn spawn(path: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel();
        let (error_sender, errors) = mpsc::channel();
        let writer_path = path.clone();
        thread::spawn(move || {
            while let Ok(message) = receiver.recv() {
                match message {
                    PersistMessage::Save(state) => {
                        if let Err(error) = save_state(&writer_path, &state) {
                            let _ = error_sender.send(error);
                        }
                    }
                    PersistMessage::Flush(state, done) => {
                        let _ = done.send(save_state(&writer_path, &state));
                    }
                    PersistMessage::Shutdown => break,
                }
            }
        });
        Self { sender, errors }
    }

    pub fn save(&self, state: PersistedState) {
        let _ = self.sender.send(PersistMessage::Save(state));
    }

    /// Synchronous, ordered write for the shutdown path: the writer thread runs
    /// it after every earlier queued save, so a stale pending write can never
    /// land on disk after this one and revert the newest state.
    pub fn save_now(&self, state: &PersistedState) -> Result<(), String> {
        let (done_tx, done_rx) = mpsc::channel();
        self.sender
            .send(PersistMessage::Flush(state.clone(), done_tx))
            .map_err(|_| "设置写入器未运行".to_string())?;
        done_rx
            .recv()
            .unwrap_or_else(|_| Err("设置写入器已停止".to_string()))
    }

    pub fn poll_error(&self) -> Option<String> {
        self.errors.try_recv().ok()
    }
}
