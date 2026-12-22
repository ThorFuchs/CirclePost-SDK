@testable import CircleChatKit
import Foundation
import XCTest

final class LanFrameTests: XCTestCase {
    /// The octets the Kotlin LanCarrier writes and reads.
    func testFramesHaveTheSharedFormat() throws {
        let hello = LanFrame.hello(name: "cc-0123abcd", announced: "one,two").encoded()
        XCTAssertEqual(hello, Data([0, 0, 0, 20, 0]) + Data("cc-0123abcd\none,two".utf8))
        let envelope = LanFrame.envelope(Data([7, 8])).encoded()
        XCTAssertEqual(envelope, Data([0, 0, 0, 3, 1, 7, 8]))
        XCTAssertEqual(try LanFrame.decode(hello.dropFirst(4), first: true), .hello(name: "cc-0123abcd", announced: "one,two"))
        XCTAssertEqual(try LanFrame.decode(envelope.dropFirst(4), first: false), .envelope(Data([7, 8])))
    }

    func testOtherFramesAreRefused() {
        let hello = Data([0]) + Data("cc-0123abcd\nt".utf8), envelope = Data([1, 7])
        XCTAssertThrowsError(try LanFrame.decode(envelope, first: true), "envelope before the hello")
        XCTAssertThrowsError(try LanFrame.decode(hello, first: false), "second hello")
        XCTAssertThrowsError(try LanFrame.decode(Data([7, 1]), first: false), "unknown type")
        for text in ["nobody\nt", "cc-0123ABCD\nt", "cc-0123abcd", "cc-0123abcd\nt\nx", "cc-0123abcd (2)\nt"] {
            XCTAssertThrowsError(try LanFrame.decode(Data([0]) + Data(text.utf8), first: true), text)
        }
        XCTAssertThrowsError(try LanFrame.decode(Data([0, 0xFF, 0xFE]), first: true), "not UTF-8")
    }

    func testLengthsAreBounded() throws {
        func header(_ n: UInt32) -> Data { Data([24, 16, 8, 0].map { UInt8(truncatingIfNeeded: n >> UInt32($0)) }) }
        XCTAssertEqual(try LanFrame.length(header: header(360_449), first: false), 360_449)
        XCTAssertEqual(try LanFrame.length(header: header(4097), first: true), 4097)
        for n: UInt32 in [0, 1, 360_450, .max] { XCTAssertThrowsError(try LanFrame.length(header: header(n), first: false), "\(n)") }
        XCTAssertThrowsError(try LanFrame.length(header: header(4098), first: true))
    }

    func testNames() {
        let name = LanFrame.randomName()
        XCTAssertEqual(LanFrame.deviceName(instance: name), name)
        XCTAssertEqual(LanFrame.deviceName(instance: name + " (2)"), name)
        XCTAssertNil(LanFrame.deviceName(instance: "printer"))
        XCTAssertNil(LanFrame.deviceName(instance: "cc-0123"))
    }

    /// A device on two links gets each envelope over one of them.
    func testOneRoutePerDevice() {
        var routes = CarrierRoutes<String>(preferring: ["nearby", "lan"])
        XCTAssertTrue(routes.update("lan", peers: ["a", "b"]))
        XCTAssertFalse(routes.update("nearby", peers: ["a"]), "a was reachable and its old link still works")
        XCTAssertEqual(routes.targets(), ["nearby": ["a"], "lan": ["b"]])
        XCTAssertEqual(routes.targets(except: "a"), ["lan": ["b"]])
        XCTAssertFalse(routes.update("lan", peers: ["a", "b"]))
        XCTAssertTrue(routes.update("nearby", peers: []), "a lost the link that served it")
        XCTAssertEqual(routes.targets(), ["lan": ["a", "b"]])
        XCTAssertFalse(routes.update("lan", peers: ["b"]), "nobody new")
        XCTAssertEqual(routes.devices, ["b"])
    }
}
