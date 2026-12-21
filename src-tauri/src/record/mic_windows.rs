//! Microphone capture on Windows: WASAPI in shared mode, from the recording device
//! picked in Preferences or the default one. Windows converts the device's own format to 48 kHz stereo 16-bit PCM
//! (`AUTOCONVERTPCM`), which is what the Media Foundation AAC encoder takes, so no
//! resampling code ships with Kadro.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use windows::{
    core::HSTRING,
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            eCapture, eConsole, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
            MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            DEVICE_STATE_ACTIVE, WAVEFORMATEX, WAVE_FORMAT_PCM,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
            STGM_READ,
        },
    },
};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
pub const BITS: u16 = 16;
const BLOCK: usize = (CHANNELS * BITS / 8) as usize;
/// How often the capture buffer is read.
const POLL: Duration = Duration::from_millis(20);

/// Where the captured PCM goes. Called on the microphone thread about every 20 ms.
pub type Sink = Box<dyn FnMut(&[u8]) + Send>;

pub struct Mic {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

struct Device {
    client: IAudioClient,
    capture: IAudioCaptureClient,
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// The device `id`, or the default one when it is `None` or no longer connected.
fn device(enumerator: &IMMDeviceEnumerator, id: Option<&str>) -> windows::core::Result<IMMDevice> {
    unsafe {
        if let Some(id) = id {
            match enumerator.GetDevice(&HSTRING::from(id)) {
                Ok(device) if device.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE) => {
                    return Ok(device)
                }
                _ => log::warn!("microphone {id} not found, using the default one"),
            }
        }
        enumerator.GetDefaultAudioEndpoint(eCapture, eConsole)
    }
}

fn device_info(device: &IMMDevice) -> windows::core::Result<(String, String)> {
    unsafe {
        let raw = device.GetId()?;
        let id = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0 as *const _));
        let name = device
            .OpenPropertyStore(STGM_READ)?
            .GetValue(&PKEY_Device_FriendlyName)?
            .to_string();
        Ok((id, name))
    }
}

/// The connected recording devices: id and name.
pub fn list() -> Vec<(String, String)> {
    // On a thread of its own, so COM is set up the way this code expects.
    std::thread::spawn(|| unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let result = (|| -> windows::core::Result<Vec<(String, String)>> {
            let devices = enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let mut out = Vec::new();
            for i in 0..devices.GetCount()? {
                if let Ok(info) = devices.Item(i).and_then(|d| device_info(&d)) {
                    out.push(info);
                }
            }
            Ok(out)
        })();
        result.unwrap_or_else(|err| {
            log::warn!("could not list microphones: {err}");
            Vec::new()
        })
    })
    .join()
    .unwrap_or_default()
}

fn open(id: Option<&str>) -> windows::core::Result<Device> {
    unsafe {
        let device = device(&enumerator()?, id)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * BLOCK as u32,
            nBlockAlign: BLOCK as u16,
            wBitsPerSample: BITS,
            cbSize: 0,
        };
        // A 200 ms buffer, read every 20 ms.
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            2_000_000,
            0,
            &format,
            None,
        )?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        Ok(Device { client, capture })
    }
}

/// Reads every packet waiting in the capture buffer into `out`.
fn read(device: &Device, out: &mut Vec<u8>) -> windows::core::Result<()> {
    unsafe {
        while device.capture.GetNextPacketSize()? > 0 {
            let mut data = std::ptr::null_mut();
            let mut frames = 0u32;
            let mut flags = 0u32;
            device
                .capture
                .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            let len = frames as usize * BLOCK;
            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                out.resize(out.len() + len, 0);
            } else {
                out.extend_from_slice(std::slice::from_raw_parts(data, len));
            }
            device.capture.ReleaseBuffer(frames)?;
        }
    }
    Ok(())
}

impl Mic {
    /// Opens the microphone `id` (or the default one) and starts sending its sound to
    /// `sink`. Fails when there is no microphone or Windows' privacy settings block it.
    pub fn start(id: Option<String>, mut sink: Sink) -> Result<Mic, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let thread = std::thread::Builder::new()
            .name("kadro-mic".into())
            .spawn({
                let stop = stop.clone();
                move || {
                    unsafe {
                        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    }
                    let mut device = match open(id.as_deref()) {
                        Ok(device) => {
                            let _ = tx.send(Ok(()));
                            Some(device)
                        }
                        Err(err) => {
                            let _ = tx.send(Err(err.message()));
                            return;
                        }
                    };
                    let mut buf = Vec::with_capacity(SAMPLE_RATE as usize * BLOCK / 10);
                    // Sound sent so far, to fill in silence if the microphone goes away
                    // (unplugged): the encoder waits for sound and must keep getting it.
                    let started = Instant::now();
                    let mut sent = 0u64;
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(POLL);
                        buf.clear();
                        if let Some(d) = &device {
                            if let Err(err) = read(d, &mut buf) {
                                log::warn!("microphone stopped: {err}");
                                device = None;
                            }
                        }
                        if device.is_none() {
                            let due = (started.elapsed().as_secs_f64() * SAMPLE_RATE as f64) as u64;
                            let missing = due.saturating_sub(sent) as usize;
                            buf.resize(missing * BLOCK, 0);
                        }
                        if !buf.is_empty() {
                            sent += (buf.len() / BLOCK) as u64;
                            sink(&buf);
                        }
                    }
                    if let Some(d) = device {
                        unsafe {
                            let _ = d.client.Stop();
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Mic {
                stop,
                thread: Some(thread),
            }),
            Ok(Err(err)) => Err(err),
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err("o microfone não respondeu".into())
            }
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop();
    }
}
