//! macOS microphone privacy (TCC) status.
//!
//! Without access macOS delivers digital silence instead of an error, so a denied
//! status must stop a recording before it starts.

use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

use crate::RecorderError;

/// Microphone authorization of the process responsible for this one (e.g. the terminal app).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicAccess {
    Authorized,
    Denied,
    Restricted,
    /// Not asked yet: macOS prompts when capture starts.
    NotDetermined,
}

/// Reads the current microphone authorization status.
pub fn mic_access() -> MicAccess {
    // SAFETY: AVMediaTypeAudio is a framework constant; the class method has no preconditions.
    let status = unsafe {
        match AVMediaTypeAudio {
            Some(media) => AVCaptureDevice::authorizationStatusForMediaType(media),
            None => return MicAccess::NotDetermined,
        }
    };
    match status {
        AVAuthorizationStatus::Authorized => MicAccess::Authorized,
        AVAuthorizationStatus::Denied => MicAccess::Denied,
        AVAuthorizationStatus::Restricted => MicAccess::Restricted,
        _ => MicAccess::NotDetermined,
    }
}

/// Fails when macOS will not deliver microphone audio to this process.
pub fn check_mic_access(access: MicAccess) -> Result<(), RecorderError> {
    match access {
        MicAccess::Authorized | MicAccess::NotDetermined => Ok(()),
        MicAccess::Denied | MicAccess::Restricted => Err(RecorderError::MicAccessDenied),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorized_and_undetermined_may_record() {
        assert!(check_mic_access(MicAccess::Authorized).is_ok());
        assert!(check_mic_access(MicAccess::NotDetermined).is_ok());
    }

    #[test]
    fn denied_and_restricted_block_with_settings_hint() {
        for access in [MicAccess::Denied, MicAccess::Restricted] {
            let msg = check_mic_access(access).unwrap_err().to_string();
            assert!(msg.contains("Privacy & Security → Microphone"), "{msg}");
        }
    }
}
