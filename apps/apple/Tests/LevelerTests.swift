import Foundation
import Testing

// The Swift leveler against the reference's golden vectors (apps/shared/audio-leveling-vectors.json,
// plans/audio-leveling.md 6): every case within the file's tolerance, plus the channel rules.

private struct Vectors {
    let json: [String: Any]
    init() throws {
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../../shared/audio-leveling-vectors.json")
        json = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
    }
    var rate: Int { json["rate"] as? Int ?? 0 }
    var frames: Int { json["frames"] as? Int ?? 0 }
    var step: Int { json["step"] as? Int ?? 1 }
    var cases: [[String: Any]] { json["cases"] as? [[String: Any]] ?? [] }

    /// The programme the vectors describe, rounded to float32 as the reference does.
    func programme(_ channels: Int) -> [[Double]] {
        (0..<channels).map { c in
            let hz = 220.0 * Double(c + 1) + 7 * Double(c)
            return (0..<frames).map { n in
                let level = n < 3200 ? 0.03 : n < 4800 ? 0.9 : n < 5200 ? 2.2 : 0.04
                return Double(Float(level * (0.4 + 0.1 * Double(c)) * sin(2 * Double.pi * hz * Double(n) / Double(rate))))
            }
        }
    }
}

@Test func everyCaseReproducesTheReference() throws {
    let v = try Vectors()
    #expect(v.cases.count == 8)
    let tolerance = try #require(v.json["tolerance"] as? Double)
    for c in v.cases {
        let name = c["name"] as? String ?? "?"
        let inChannels = try #require(c["inChannels"] as? Int)
        let speakers = try #require(Speakers(rawValue: c["speakers"] as? String ?? ""))
        let leveling = try #require(Leveling(rawValue: c["leveling"] as? String ?? ""))
        let out = LevelerSpec.outputChannels(source: inChannels, speakers: speakers, outputMax: try #require(c["outputMax"] as? Int))
        let leveler = Leveler(sampleRate: v.rate, inChannels: inChannels, wanted: out, leveling: leveling)
        let input = v.programme(inChannels)
        var got = [[Double]](repeating: [Double](repeating: 0, count: v.frames), count: leveler.outChannels)
        var frame = [Double](repeating: 0, count: inChannels)
        var result = [Double](repeating: 0, count: leveler.outChannels)
        for n in 0..<v.frames {
            for ch in 0..<inChannels { frame[ch] = input[ch][n] }
            leveler.frame(frame, &result)
            for ch in 0..<leveler.outChannels { got[ch][n] = result[ch] }
        }
        let expected = try #require(c["out"] as? [[Double]])
        #expect(expected.count == got.count, "\(name): channels")
        for (ch, channel) in expected.enumerated() {
            for (j, want) in channel.enumerated() {
                #expect(abs(want - got[ch][j * v.step]) < tolerance, "\(name): channel \(ch) frame \(j * v.step)")
            }
        }
    }
}

@Test func whatLeavesFollowsTheOutputTheChoiceAndUnknownLayouts() {
    #expect(LevelerSpec.outputChannels(source: 6, speakers: .auto, outputMax: 2) == 2)
    #expect(LevelerSpec.outputChannels(source: 6, speakers: .auto, outputMax: 8) == 6)
    #expect(LevelerSpec.outputChannels(source: 6, speakers: .auto, outputMax: 0) == 6)
    #expect(LevelerSpec.outputChannels(source: 6, speakers: .mono, outputMax: 6) == 1)
    #expect(LevelerSpec.outputChannels(source: 6, speakers: .surround, outputMax: 2) == 6)
    #expect(LevelerSpec.outputChannels(source: 7, speakers: .stereo, outputMax: 2) == 7)
}
