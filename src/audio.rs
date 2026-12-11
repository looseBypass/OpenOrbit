// orbit_lib/src/audio.rs
//
// Reconstructed WASAPI helper.
//
// Evidence: type "orbit_lib::audio::Audio", the panic string
// "failed to spawn audio thread", the module panic site "src\\audio.rs".
//
// COM is apartment threaded, so every audio call runs on one dedicated thread
// that initialises COM once and then serves closures through a channel. This
// is the reason the binary contains a named "audio" thread and the failure
// message above.

use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;

    use windows::core::{Interface, Result as WinResult, GUID, PWSTR};
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
        ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::VARIANT;

    type Task = Box<dyn FnOnce() + Send>;

    static CHANNEL: OnceLock<Mutex<Sender<Task>>> = OnceLock::new();

    pub fn start() {
        let (tx, rx) = mpsc::channel::<Task>();
        let _ = CHANNEL.set(Mutex::new(tx));
        std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || {
                // SAFETY: COM is initialised once on this thread and released
                // when the thread ends.
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                while let Ok(task) = rx.recv() {
                    task();
                }
                unsafe { CoUninitialize() };
            })
            .expect("failed to spawn audio thread");
    }

    fn run<F: FnOnce() + Send + 'static>(f: F) {
        if let Some(tx) = CHANNEL.get() {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(Box::new(f));
            }
        }
    }

    fn enumerator() -> WinResult<IMMDeviceEnumerator> {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
    }

    /// Runs `f` with the default endpoint volume interface and returns its
    /// result. Returns None when there is no audio device.
    pub fn with_endpoint<T: Send + 'static, F: FnOnce(&IAudioEndpointVolume) -> T + Send + 'static>(
        f: F,
    ) -> Option<T> {
        let (tx, rx) = mpsc::channel();
        run(move || {
            let value = (|| -> WinResult<T> {
                let enumerator = enumerator()?;
                let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
                let volume: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None)? };
                Ok(f(&volume))
            })();
            let _ = tx.send(value.ok());
        });
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .ok()
            .flatten()
    }

    /// Runs `f` with the per-application volume interface of the session whose
    /// identifier matches `app_id`.
    pub fn with_session<T: Send + 'static, F: FnOnce(&ISimpleAudioVolume) -> T + Send + 'static>(
        app_id: &str,
        f: F,
    ) -> Option<T> {
        let wanted = app_id.to_lowercase();
        let (tx, rx) = mpsc::channel();
        run(move || {
            let value = (|| -> WinResult<T> {
                let enumerator = enumerator()?;
                let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
                let manager: IAudioSessionManager2 = unsafe { device.Activate(CLSCTX_ALL, None)? };
                let sessions = unsafe { manager.GetSessionEnumerator()? };
                let count = unsafe { sessions.GetCount()? };

                for index in 0..count {
                    let control: IAudioSessionControl2 = unsafe { sessions.GetSession(index)? };
                    let session_id = unsafe { control.GetSessionIdentifier() }
                        .map(|s| s.to_string().unwrap_or_default().to_lowercase())
                        .unwrap_or_default();
                    let process_name = unsafe { control.GetProcessId() }
                        .ok()
                        .and_then(|pid| process_image_name(pid))
                        .unwrap_or_default()
                        .to_lowercase();

                    if session_id.contains(&wanted) || process_name.contains(&wanted) {
                        let volume: ISimpleAudioVolume = control.cast()?;
                        return Ok(f(&volume));
                    }
                }
                Err(windows::core::Error::from(windows::Win32::Foundation::ERROR_NOT_FOUND))
            })();
            let _ = tx.send(value.ok());
        });
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .ok()
            .flatten()
    }

    fn process_image_name(pid: u32) -> Option<String> {
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buffer = [0u16; 260];
            let mut size = buffer.len() as u32;
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            )
            .ok()?;
            let _ = windows::Win32::Foundation::CloseHandle(handle);
            Some(String::from_utf16_lossy(&buffer[..size as usize]))
        }
    }

    /// Friendly name of the default render device.
    pub fn default_device_name() -> Option<String> {
        let (tx, rx) = mpsc::channel();
        run(move || {
            let name = (|| -> WinResult<String> {
                let enumerator = enumerator()?;
                let device = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole)? };
                let store = unsafe { device.OpenPropertyStore(DEVICE_STATE_ACTIVE)? };
                // PKEY_Device_FriendlyName
                let key = windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY {
                    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
                    pid: 14,
                };
                let value: VARIANT = unsafe { store.GetValue(&key)? };
                let psz = unsafe { &value.Anonymous.Anonymous.Anonymous.pwszVal };
                Ok(psz.to_string().unwrap_or_default())
            })();
            let _ = tx.send(name.ok());
        });
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .ok()
            .flatten()
    }

    // Keeps the imports used by the endpoint/session helpers referenced even on
    // configurations where the linker would otherwise drop them.
    #[allow(dead_code)]
    fn keep(_: *const c_void, _: &IAudioSessionControl2) {}
}

#[cfg(windows)]
pub use imp::{default_device_name, start, with_endpoint, with_session};

#[cfg(not(windows))]
pub fn start() {}

#[cfg(not(windows))]
pub fn default_device_name() -> Option<String> {
    None
}
