//! Apple's voice-processing I/O unit (`kAudioUnitSubType_VoiceProcessingIO`), macOS only: the call's microphone with
//! the Mac's echo cancellation. The unit cancels what the output device plays, Nexus's voice included, before the
//! audio reaches the ears. It always uses the system's default input (`microphone.rs` decides when to use it).
//!
//! The unit asks for audio to play too: it gets silence. While it runs, macOS lowers ("ducks") other audio; the
//! ducking is set to its minimum, and only while someone speaks (macOS 14 and later; older systems keep the default).
//!
//! The audio comes as 32-bit float mono at the rate the unit agreed to (16 kHz is asked), on CoreAudio's thread.

use std::ffi::c_void;
use std::fmt;
use std::ptr::{self, NonNull};

use objc2_audio_toolbox::{
    AURenderCallbackStruct, AUVoiceIOOtherAudioDuckingConfiguration, AUVoiceIOOtherAudioDuckingLevel,
    AudioComponentDescription, AudioComponentFindNext, AudioComponentInstanceDispose, AudioComponentInstanceNew,
    AudioOutputUnitStart, AudioOutputUnitStop, AudioUnit, AudioUnitGetProperty, AudioUnitInitialize, AudioUnitRender,
    AudioUnitRenderActionFlags, AudioUnitSetProperty, AudioUnitUninitialize,
    kAUVoiceIOProperty_OtherAudioDuckingConfiguration, kAudioOutputUnitProperty_EnableIO,
    kAudioOutputUnitProperty_SetInputCallback, kAudioUnitManufacturer_Apple, kAudioUnitProperty_SetRenderCallback,
    kAudioUnitProperty_StreamFormat, kAudioUnitScope_Global, kAudioUnitScope_Input, kAudioUnitScope_Output,
    kAudioUnitSubType_VoiceProcessingIO, kAudioUnitType_Output,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp, kAudioFormatFlagIsFloat,
    kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
};

/// The unit's microphone element, and its speaker element.
const MICROPHONE: u32 = 1;
const SPEAKER: u32 = 0;

/// Where the microphone's float samples go, on CoreAudio's thread.
pub type Sink = Box<dyn FnMut(&[f32]) + Send>;

/// A step that failed, with CoreAudio's status, for the log.
#[derive(Debug)]
pub struct Failure {
    step: &'static str,
    status: i32,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: OSStatus {}", self.step, self.status)
    }
}

fn check(step: &'static str, status: i32) -> Result<(), Failure> {
    if status == 0 {
        Ok(())
    } else {
        Err(Failure { step, status })
    }
}

/// Mono 32-bit float, packed, at `rate`: what the unit hands over and is handed.
pub fn client_format(rate: f64) -> AudioStreamBasicDescription {
    let bytes = size_of::<f32>() as u32;
    AudioStreamBasicDescription {
        mSampleRate: rate,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
        mBytesPerPacket: bytes,
        mFramesPerPacket: 1,
        mBytesPerFrame: bytes,
        mChannelsPerFrame: 1,
        mBitsPerChannel: bytes * 8,
        mReserved: 0,
    }
}

/// What CoreAudio's thread reads: the unit to render from, a buffer, and the sink (set before the unit starts).
struct State {
    unit: AudioUnit,
    buffer: Vec<f32>,
    sink: Option<Sink>,
}

/// A running voice-processing unit. Dropping it stops the microphone.
pub struct VoiceUnit {
    unit: AudioUnit,
    state: *mut State,
    initialized: bool,
    started: bool,
}

impl VoiceUnit {
    /// Open the unit at `rate` and start it; `sink` makes the samples' sink for the rate the unit agreed to.
    pub fn open(rate: u32, sink: impl FnOnce(u32) -> Sink) -> Result<VoiceUnit, Failure> {
        let description = AudioComponentDescription {
            componentType: kAudioUnitType_Output,
            componentSubType: kAudioUnitSubType_VoiceProcessingIO,
            componentManufacturer: kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        // SAFETY: the description lives through the call.
        let component = unsafe { AudioComponentFindNext(ptr::null_mut(), NonNull::from(&description)) };
        if component.is_null() {
            return Err(Failure {
                step: "find",
                status: 0,
            });
        }
        let mut unit: AudioUnit = ptr::null_mut();
        // SAFETY: `component` was found above; `unit` receives the new instance.
        check("new", unsafe {
            AudioComponentInstanceNew(component, NonNull::from(&mut unit))
        })?;
        let state = Box::into_raw(Box::new(State {
            unit,
            buffer: vec![0.; 4_096],
            sink: None,
        }));
        // From here, dropping `voice` disposes of the unit and frees the state.
        let mut voice = VoiceUnit {
            unit,
            state,
            initialized: false,
            started: false,
        };
        let on: u32 = 1;
        voice.set(
            "microphone",
            kAudioOutputUnitProperty_EnableIO,
            kAudioUnitScope_Input,
            MICROPHONE,
            &on,
        )?;
        voice.set(
            "speaker",
            kAudioOutputUnitProperty_EnableIO,
            kAudioUnitScope_Output,
            SPEAKER,
            &on,
        )?;
        let format = client_format(rate as f64);
        voice.set(
            "format",
            kAudioUnitProperty_StreamFormat,
            kAudioUnitScope_Output,
            MICROPHONE,
            &format,
        )?;
        voice.set(
            "speaker format",
            kAudioUnitProperty_StreamFormat,
            kAudioUnitScope_Input,
            SPEAKER,
            &format,
        )?;
        let heard = AURenderCallbackStruct {
            inputProc: Some(heard),
            inputProcRefCon: state.cast(),
        };
        voice.set(
            "input callback",
            kAudioOutputUnitProperty_SetInputCallback,
            kAudioUnitScope_Global,
            0,
            &heard,
        )?;
        let silent = AURenderCallbackStruct {
            inputProc: Some(silence),
            inputProcRefCon: state.cast(),
        };
        voice.set(
            "render callback",
            kAudioUnitProperty_SetRenderCallback,
            kAudioUnitScope_Input,
            SPEAKER,
            &silent,
        )?;
        // SAFETY: the unit is configured and not yet initialized.
        check("initialize", unsafe { AudioUnitInitialize(unit) })?;
        voice.initialized = true;
        let ducking = AUVoiceIOOtherAudioDuckingConfiguration {
            mEnableAdvancedDucking: 1,
            mDuckingLevel: AUVoiceIOOtherAudioDuckingLevel::Min,
        };
        let ducked = kAUVoiceIOProperty_OtherAudioDuckingConfiguration;
        if let Err(failure) = voice.set("ducking", ducked, kAudioUnitScope_Global, 0, &ducking) {
            log::info!("voice processing keeps the system's ducking ({failure})");
        }
        let agreed = voice.format()?.mSampleRate.round() as u32;
        // SAFETY: the unit has not started, so CoreAudio's thread does not read the state yet.
        unsafe { (*state).sink = Some(sink(agreed.max(1))) };
        // SAFETY: the unit is initialized.
        check("start", unsafe { AudioOutputUnitStart(unit) })?;
        voice.started = true;
        Ok(voice)
    }

    fn set<T>(&self, step: &'static str, id: u32, scope: u32, element: u32, value: &T) -> Result<(), Failure> {
        let size = size_of::<T>() as u32;
        // SAFETY: `value` is a `T` of `size` bytes, the type the property takes.
        let status = unsafe { AudioUnitSetProperty(self.unit, id, scope, element, (value as *const T).cast(), size) };
        check(step, status)
    }

    /// The microphone's format as the unit hands it over.
    fn format(&self) -> Result<AudioStreamBasicDescription, Failure> {
        let mut format = client_format(0.);
        let mut size = size_of::<AudioStreamBasicDescription>() as u32;
        // SAFETY: `format` has room for the description `size` names.
        let status = unsafe {
            AudioUnitGetProperty(
                self.unit,
                kAudioUnitProperty_StreamFormat,
                kAudioUnitScope_Output,
                MICROPHONE,
                NonNull::from(&mut format).cast(),
                NonNull::from(&mut size),
            )
        };
        check("read format", status)?;
        Ok(format)
    }
}

impl Drop for VoiceUnit {
    fn drop(&mut self) {
        // SAFETY: the unit is ours; once it is stopped and disposed of, CoreAudio no longer calls back into the state.
        unsafe {
            if self.started {
                AudioOutputUnitStop(self.unit);
            }
            if self.initialized {
                AudioUnitUninitialize(self.unit);
            }
            AudioComponentInstanceDispose(self.unit);
            drop(Box::from_raw(self.state));
        }
    }
}

/// The microphone has `frames` new frames: render them from the unit, then hand them to the sink.
unsafe extern "C-unwind" fn heard(
    state: NonNull<c_void>,
    flags: NonNull<AudioUnitRenderActionFlags>,
    time: NonNull<AudioTimeStamp>,
    _bus: u32,
    frames: u32,
    _data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: the reference is the `State` the unit was set up with; only this thread touches it while it runs.
    let state = unsafe { &mut *state.cast::<State>().as_ptr() };
    let count = frames as usize;
    if state.buffer.len() < count {
        state.buffer.resize(count, 0.);
    }
    let mut list = AudioBufferList {
        mNumberBuffers: 1,
        mBuffers: [AudioBuffer {
            mNumberChannels: 1,
            mDataByteSize: (count * size_of::<f32>()) as u32,
            mData: state.buffer.as_mut_ptr().cast(),
        }],
    };
    // SAFETY: the list points at a buffer with room for `frames` mono floats, the format the unit hands over.
    let status = unsafe {
        AudioUnitRender(
            state.unit,
            flags.as_ptr(),
            time,
            MICROPHONE,
            frames,
            NonNull::from(&mut list),
        )
    };
    if status != 0 {
        return status;
    }
    if let Some(sink) = state.sink.as_mut() {
        sink(&state.buffer[..count]);
    }
    0
}

/// The unit asks what to play: nothing.
unsafe extern "C-unwind" fn silence(
    _state: NonNull<c_void>,
    flags: NonNull<AudioUnitRenderActionFlags>,
    _time: NonNull<AudioTimeStamp>,
    _bus: u32,
    _frames: u32,
    data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: CoreAudio hands a list of `mNumberBuffers` buffers, each `mDataByteSize` bytes long.
    unsafe {
        if !data.is_null() {
            let first = ptr::addr_of_mut!((*data).mBuffers).cast::<AudioBuffer>();
            for buffer in std::slice::from_raw_parts_mut(first, (*data).mNumberBuffers as usize) {
                if !buffer.mData.is_null() {
                    ptr::write_bytes(buffer.mData.cast::<u8>(), 0, buffer.mDataByteSize as usize);
                }
            }
        }
        (*flags.as_ptr()).insert(AudioUnitRenderActionFlags::UnitRenderAction_OutputIsSilence);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_client_format_is_packed_float_mono() {
        let format = client_format(16_000.);
        assert_eq!(format.mSampleRate, 16_000.);
        assert_eq!((format.mChannelsPerFrame, format.mBitsPerChannel), (1, 32));
        assert_eq!(
            (format.mBytesPerFrame, format.mBytesPerPacket, format.mFramesPerPacket),
            (4, 4, 1)
        );
        assert_ne!(format.mFormatFlags & kAudioFormatFlagIsFloat, 0);
    }
}
