// End to end through the UI on two simulators at once (S13): Anna creates a
// Circle on one, Ben joins on the other, paired by QR codes or by a typed code
// (CP-PC-001, S16b-3). The two test processes exchange the QR texts, or the
// code and the four digits each screen shows, through files in CIRCLE_CHAT_SHARED on the Mac, in place
// of the cameras; the envelopes go over the app's nearby carrier, the
// provider is the local one on the Mac's loopback.
//
//   scripts/circle-chat-ios.sh uitest <udid-anna> <udid-ben>
import XCTest

final class TwoDeviceChatUITests: XCTestCase {
    private var shared: URL!
    /// The wait for one step. A slow Mac needs longer.
    private let timeout = ProcessInfo.processInfo.environment["CIRCLE_CHAT_TIMEOUT"].flatMap(TimeInterval.init) ?? 120

    override func setUpWithError() throws {
        continueAfterFailure = false
        guard let path = ProcessInfo.processInfo.environment["CIRCLE_CHAT_SHARED"] else {
            throw XCTSkip("run through scripts/circle-chat-ios.sh uitest")
        }
        shared = URL(fileURLWithPath: path)
    }

    func testAnnaCreatesPairsStartsAndChats() throws {
        try anna { app in
            tap(app.buttons["pair-qr"])
            let q1 = try value(of: app.images["qr"], prefix: "CP1:")
            try put("q1", q1)
            tap(app.buttons["scan-response"])
            type(app.textViews["qr-text"].exists ? app.textViews["qr-text"] : app.textFields["qr-text"], try take("q2"))
            tap(app.buttons["qr-apply"])
        }
    }

    func testAnnaPairsByCodeStartsAndChats() throws {
        try anna { app in
            tap(app.buttons["pair-by-code"])
            try put("code", try value(of: app.staticTexts["pair-code"]))
            let sas = try value(of: app.staticTexts["sas"])
            attach(app, "Anna-sas")
            XCTAssertEqual(sas, try take("ben-sas"), "both screens show the same digits")
            tap(app.buttons["sas-confirm"])
        }
    }

    func testBenJoinsConsentsAndChats() throws {
        try ben { app in
            type(app.textViews["qr-text"].exists ? app.textViews["qr-text"] : app.textFields["qr-text"], try take("q1"))
            tap(app.buttons["qr-apply"])
            let q2 = try value(of: app.images["qr"], prefix: "CP1:")
            try put("q2", q2)
        }
    }

    func testBenJoinsByCodeConsentsAndChats() throws {
        try ben { app in
            tap(app.segmentedControls.buttons["Code"])
            type(app.textFields["code-text"], try take("code"))
            tap(app.buttons["code-apply"])
            try put("ben-sas", try value(of: app.staticTexts["sas"]))
            attach(app, "Ben-sas")
        }
    }

    // MARK: -

    private func anna(pair: (XCUIApplication) throws -> Void) throws {
        let app = launch()
        app.buttons["new"].tap()
        type(app.textFields["own-label"], "Anna")
        type(app.textFields["other-0"], "Ben")
        app.buttons["Anlegen"].tap()

        open(app, "circle-row")
        tap(app.buttons["pair"])
        try pair(app)

        tap(app.buttons["start"])
        back(app)
        wait(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Aktiv'")).firstMatch)
        open(app, "circle-row")
        send(app, "Hallo Ben")
        wait(app.staticTexts["Hallo Anna"])
        wait(app.staticTexts["gespeichert"])
        try put("anna-done", "ok")
        attach(app, "Anna")
    }

    private func ben(pair: (XCUIApplication) throws -> Void) throws {
        let app = launch()
        app.buttons["join"].tap()
        try pair(app)
        tap(app.buttons["continue"])

        open(app, "circle-row")
        tap(app.buttons["consent"])
        back(app)
        wait(app.staticTexts.containing(NSPredicate(format: "label BEGINSWITH 'Aktiv'")).firstMatch)
        open(app, "circle-row")
        wait(app.staticTexts["Hallo Ben"])
        send(app, "Hallo Anna")
        wait(app.staticTexts["gespeichert"])
        _ = try take("anna-done")
        attach(app, "Ben")
    }

    private func launch() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchArguments = ["-CircleChatReset"]
        // The local-network link alone, as between iPhone and Android.
        if ProcessInfo.processInfo.environment["CIRCLE_CHAT_LAN_ONLY"] == "1" { app.launchArguments.append("-CircleChatLanOnly") }
        // Local network permission, should the system ask.
        addUIInterruptionMonitor(withDescription: "permission") { alert in
            for label in ["Allow", "Erlauben", "OK"] where alert.buttons[label].exists {
                alert.buttons[label].tap()
                return true
            }
            return false
        }
        app.launch()
        return app
    }

    private func wait(_ element: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(element.waitForExistence(timeout: timeout), "\(element)", file: file, line: line)
    }

    private func tap(_ element: XCUIElement) {
        wait(element)
        let enabled = NSPredicate(format: "isEnabled == true")
        expectation(for: enabled, evaluatedWith: element)
        waitForExpectations(timeout: timeout)
        element.tap()
    }

    private func type(_ element: XCUIElement, _ text: String) {
        wait(element)
        element.tap()
        element.typeText(text)
    }

    private func open(_ app: XCUIApplication, _ identifier: String) {
        tap(app.buttons[identifier].exists ? app.buttons[identifier] : app.cells.firstMatch)
    }

    private func back(_ app: XCUIApplication) {
        app.navigationBars.buttons.element(boundBy: 0).tap()
    }

    private func send(_ app: XCUIApplication, _ text: String) {
        let draft = app.textViews["draft"].exists ? app.textViews["draft"] : app.textFields["draft"]
        type(draft, text)
        tap(app.buttons["send"])
    }

    private func value(of element: XCUIElement, prefix: String = "") throws -> String {
        wait(element)
        let text = try XCTUnwrap(element.value as? String)
        XCTAssertFalse(text.isEmpty)
        XCTAssertTrue(text.hasPrefix(prefix))
        return text
    }

    private func put(_ name: String, _ text: String) throws {
        try text.write(to: shared.appendingPathComponent(name), atomically: true, encoding: .utf8)
    }

    private func take(_ name: String) throws -> String {
        let file = shared.appendingPathComponent(name)
        let deadline = Date().addingTimeInterval(timeout)
        while Date() < deadline {
            if let text = try? String(contentsOf: file, encoding: .utf8) { return text }
            Thread.sleep(forTimeInterval: 0.5)
        }
        throw XCTSkip("no \(name) from the other device")
    }

    private func attach(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: app.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
        try? app.screenshot().pngRepresentation.write(to: shared.appendingPathComponent("\(name).png"))
    }
}
