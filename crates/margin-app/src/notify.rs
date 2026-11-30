//! System notifications (CI results), each OS its own way, with no D-Bus or
//! async runtime: macOS through NSUserNotificationCenter, Windows through a
//! WinRT toast, Linux through the desktop's `notify-send`. `on_click` runs
//! (on a thread of its own) when the notification is clicked, where the
//! system can tell. Failing to show one is silent: the status line has the
//! news too.

/// The app's identity for notifications (the macOS bundle id; on Windows the
/// AppUserModelID the installer registers).
#[cfg(any(target_os = "macos", windows))]
pub const APP_ID: &str = "io.github.wiggleji.margin";

pub fn send(title: String, body: String, on_click: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || imp::send(&title, &body, on_click));
}

#[cfg(target_os = "macos")]
mod imp {
    pub fn send(title: &str, body: &str, on_click: impl FnOnce()) {
        use mac_notification_sys::{Notification, NotificationResponse, set_application};
        // (the bundle's identity: Margin's icon and name on the notification)
        let _ = set_application(super::APP_ID);
        let resp = Notification::new().title(title).message(body).default_sound().wait_for_click(true).send();
        if matches!(resp, Ok(NotificationResponse::Click | NotificationResponse::ActionButton(_))) {
            on_click();
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::sync::Mutex;

    pub fn send(title: &str, body: &str, on_click: impl FnOnce() + Send + 'static) {
        use tauri_winrt_notification::Toast;
        // Margin's own name and icon when the installer registered its
        // AppUserModelID; otherwise (the zip) toasts come from PowerShell
        let app_id = if registered() { super::APP_ID } else { Toast::POWERSHELL_APP_ID };
        let once = Mutex::new(Some(on_click));
        let _ = Toast::new(app_id)
            .title(title)
            .text1(body)
            .on_activated(move |_| {
                if let Some(f) = once.lock().ok().and_then(|mut f| f.take()) {
                    f();
                }
                Ok(())
            })
            .show();
    }

    /// HKCU\Software\Classes\AppUserModelId\<APP_ID> exists (the installer writes it).
    fn registered() -> bool {
        use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegOpenKeyExW};
        let path: Vec<u16> = format!("Software\\Classes\\AppUserModelId\\{}", super::APP_ID).encode_utf16().chain([0]).collect();
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: a NUL-terminated path and a valid out pointer; the key is closed below
        let ok = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) } == 0;
        if ok {
            unsafe { RegCloseKey(key) };
        }
        ok
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use std::process::{Command, Stdio};

    pub fn send(title: &str, body: &str, on_click: impl FnOnce()) {
        // `--wait` with a default action prints "default" when the
        // notification is clicked (libnotify 0.7.10+); older ones don't know
        // the options, so try again without them
        let clicked = Command::new("notify-send")
            .args(["--app-name=Margin", "--icon=margin", "--action=default=Open", "--wait", title, body])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        match clicked {
            Ok(o) if o.status.success() => {
                if String::from_utf8_lossy(&o.stdout).trim() == "default" {
                    on_click();
                }
            }
            Ok(_) => {
                let _ = Command::new("notify-send").args(["--app-name=Margin", "--icon=margin", title, body]).stdin(Stdio::null()).stderr(Stdio::null()).status();
            }
            Err(_) => {} // no notify-send: the status line has it
        }
    }
}
