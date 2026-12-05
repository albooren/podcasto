import AVFoundation

/// Live-call audio frames: 48 kHz mono, 20 ms.
public enum OpusFrame {
    public static let sampleRate: Double = 48_000
    public static let samples = 960
    public static let bitRate = 48_000
}

enum CodecError: Error {
    case unavailable
}

private let pcmFormat = AVAudioFormat(
    commonFormat: .pcmFormatFloat32, sampleRate: OpusFrame.sampleRate, channels: 1, interleaved: false)!

private func opusFormat() -> AVAudioFormat? {
    var desc = AudioStreamBasicDescription(
        mSampleRate: OpusFrame.sampleRate, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0,
        mFramesPerPacket: UInt32(OpusFrame.samples), mBytesPerFrame: 0, mChannelsPerFrame: 1, mBitsPerChannel: 0,
        mReserved: 0)
    return AVAudioFormat(streamDescription: &desc)
}

/// Opus through macOS's own codec (AVAudioConverter); no third-party library.
public final class OpusEncoder {
    private let converter: AVAudioConverter
    private let format: AVAudioFormat

    public init() throws {
        guard let format = opusFormat(), let converter = AVAudioConverter(from: pcmFormat, to: format) else {
            throw CodecError.unavailable
        }
        converter.bitRate = OpusFrame.bitRate
        self.format = format
        self.converter = converter
    }

    /// One packet from exactly `OpusFrame.samples` samples; nil on any other size or failure.
    public func encode(_ samples: [Float]) -> Data? {
        guard samples.count == OpusFrame.samples,
              let buffer = AVAudioPCMBuffer(pcmFormat: pcmFormat, frameCapacity: AVAudioFrameCount(samples.count))
        else { return nil }
        buffer.frameLength = AVAudioFrameCount(samples.count)
        samples.withUnsafeBufferPointer { buffer.floatChannelData![0].update(from: $0.baseAddress!, count: samples.count) }
        let out = AVAudioCompressedBuffer(format: format, packetCapacity: 1, maximumPacketSize: 1500)
        var given = false
        var error: NSError?
        let status = converter.convert(to: out, error: &error) { _, inputStatus in
            if given {
                inputStatus.pointee = .noDataNow
                return nil
            }
            given = true
            inputStatus.pointee = .haveData
            return buffer
        }
        guard status != .error, out.byteLength > 0 else { return nil }
        return Data(bytes: out.data, count: Int(out.byteLength))
    }
}

public final class OpusDecoder {
    private let converter: AVAudioConverter
    private let format: AVAudioFormat

    public init() throws {
        guard let format = opusFormat(), let converter = AVAudioConverter(from: format, to: pcmFormat) else {
            throw CodecError.unavailable
        }
        self.format = format
        self.converter = converter
    }

    /// Always `OpusFrame.samples` samples. A lost packet (nil) or an undecodable one is
    /// silence, so every sender stays on the same 20 ms grid.
    public func decode(_ packet: Data?) -> [Float] {
        let silence = [Float](repeating: 0, count: OpusFrame.samples)
        guard let packet, !packet.isEmpty, packet.count <= 1500 else { return silence }
        let input = AVAudioCompressedBuffer(format: format, packetCapacity: 1, maximumPacketSize: packet.count)
        packet.withUnsafeBytes { input.data.copyMemory(from: $0.baseAddress!, byteCount: packet.count) }
        input.byteLength = UInt32(packet.count)
        input.packetCount = 1
        input.packetDescriptions?[0] = AudioStreamPacketDescription(
            mStartOffset: 0, mVariableFramesInPacket: 0, mDataByteSize: UInt32(packet.count))
        guard let out = AVAudioPCMBuffer(pcmFormat: pcmFormat, frameCapacity: AVAudioFrameCount(OpusFrame.samples))
        else { return silence }
        var given = false
        var error: NSError?
        let status = converter.convert(to: out, error: &error) { _, inputStatus in
            if given {
                inputStatus.pointee = .noDataNow
                return nil
            }
            given = true
            inputStatus.pointee = .haveData
            return input
        }
        guard status != .error, let data = out.floatChannelData else { return silence }
        let n = Int(out.frameLength)
        let decoded = Array(UnsafeBufferPointer(start: data[0], count: n))
        // The first packet is shorter (codec pre-skip); pad at the front to keep 20 ms.
        return n >= OpusFrame.samples
            ? Array(decoded.prefix(OpusFrame.samples))
            : [Float](repeating: 0, count: OpusFrame.samples - n) + decoded
    }
}
