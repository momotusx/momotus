import AVFoundation
import MediaToolbox
#if os(macOS)
import CoreAudio
#endif

/// The viewer's Sound choices on AVPlayer (plans/audio-leveling.md 1, Phase 3 tap experiment): an `MTAudioProcessingTap`
/// on the item's mix, which HLS accepts from OS 27. The tap gets what the system hands it, which on a stereo output is
/// the system's own downmix (measured), so it levels that and does not mix. Mono is a last step: (L + R) / 2 into both.
/// The player's volume is applied before the tap, so it is divided out here and put back after, or the detector would
/// follow the volume slider. Off with Auto speakers attaches nothing. While the subtitle timing listens, and only then,
/// the same tap copies the item's audio, stamped with its media time, into a `SpeechRing` (SpeechTap.swift), so one
/// `audioMix` holds both; it is never added on a passthrough or multichannel output, which a tap would turn into the
/// system's PCM mix.
enum LevelingTap {
    static let speakersKey = "mq.soundSpeakers"
    static let levelingKey = "mq.soundLeveling"

    /// The device's two choices, read when an item starts.
    static func choice(_ defaults: UserDefaults = .standard) -> (speakers: Speakers, leveling: Leveling) {
        (Speakers(rawValue: defaults.string(forKey: speakersKey) ?? "") ?? .auto,
         Leveling(rawValue: defaults.string(forKey: levelingKey) ?? "") ?? .off)
    }

    /// Where the tap runs: HLS from OS 27 (earlier systems ignore an audio mix on HLS, so no row is shown there).
    static var supported: Bool {
        if #available(iOS 27, macOS 27, tvOS 27, *) { return true }
        return false
    }

    /// An item's tap: the viewer's choices, and the subtitle timing's ring only while the core listens and the output
    /// plays plain stereo or mono (decision 15).
    static func state(_ choice: (speakers: Speakers, leveling: Leveling), listening: Bool, multichannel: Bool) -> State {
        let ring = listening && supported && !multichannel ? SpeechRing() : nil
        return State(speakers: choice.speakers, leveling: choice.leveling, speech: ring)
    }

    /// The output plays more than two channels, or passes the stream on undecoded (an AV receiver).
    static var multichannelOutput: Bool {
        #if os(macOS)
        outputChannels() > 2
        #else
        AVAudioSession.sharedInstance().maximumOutputNumberOfChannels > 2
        #endif
    }

    #if os(macOS)
    /// The default output device's channels; 2 when it cannot be read.
    private static func outputChannels() -> Int {
        var device = AudioObjectID(kAudioObjectUnknown)
        var size = UInt32(MemoryLayout<AudioObjectID>.size)
        var address = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDefaultOutputDevice, mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &device) == noErr
        else { return 2 }
        address.mSelector = kAudioDevicePropertyStreamConfiguration
        address.mScope = kAudioDevicePropertyScopeOutput
        guard AudioObjectGetPropertyDataSize(device, &address, 0, nil, &size) == noErr, size > 0 else { return 2 }
        let list = UnsafeMutableRawPointer.allocate(byteCount: Int(size), alignment: MemoryLayout<AudioBufferList>.alignment)
        defer { list.deallocate() }
        guard AudioObjectGetPropertyData(device, &address, 0, nil, &size, list) == noErr else { return 2 }
        let buffers = UnsafeMutableAudioBufferListPointer(list.assumingMemoryBound(to: AudioBufferList.self))
        return buffers.reduce(0) { $0 + Int($1.mNumberChannels) }
    }
    #endif

    /// The mix for an item, or nil when there is nothing to do or this system cannot.
    static func mix(_ state: State) -> AVAudioMix? {
        // Surround is the viewer's "leave the sound alone": no tap at all, the subtitle timing's included.
        guard supported, state.speakers != .surround, state.levels || state.speech != nil else { return nil }
        guard #available(iOS 27, macOS 27, tvOS 27, *) else { return nil }
        var callbacks = MTAudioProcessingTapCallbacks(
            version: kMTAudioProcessingTapCallbacksVersion_0,
            clientInfo: Unmanaged.passRetained(state).toOpaque(),
            init: { _, info, out in out.pointee = info },
            finalize: { tap in Unmanaged<State>.fromOpaque(MTAudioProcessingTapGetStorage(tap)).release() },
            prepare: { tap, _, format in
                let state = Unmanaged<State>.fromOpaque(MTAudioProcessingTapGetStorage(tap)).takeUnretainedValue()
                let float = format.pointee.mFormatFlags & kAudioFormatFlagIsFloat != 0 && format.pointee.mBitsPerChannel == 32
                state.prepare(rate: Int(format.pointee.mSampleRate), channels: Int(format.pointee.mChannelsPerFrame), float: float)
            },
            unprepare: { _ in },
            process: { tap, frames, _, list, framesOut, flagsOut in
                var range = CMTimeRange()
                guard MTAudioProcessingTapGetSourceAudio(tap, frames, list, flagsOut, &range, framesOut) == noErr else { return }
                let state = Unmanaged<State>.fromOpaque(MTAudioProcessingTapGetStorage(tap)).takeUnretainedValue()
                state.process(UnsafeMutableAudioBufferListPointer(list), frames: framesOut.pointee, at: range.start)
            })
        var tap: MTAudioProcessingTap?
        guard MTAudioProcessingTapCreate(kCFAllocatorDefault, &callbacks, kMTAudioProcessingTapCreationFlag_PostEffects, &tap)
            == noErr, let tap else {
            Unmanaged<State>.passUnretained(state).release()
            return nil
        }
        let parameters = AVMutableAudioMixInputParameters()
        parameters.audioTapProcessor = tap
        let mix = AVMutableAudioMix()
        mix.inputParameters = [parameters]
        return mix
    }

    /// One item's tap: the choices, the player's volume (written on the main actor, read on the audio thread: one aligned
    /// Float, so a stale read is a one-block lag and nothing worse), the leveler made when the format is known, and the
    /// subtitle timing's ring, if it listens to this item.
    final class State: @unchecked Sendable {
        let speakers: Speakers
        let leveling: Leveling
        let speech: SpeechRing?
        var volume: Float = 1
        private var leveler: Leveler?
        private var input: [Double] = []
        private var output: [Double] = []
        private var rate = 0.0
        private var float = false

        init(speakers: Speakers, leveling: Leveling, speech: SpeechRing? = nil) {
            self.speakers = speakers
            self.leveling = leveling
            self.speech = speech
        }

        /// The viewer's choices ask for leveling or a speaker change.
        var levels: Bool { speakers != .surround && (speakers != .auto || leveling != .off) }

        func prepare(rate: Int, channels: Int, float: Bool) {
            (self.rate, self.float) = (Double(rate), float)
            guard levels else { return }
            // The system's mix is already what the output plays: keep its channels, level them (no mixing here).
            leveler = Leveler(sampleRate: rate, inChannels: channels, wanted: channels, leveling: leveling)
            input = [Double](repeating: 0, count: channels)
            output = [Double](repeating: 0, count: channels)
        }

        /// In place. The limiter's 5 ms delay stays: the sound is that much later and no shorter, far inside lip sync.
        /// The subtitle timing copies the audio first, as the source gave it, with the player's volume divided out.
        func process(_ buffers: UnsafeMutableAudioBufferListPointer, frames: CMItemCount, at start: CMTime) {
            let volume = Double(max(self.volume, 0))
            if let speech, float, start.isNumeric {
                speech.write(buffers, frames: frames, gain: volume > 0.001 ? Float(1 / volume) : 1, stamp: start.seconds, rate: rate)
            }
            guard let leveler, buffers.count == input.count, frames > 0 else { return }
            guard volume > 0.001 else { return } // muted or silent: nothing to level, and nothing to divide by
            let pointers = buffers.map { $0.mData?.assumingMemoryBound(to: Float.self) }
            guard !pointers.contains(where: { $0 == nil }) else { return }
            let mono = speakers == .mono && pointers.count >= 2
            for n in 0..<frames {
                for c in 0..<input.count { input[c] = Double(pointers[c]![n]) / volume }
                leveler.frame(input, &output)
                if mono {
                    let mid = 0.5 * (output[0] + output[1])
                    output[0] = mid
                    output[1] = mid
                }
                for c in 0..<output.count { pointers[c]![n] = Float(output[c] * volume) }
            }
        }
    }
}
