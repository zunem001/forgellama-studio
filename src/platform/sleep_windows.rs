use std::sync::{mpsc, Mutex};
use std::time::Duration;
use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};

static SLEEP_TX: Mutex<Option<mpsc::Sender<bool>>> = Mutex::new(None);

pub fn set_prevent_sleep(active: bool) {
    let mut guard = SLEEP_TX.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        if !active {
            return;
        }
        let (tx, rx) = mpsc::channel::<bool>();
        *guard = Some(tx);
        std::thread::spawn(move || {
            let mut on = false;
            loop {
                match rx.recv_timeout(Duration::from_secs(45)) {
                    Ok(next) => {
                        on = next;
                        unsafe {
                            SetThreadExecutionState(if on {
                                ES_CONTINUOUS | ES_SYSTEM_REQUIRED
                            } else {
                                ES_CONTINUOUS
                            });
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if on {
                            unsafe {
                                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
                            }
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        unsafe {
                            SetThreadExecutionState(ES_CONTINUOUS);
                        }
                        return;
                    }
                }
            }
        });
    }
    if let Some(ref tx) = *guard {
        let _ = tx.send(active);
    }
}
