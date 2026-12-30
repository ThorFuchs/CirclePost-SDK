// The background session. The system owns the transfers; this only hands them over and listens.
import Foundation
import UIKit

final class Uploader: NSObject, URLSessionDataDelegate {
    static let shared = Uploader()
    static let identifier = "org.circle.experiment.lateupload.background"

    let folder: Folder
    var finishEvents: (() -> Void)?
    private var session: URLSession?

    override init() {
        let support = URL.applicationSupportDirectory.appendingPathComponent("run", isDirectory: true)
        folder = try! Folder(root: support)
        super.init()
    }

    /// Call at every launch: with the same identifier the system connects its running transfers again.
    func connect() {
        guard session == nil, let run = folder.run else { return }
        let configuration = URLSessionConfiguration.background(withIdentifier: Self.identifier)
        configuration.sessionSendsLaunchEvents = true
        configuration.isDiscretionary = run.discretionary
        configuration.allowsCellularAccess = !run.wifiOnly
        configuration.urlCache = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        configuration.httpCookieStorage = nil
        session = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
    }

    func start(_ run: Run) async throws {
        // An old session has the settings and the transfers of the last run.
        if let old = session {
            session = nil
            old.invalidateAndCancel()
            try await Task.sleep(for: .seconds(1))
        }
        try await call("/runs", origin: run.origin, body: run.registration(
            device: UIDevice.current.model, os: "iOS \(UIDevice.current.systemVersion)", now: Date()))
        try folder.begin(run)
        connect()
        guard let session else { throw URLError(.unknown) }
        folder.log("handover", run.candidate.rawValue)
        for part in 0..<run.parts {
            var content = Data(count: run.partBytes)
            content.withUnsafeMutableBytes { arc4random_buf($0.baseAddress!, $0.count) }
            try folder.write(content, to: folder.partFile(part))
            let request = try run.request(part: part, content: content, at: "handover", now: Date())
            let task = session.uploadTask(with: request, fromFile: folder.partFile(part))
            task.taskDescription = String(part)
            task.countOfBytesClientExpectsToSend = Int64(run.partBytes + 1000)
            task.countOfBytesClientExpectsToReceive = 500
            // Only a task with a start time gets the callback willBeginDelayedRequest.
            if run.candidate == .callback { task.earliestBeginDate = Date().addingTimeInterval(TimeInterval(max(1, run.delay))) }
            task.resume()
            folder.log("given", "part \(part)")
        }
    }

    func cancel() async {
        for task in await session?.allTasks ?? [] { task.cancel() }
    }

    /// Hands over the parts that the server does not have, with new signatures.
    func startMissing() async throws {
        guard let run = folder.run else { return }
        connect()
        guard let session else { return }
        let waiting = Set(await session.allTasks.compactMap(\.taskDescription))
        let data = try await call("/runs/\(run.run)", origin: run.origin, body: nil)
        let stored = Set((try JSONSerialization.jsonObject(with: data) as? [String: [Int]])?["storedParts"] ?? [])
        for part in 0..<run.parts where !stored.contains(part) && !waiting.contains(String(part)) {
            let content = try Data(contentsOf: folder.partFile(part))
            let request = try run.request(part: part, content: content, at: "again", now: Date())
            let task = session.uploadTask(with: request, fromFile: folder.partFile(part))
            task.taskDescription = String(part)
            if run.candidate == .callback { task.earliestBeginDate = Date().addingTimeInterval(TimeInterval(max(1, run.delay))) }
            task.resume()
            folder.log("again", "part \(part)")
        }
    }

    func sendEvents() async throws {
        guard let run = folder.run else { return }
        try await call("/runs/\(run.run)/events", origin: run.origin, body: JSONEncoder().encode(folder.events))
    }

    @discardableResult
    private func call(_ path: String, origin: String, body: Data?) async throws -> Data {
        guard let url = URL(string: origin + path) else { throw URLError(.badURL) }
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalAndRemoteCacheData, timeoutInterval: 15)
        request.httpMethod = body == nil ? "GET" : "POST"
        request.httpBody = body
        let (data, response) = try await URLSession.shared.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        return data
    }

    // MARK: What the system says

    func urlSession(_ session: URLSession, task: URLSessionTask, willBeginDelayedRequest request: URLRequest,
                    completionHandler: @escaping (URLSession.DelayedRequestDisposition, URLRequest?) -> Void) {
        folder.log("callback", "part \(task.taskDescription ?? "?")")
        do {
            guard let run = folder.run else { throw URLError(.unknown) }
            completionHandler(.useNewRequest, try run.sign(request, at: "callback", now: Date()))
        } catch {
            folder.log("callback failed", "\(error)")
            completionHandler(.continueLoading, nil)
        }
    }

    func urlSession(_ session: URLSession, taskIsWaitingForConnectivity task: URLSessionTask) {
        folder.log("waits for a connection", "part \(task.taskDescription ?? "?")")
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let status = (task.response as? HTTPURLResponse)?.statusCode
        folder.log(error == nil && status == 200 ? "done" : "failed",
                   "part \(task.taskDescription ?? "?"), \(status.map(String.init) ?? "no answer"), \(error?.localizedDescription ?? "")")
    }

    func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
        folder.log("all events delivered")
        DispatchQueue.main.async {
            self.finishEvents?()
            self.finishEvents = nil
        }
    }
}
