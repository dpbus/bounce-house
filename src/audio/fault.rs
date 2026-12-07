use std::fmt;
use std::sync::mpsc::{self, Receiver};

use cpal::StreamError;

/// Trouble a device reported from its own error callback.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceFault {
    pub device: String,
    pub kind: FaultKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FaultKind {
    Disconnected,
    Dropout,
    Other(String),
}

impl DeviceFault {
    fn from_stream_error(device: &str, err: &StreamError) -> Self {
        let kind = match err {
            StreamError::DeviceNotAvailable => FaultKind::Disconnected,
            StreamError::BufferUnderrun => FaultKind::Dropout,
            other => FaultKind::Other(other.to_string()),
        };
        DeviceFault {
            device: device.to_string(),
            kind,
        }
    }
}

impl fmt::Display for DeviceFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            FaultKind::Disconnected => write!(f, "{} disconnected", self.device),
            FaultKind::Dropout => write!(f, "{} dropped audio", self.device),
            FaultKind::Other(message) => write!(f, "{}: {}", self.device, message),
        }
    }
}

/// The faults one device has reported, waiting to be shown.
pub struct Faults(Receiver<DeviceFault>);

impl Faults {
    pub fn drain(&self) -> impl Iterator<Item = DeviceFault> + '_ {
        self.0.try_iter()
    }
}

/// The error callback to hand cpal for `device`, and where its faults
/// arrive.
pub(super) fn fault_channel(device: &str) -> (impl FnMut(StreamError) + Send + 'static, Faults) {
    let (tx, rx) = mpsc::channel();
    let device = device.to_string();
    let on_error = move |err: StreamError| {
        let _ = tx.send(DeviceFault::from_stream_error(&device, &err));
    };
    (on_error, Faults(rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_from_the_callback_arrive_as_faults() {
        let (mut on_error, faults) = fault_channel("Apollo");
        on_error(StreamError::DeviceNotAvailable);
        on_error(StreamError::BufferUnderrun);

        let messages: Vec<String> = faults.drain().map(|f| f.to_string()).collect();
        assert_eq!(messages, ["Apollo disconnected", "Apollo dropped audio"]);
        assert_eq!(faults.drain().count(), 0);
    }
}
