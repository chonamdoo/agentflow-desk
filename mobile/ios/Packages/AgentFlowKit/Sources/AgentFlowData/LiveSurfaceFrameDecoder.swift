import AgentFlowDomain
import Foundation

public enum LiveSurfaceDecodeError: String, Error, Sendable, Equatable {
    case shortHeader = "short_header"
    case badMagic = "bad_magic"
    case unsupportedVersion = "unsupported_version"
    case unknownCodec = "unknown_codec"
    case invalidRotation = "invalid_rotation"
    case invalidDimensions = "invalid_dimensions"
    case emptyPayload = "empty_payload"
    case payloadTooLarge = "payload_too_large"
}

public enum LiveSurfaceFrameDecoder {
    public static func decodeHeader(from data: Data) -> Result<LiveSurfaceFrameHeader, LiveSurfaceDecodeError> {
        guard data.count >= LiveSurfaceContract.frameHeaderLength else {
            return .failure(.shortHeader)
        }
        let bytes = [UInt8](data.prefix(LiveSurfaceContract.frameHeaderLength))
        guard bytes[0] == LiveSurfaceContract.frameMagic[0],
              bytes[1] == LiveSurfaceContract.frameMagic[1],
              bytes[2] == LiveSurfaceContract.frameMagic[2],
              bytes[3] == LiveSurfaceContract.frameMagic[3] else {
            return .failure(.badMagic)
        }
        let version = bytes[4]
        guard version == LiveSurfaceContract.frameVersion else {
            return .failure(.unsupportedVersion)
        }
        guard let codec = LiveSurfaceFrameCodec(rawValue: bytes[5]) else {
            return .failure(.unknownCodec)
        }
        let rotation = readUInt16BE(bytes, offset: 6)
        guard rotation == 0 || rotation == 90 || rotation == 180 || rotation == 270 else {
            return .failure(.invalidRotation)
        }
        let generation = readUInt64BE(bytes, offset: 8)
        let frameSeq = readUInt64BE(bytes, offset: 16)
        let timestampMs = readUInt64BE(bytes, offset: 24)
        let width = readUInt16BE(bytes, offset: 32)
        let height = readUInt16BE(bytes, offset: 34)
        guard width > 0 && height > 0 else {
            return .failure(.invalidDimensions)
        }
        return .success(
            LiveSurfaceFrameHeader(
                version: version,
                codec: codec,
                rotationDeg: rotation,
                generation: generation,
                frameSeq: frameSeq,
                timestampMs: timestampMs,
                width: width,
                height: height
            )
        )
    }

    public static func decodeFrame(from data: Data) -> Result<LiveSurfaceFrame, LiveSurfaceDecodeError> {
        let headerResult = decodeHeader(from: data)
        guard case .success(let header) = headerResult else {
            if case .failure(let error) = headerResult {
                return .failure(error)
            }
            return .failure(.shortHeader)
        }
        let payloadCount = data.count - LiveSurfaceContract.frameHeaderLength
        guard payloadCount > 0 else {
            return .failure(.emptyPayload)
        }
        guard payloadCount <= LiveSurfaceContract.maxFrameBytes else {
            return .failure(.payloadTooLarge)
        }
        let payload = data.subdata(in: LiveSurfaceContract.frameHeaderLength..<data.count)
        return .success(LiveSurfaceFrame(header: header, payload: payload))
    }

    private static func readUInt16BE(_ bytes: [UInt8], offset: Int) -> UInt16 {
        (UInt16(bytes[offset]) << 8) | UInt16(bytes[offset + 1])
    }

    private static func readUInt64BE(_ bytes: [UInt8], offset: Int) -> UInt64 {
        var value: UInt64 = 0
        for index in 0..<8 {
            value = (value << 8) | UInt64(bytes[offset + index])
        }
        return value
    }
}
