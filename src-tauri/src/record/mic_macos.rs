//! Microphone capture on macOS: an AVCaptureSession with the audio input picked in
//! Preferences, or the default one.
//! Its sample buffers go straight to an AVAssetWriter audio input, which encodes
//! them to AAC with the system's encoder.

use std::{sync::mpsc, time::Duration};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use objc2::{
    define_class, msg_send, rc::Retained, runtime::Bool, runtime::ProtocolObject, AllocAnyThread,
    DefinedClass,
};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureAudioDataOutput, AVCaptureAudioDataOutputSampleBufferDelegate,
    AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureOutput, AVCaptureSession,
    AVFileTypeMPEG4, AVMediaTypeAudio,
};
use objc2_core_media::{CMClock, CMSampleBuffer, CMSampleTimingInfo, CMTime};
use objc2_foundation::{NSDictionary, NSObject, NSObjectProtocol, NSString};

/// Takes each buffer of sound, on the microphone's queue.
pub type Sink = Box<dyn Fn(&CMSampleBuffer) + Send + Sync>;

pub struct DelegateVars {
    sink: Sink,
    /// Host time minus the capture session's clock, in seconds, when they differ.
    offset: f64,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "KadroMicOutput"]
    #[ivars = DelegateVars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl AVCaptureAudioDataOutputSampleBufferDelegate for Delegate {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        unsafe fn did_output(
            &self,
            _output: &AVCaptureOutput,
            sample: &CMSampleBuffer,
            _connection: &AVCaptureConnection,
        ) {
            let vars = self.ivars();
            if vars.offset == 0.0 {
                (vars.sink)(sample);
            } else if let Some(sample) = retimed(sample, vars.offset) {
                (vars.sink)(&sample);
            }
        }
    }
);

impl Delegate {
    fn new(vars: DelegateVars) -> Retained<Self> {
        let this = Self::alloc().set_ivars(vars);
        unsafe { msg_send![super(this), init] }
    }
}

/// A copy of `sample` moved `offset` seconds later, onto the screen capture's clock.
fn retimed(
    sample: &CMSampleBuffer,
    offset: f64,
) -> Option<objc2_core_foundation::CFRetained<CMSampleBuffer>> {
    unsafe {
        let mut timing = CMSampleTimingInfo {
            duration: sample.duration(),
            presentationTimeStamp: sample.presentation_time_stamp(),
            decodeTimeStamp: sample.decode_time_stamp(),
        };
        let shift = |t: CMTime| -> CMTime {
            if t.timescale <= 0 {
                return t;
            }
            CMTime {
                value: t.value + (offset * t.timescale as f64).round() as i64,
                ..t
            }
        };
        timing.presentationTimeStamp = shift(timing.presentationTimeStamp);
        timing.decodeTimeStamp = shift(timing.decodeTimeStamp);
        let mut out: *mut CMSampleBuffer = std::ptr::null_mut();
        let status = CMSampleBuffer::create_copy_with_new_timing(
            None,
            sample,
            1,
            &timing,
            std::ptr::NonNull::from(&mut out),
        );
        if status != 0 {
            return None;
        }
        std::ptr::NonNull::new(out).map(|p| objc2_core_foundation::CFRetained::from_raw(p))
    }
}

fn seconds(t: CMTime) -> f64 {
    if t.timescale <= 0 {
        0.0
    } else {
        t.value as f64 / t.timescale as f64
    }
}

/// Microphone access was refused, or a grant from an older build no longer matches.
pub fn denied() -> bool {
    let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
        return false;
    };
    matches!(
        unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) },
        AVAuthorizationStatus::Denied
    )
}

/// Asks for microphone access if macOS hasn't asked yet, and waits for the answer.
fn authorized() -> bool {
    let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
        return false;
    };
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio) } {
        AVAuthorizationStatus::Authorized => true,
        AVAuthorizationStatus::NotDetermined => {
            let (tx, rx) = mpsc::channel::<bool>();
            let block = RcBlock::new(move |granted: Bool| {
                let _ = tx.send(granted.as_bool());
            });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &block) };
            rx.recv_timeout(Duration::from_secs(120)).unwrap_or(false)
        }
        _ => false,
    }
}

/// The connected microphones: unique id and name.
pub fn list() -> Vec<(String, String)> {
    let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
        return Vec::new();
    };
    // The discovery session would need a different device type list per macOS
    // version to see every input; this lists them all.
    #[allow(deprecated)]
    let devices = unsafe { AVCaptureDevice::devicesWithMediaType(audio) };
    devices
        .iter()
        .map(|d| unsafe { (d.uniqueID().to_string(), d.localizedName().to_string()) })
        .collect()
}

pub struct Mic {
    session: Retained<AVCaptureSession>,
    output: Retained<AVCaptureAudioDataOutput>,
    _delegate: Retained<Delegate>,
    _queue: DispatchRetained<DispatchQueue>,
}

// The session is started and stopped from one thread at a time; AVFoundation calls
// the delegate on its own queue.
unsafe impl Send for Mic {}

impl Mic {
    /// Sets up the default microphone, without starting it. Fails when there is no
    /// microphone or Kadro may not use it (System Settings > Privacy > Microphone).
    pub fn open(id: Option<&str>, sink: Sink) -> Result<Mic, String> {
        if !authorized() {
            return Err("sem permissão para usar o microfone".into());
        }
        let missing = || "AVFoundation incompleto".to_string();
        unsafe {
            let audio = AVMediaTypeAudio.ok_or_else(missing)?;
            // The one picked in Preferences, or the default if it isn't connected.
            let picked = id.and_then(|id| {
                let device = AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(id));
                if device.is_none() {
                    log::warn!("microphone {id} not found, using the default one");
                }
                device
            });
            let device = picked
                .or_else(|| AVCaptureDevice::defaultDeviceWithMediaType(audio))
                .ok_or("nenhum microfone encontrado")?;
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
                .map_err(|e| e.localizedDescription().to_string())?;
            let session = AVCaptureSession::new();
            session.beginConfiguration();
            if !session.canAddInput(&input) {
                session.commitConfiguration();
                return Err("o microfone está em uso".into());
            }
            session.addInput(&input);
            let output = AVCaptureAudioDataOutput::new();
            if !session.canAddOutput(&output) {
                session.commitConfiguration();
                return Err("o microfone não pôde ser lido".into());
            }
            session.addOutput(&output);
            session.commitConfiguration();

            // ScreenCaptureKit stamps frames with the host clock; the session's own
            // clock is usually the same one, but not always.
            let host = CMClock::host_time_clock();
            let offset = match session.synchronizationClock() {
                Some(clock) => {
                    let diff = seconds(host.time()) - seconds(clock.time());
                    if diff.abs() < 0.002 {
                        0.0
                    } else {
                        diff
                    }
                }
                None => 0.0,
            };
            let delegate = Delegate::new(DelegateVars { sink, offset });
            let queue = DispatchQueue::new(
                "io.github.ivanfreitasmaeda.kadro.mic",
                DispatchQueueAttr::SERIAL,
            );
            output.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*delegate)),
                Some(&queue),
            );
            Ok(Mic {
                session,
                output,
                _delegate: delegate,
                _queue: queue,
            })
        }
    }

    /// AAC settings for an AVAssetWriter input that match the microphone.
    pub fn writer_settings(
        &self,
    ) -> Option<Retained<NSDictionary<NSString, objc2::runtime::AnyObject>>> {
        unsafe {
            self.output
                .recommendedAudioSettingsForAssetWriterWithOutputFileType(AVFileTypeMPEG4?)
        }
    }

    pub fn start(&self) {
        unsafe { self.session.startRunning() };
    }

    /// Stops the microphone; no buffer reaches the sink after this returns.
    pub fn stop(&self) {
        unsafe {
            self.session.stopRunning();
            self.output.setSampleBufferDelegate_queue(None, None);
        }
        // Let a buffer already on the queue finish.
        self._queue.exec_sync(|| {});
    }
}
