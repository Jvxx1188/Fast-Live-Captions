//! Listens to what a playback device is playing (WASAPI loopback), as 16 kHz mono.
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use windows::core::{Result, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

use crate::ui::Shared;

unsafe fn take(p: PWSTR) -> String {
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as _));
    s
}

fn enumerator() -> Result<IMMDeviceEnumerator> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }
}

/// (id, name) of every active playback device.
pub fn devices() -> Vec<(String, String)> {
    let go = || -> Result<Vec<(String, String)>> {
        unsafe {
            let c = enumerator()?.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            let mut v = vec![];
            for i in 0..c.GetCount()? {
                let d = c.Item(i)?;
                let id = take(d.GetId()?);
                let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
                v.push((id, name));
            }
            Ok(v)
        }
    };
    go().unwrap_or_default()
}

pub fn run(sh: &'static Shared, tx: Sender<Vec<f32>>) {
    loop {
        // Fails when a device disappears or changes format; just open it again.
        let _ = capture(sh, &tx);
        unsafe { let _ = SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS); }
        std::thread::sleep(Duration::from_millis(700));
    }
}

fn capture(sh: &'static Shared, tx: &Sender<Vec<f32>>) -> Result<()> {
    unsafe {
        let en = enumerator()?;
        let wanted = sh.cfg.lock().unwrap().device.clone();
        let default_id = |en: &IMMDeviceEnumerator| -> Result<String> { Ok(take(en.GetDefaultAudioEndpoint(eRender, eConsole)?.GetId()?)) };
        // A chosen device that is unplugged falls back to the Windows default.
        let mut dev = None;
        if !wanted.is_empty() {
            let w: Vec<u16> = wanted.encode_utf16().chain([0]).collect();
            dev = en.GetDevice(PCWSTR(w.as_ptr())).ok().filter(|d| d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE));
        }
        let follow = dev.is_none();
        let dev = match dev { Some(d) => d, None => en.GetDefaultAudioEndpoint(eRender, eConsole)? };
        let id = take(dev.GetId()?);

        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 1, nSamplesPerSec: 16000, nAvgBytesPerSec: 64000, nBlockAlign: 4, wBitsPerSample: 32, cbSize: 0 };
        client.Initialize(AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            5_000_000, 0, &f, None)?;
        let cap: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        let mut task = 0u32;
        let _ = AvSetMmThreadCharacteristicsW(windows::core::w!("Audio"), &mut task);

        let mut last_sound = Instant::now();
        let mut last_check = Instant::now();
        let mut was_paused = false;
        let mut behind: Option<Instant> = None;
        let mut normal = false;
        loop {
            let quick = sh.cfg.lock().unwrap().speed > 1;
            std::thread::sleep(Duration::from_millis(if quick { 40 } else { 100 }));
            let mut out: Vec<f32> = vec![];
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut fl) = (std::ptr::null_mut(), 0u32, 0u32);
                cap.GetBuffer(&mut p, &mut n, &mut fl, None, None)?;
                if fl & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null() {
                    out.resize(out.len() + n as usize, 0.0);
                } else {
                    out.extend_from_slice(std::slice::from_raw_parts(p as *const f32, n as usize));
                }
                cap.ReleaseBuffer(n)?;
            }
            if out.is_empty() {
                // Nothing is playing: Windows sends no packets. A little silence lets the last phrase end.
                if last_sound.elapsed() < Duration::from_secs(4) { out.resize(if quick { 640 } else { 1600 }, 0.0) }
            } else {
                last_sound = Instant::now();
            }
            let paused = sh.paused();
            // Pausing closes the phrase that was open.
            if paused && !was_paused { sh.backlog.fetch_add(20000, Relaxed); let _ = tx.send(vec![0.0; 20000]); }
            was_paused = paused;
            if !out.is_empty() && !paused {
                sh.backlog.fetch_add(out.len() as isize, Relaxed);
                if tx.send(out).is_err() { return Ok(()) }
            }
            // Economy and Balanced run at low priority; if a game takes the whole CPU and captions fall behind, they ask
            // for a fair share until they catch up. Fast and Real time always have it.
            if sh.backlog.load(Relaxed) > 24000 { behind = Some(Instant::now()) }
            let want = quick || behind.is_some_and(|t| t.elapsed() < Duration::from_secs(20));
            if want != normal {
                let _ = SetPriorityClass(GetCurrentProcess(), if want { NORMAL_PRIORITY_CLASS } else { BELOW_NORMAL_PRIORITY_CLASS });
                normal = want;
            }
            if last_check.elapsed() > Duration::from_secs(2) {
                last_check = Instant::now();
                if sh.cfg.lock().unwrap().device != wanted || (follow && default_id(&en)? != id) { return Ok(()) }
            }
        }
    }
}
