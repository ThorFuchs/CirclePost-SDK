// What one run is, how a part is signed, and the log. No UIKit, no networking.
import Foundation
#if canImport(CryptoKit)
import CryptoKit
#else
import Crypto
#endif
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

enum Candidate: String, Codable, CaseIterable {
    case handover = "A: signed at handover, 24 h"
    case callback = "B: signed in the callback, 300 s"

    var lifetime: Int { self == .handover ? 86400 : 300 }
}

struct Run: Codable {
    var run = randomID()
    var fileID = randomID()
    var memberID = randomID()
    var keyID = randomID()
    /// A throwaway key of this run. It protects nothing, so it lies in a file.
    var privateKey = Curve25519.Signing.PrivateKey().rawRepresentation
    var origin: String
    var label: String
    var candidate: Candidate
    var parts: Int
    var partBytes: Int
    var kbit: Int
    var breakPart: Int
    var delay: Int
    var discretionary: Bool
    var wifiOnly: Bool

    func url(part: Int) -> URL {
        URL(string: "\(origin)/v1/circles/\(run)/files/\(fileID)/parts/\(part)")!
    }

    /// The body of POST /runs.
    func registration(device: String, os: String, now: Date) throws -> Data {
        let key = try Curve25519.Signing.PrivateKey(rawRepresentation: privateKey)
        return try JSONSerialization.data(withJSONObject: [
            "run": run, "fileID": fileID, "memberID": memberID, "keyID": keyID,
            "publicKey": key.publicKey.rawRepresentation.base64url, "origin": origin, "label": label,
            "mode": candidate.rawValue + (discretionary ? ", discretionary" : "") + (wifiOnly ? ", Wi-Fi only" : ""),
            "parts": parts, "partBytes": partBytes, "kbit": kbit, "breakPart": breakPart,
            "device": device, "os": os, "deviceTime": now.timeIntervalSince1970,
        ] as [String: Any])
    }

    func request(part: Int, content: Data, at place: String, now: Date) throws -> URLRequest {
        var request = URLRequest(url: url(part: part))
        request.httpMethod = "PUT"
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        request.setValue("sha-256=:\(Data(SHA256.hash(data: content)).base64EncodedString()):", forHTTPHeaderField: "Content-Digest")
        request.setValue(memberID, forHTTPHeaderField: "CirclePost-Member-ID")
        request.setValue("no-store, no-cache", forHTTPHeaderField: "Cache-Control")
        return try sign(request, at: place, now: now)
    }

    /// Signs as CP-AP-001 says, with a fresh nonce. The digest is already in the request.
    func sign(_ original: URLRequest, at place: String, now: Date) throws -> URLRequest {
        var request = original
        let created = Int(now.timeIntervalSince1970)
        guard let url = request.url?.absoluteString, let digest = request.value(forHTTPHeaderField: "Content-Digest") else {
            throw URLError(.badURL)
        }
        let parameters = "(\"@method\" \"@target-uri\" \"circlepost-member-id\" \"content-digest\";sf \"content-type\")"
            + ";created=\(created);expires=\(created + candidate.lifetime);keyid=\"\(keyID)\";nonce=\"\(randomID())\";tag=\"circlepost-v1\""
        let base = """
        "@method": PUT
        "@target-uri": \(url)
        "circlepost-member-id": \(memberID)
        "content-digest";sf: \(digest)
        "content-type": application/octet-stream
        "@signature-params": \(parameters)
        """
        let signature = try Curve25519.Signing.PrivateKey(rawRepresentation: privateKey).signature(for: Data(base.utf8))
        request.setValue("sig=\(parameters)", forHTTPHeaderField: "Signature-Input")
        request.setValue("sig=:\(signature.base64EncodedString()):", forHTTPHeaderField: "Signature")
        request.setValue(place, forHTTPHeaderField: "X-Experiment-Signed")
        return request
    }
}

func randomID() -> String { Data((0..<16).map { _ in UInt8.random(in: .min ... .max) }).base64url }

extension Data {
    var base64url: String {
        base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }
}

struct Event: Codable {
    var at: Double
    var name: String
    var detail: String
}

/// The run, its parts and its log, in files that stay readable while the device is locked.
final class Folder {
    let root: URL
    private let lock = NSLock()

    init(root: URL) throws {
        self.root = root
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    private var runFile: URL { root.appendingPathComponent("run.json") }
    private var logFile: URL { root.appendingPathComponent("events.jsonl") }
    func partFile(_ part: Int) -> URL { root.appendingPathComponent("part-\(part)") }

    func write(_ data: Data, to file: URL) throws {
        #if os(iOS)
        try data.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        #else
        try data.write(to: file, options: .atomic)
        #endif
    }

    func begin(_ run: Run) throws {
        for file in try FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil) {
            try FileManager.default.removeItem(at: file)
        }
        try write(JSONEncoder().encode(run), to: runFile)
        try write(Data(), to: logFile)
    }

    var run: Run? { (try? Data(contentsOf: runFile)).flatMap { try? JSONDecoder().decode(Run.self, from: $0) } }

    func log(_ name: String, _ detail: String = "") {
        lock.lock()
        defer { lock.unlock() }
        guard let line = try? JSONEncoder().encode(Event(at: Date().timeIntervalSince1970, name: name, detail: detail)),
              let handle = try? FileHandle(forWritingTo: logFile) else { return }
        defer { try? handle.close() }
        _ = try? handle.seekToEnd()
        try? handle.write(contentsOf: line + Data("\n".utf8))
    }

    var events: [Event] {
        lock.lock()
        defer { lock.unlock() }
        guard let data = try? Data(contentsOf: logFile) else { return [] }
        return data.split(separator: UInt8(ascii: "\n")).compactMap { try? JSONDecoder().decode(Event.self, from: $0) }
    }
}
