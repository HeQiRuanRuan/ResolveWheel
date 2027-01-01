//! The installer holds a manual-reset event only while updating this copy.
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    System::Threading::{OpenEventW, WaitForSingleObject, SYNCHRONIZATION_SYNCHRONIZE},
};

// Match installer/WheelInstaller.cs, including UTF-8 and ASCII-only case folding. Local\ keeps
// the event in this Windows session, the directory distinguishes installations.
fn event_name(directory: &str) -> String {
    let path = directory.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    let path = if let Some(unc) = path.strip_prefix(r"\\?\unc\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned()
    };
    format!(
        r"Local\ResolveWheel.Install.{:x}",
        Sha256::digest(path.as_bytes())
    )
}

pub struct InstallSignal {
    name: Vec<u16>,
    next_check: Instant,
}

impl InstallSignal {
    pub fn new() -> Self {
        Self::for_directory(&crate::model::home().to_string_lossy())
    }

    fn for_directory(directory: &str) -> Self {
        Self {
            name: crate::render::wide(&event_name(directory)),
            next_check: Instant::now(),
        }
    }

    pub fn requested(&mut self) -> bool {
        let now = Instant::now();
        if now < self.next_check {
            return false;
        }
        self.next_check = now + Duration::from_millis(250);
        // Never hold the event open across checks or block the input loop.
        unsafe {
            let event = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, self.name.as_ptr());
            if event.is_null() {
                return false;
            }
            let signaled = WaitForSingleObject(event, 0) == WAIT_OBJECT_0;
            CloseHandle(event);
            signaled
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

    #[test]
    fn installer_event_matches_path_rules() {
        assert_eq!(
            event_name(r"\\?\C:\Studio\媒体Ä\ResolveWheel\"),
            r"Local\ResolveWheel.Install.5395ae2478e31a7c57c570ec67ecdee5501946164626e4384c22906977208e20"
        );
        assert_eq!(
            event_name(r"\\?\UNC\Server\Share\ResolveWheel"),
            event_name(r"\\server\share\resolvewheel\")
        );
    }

    #[test]
    fn installer_signal_stays_local_to_one_copy_and_is_released() {
        let dir = format!(r"C:\WheelSignalTest\{}", std::process::id());
        let mut running = InstallSignal::for_directory(&dir);
        assert!(!running.requested());
        unsafe {
            let event = CreateEventW(std::ptr::null(), 1, 0, running.name.as_ptr());
            assert!(!event.is_null());
            assert!(!InstallSignal::for_directory(&dir).requested());
            assert_ne!(SetEvent(event), 0);
            running.next_check = Instant::now();
            assert!(running.requested());
            assert!(InstallSignal::for_directory(&dir).requested());
            assert!(!InstallSignal::for_directory(&format!(r"{dir}\other")).requested());
            CloseHandle(event);
        }
        assert!(!InstallSignal::for_directory(&dir).requested());
    }
}
