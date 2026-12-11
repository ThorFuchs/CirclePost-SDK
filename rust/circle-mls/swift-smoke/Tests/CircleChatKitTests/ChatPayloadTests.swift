import CircleChatKit
import Foundation
import XCTest

final class ChatPayloadTests: XCTestCase {
    func testTheFormatIsExactAndRoundTrips() throws {
        let data = try ChatPayload.encode("Hallo \"Welt\"\n\u{01}€")
        XCTAssertEqual(String(decoding: data, as: UTF8.self), #"{"v":1,"type":"text","text":"Hallo \"Welt\"\n\u0001€"}"#)
        XCTAssertEqual(ChatPayload.decode(data), "Hallo \"Welt\"\n\u{01}€")
    }

    func testAnyOtherFormIsUnsupported() {
        for text in [
            #"{"v":1, "type":"text","text":"a"}"#,
            #"{"type":"text","v":1,"text":"a"}"#,
            #"{"v":true,"type":"text","text":"a"}"#,
            #"{"v":2,"type":"text","text":"a"}"#,
            #"{"v":1,"type":"image","text":"a"}"#,
            #"{"v":1,"type":"text","text":"a","x":0}"#,
            #"{"v":1,"type":"text","text":"\u00e4"}"#,
            "Hallo",
            "",
        ] {
            XCTAssertNil(ChatPayload.decode(Data(text.utf8)), text)
        }
    }

    func testEmptyAndOversizedTextIsRefused() {
        XCTAssertThrowsError(try ChatPayload.encode("")) { XCTAssertEqual($0 as? ChatPayload.Error, .empty) }
        let long = String(repeating: "ä", count: ChatPayload.maxTextBytes / 2 + 1)
        XCTAssertThrowsError(try ChatPayload.encode(long)) { XCTAssertEqual($0 as? ChatPayload.Error, .tooLong(ChatPayload.maxTextBytes + 2)) }
        XCTAssertNoThrow(try ChatPayload.encode(String(repeating: "a", count: ChatPayload.maxTextBytes)))
    }

    func testRendezvousTagsAreStableAndMatchOnlyTheirAttempt() {
        let a = Rendezvous.tag(formationID: "AAAAAAAAAAAAAAAAAAAAAA")
        XCTAssertEqual(a, Rendezvous.tag(formationID: "AAAAAAAAAAAAAAAAAAAAAA"))
        XCTAssertEqual(a.count, Rendezvous.tagLength)
        let b = Rendezvous.tag(formationID: "BBBBBBBBBBBBBBBBBBBBBB")
        XCTAssertNotEqual(a, b)
        XCTAssertTrue(Rendezvous.matches(Rendezvous.announce([a, b]), [b]))
        XCTAssertFalse(Rendezvous.matches(Rendezvous.announce([a]), [b]))
        XCTAssertFalse(Rendezvous.matches("", [b]))

        var memory = EnvelopeMemory(capacity: 2)
        XCTAssertTrue(memory.insert(Data([1])))
        XCTAssertFalse(memory.insert(Data([1])))
        XCTAssertTrue(memory.insert(Data([2])))
        XCTAssertTrue(memory.insert(Data([3])))
        XCTAssertTrue(memory.insert(Data([1])), "forgotten beyond capacity")
    }
}
