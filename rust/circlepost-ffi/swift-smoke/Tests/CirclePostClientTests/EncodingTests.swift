import Foundation
import XCTest
@testable import CirclePost

final class EncodingTests: XCTestCase {
    func testBase64URLCanonical() throws {
        XCTAssertEqual(Base64URL.encode(Data([0xFB, 0xFF])), "-_8")
        XCTAssertEqual(Base64URL.decodeCanonical("-_8"), Data([0xFB, 0xFF]))
        XCTAssertNil(Base64URL.decodeCanonical("-_8="), "padding")
        XCTAssertNil(Base64URL.decodeCanonical("-_9"), "nonzero trailing bits")
        XCTAssertNil(Base64URL.decodeCanonical("+/8"), "standard alphabet")
        XCTAssertNil(Base64URL.decodeCanonical("A"), "impossible length")
    }

    func testIdentifier16() throws {
        let id = try Identifier16("TRjm85alm3_OKH87tozdHg")
        XCTAssertEqual(id.bytes.count, 16)
        XCTAssertThrowsError(try Identifier16("TRjm85alm3_OKH87tozdHh"), "noncanonical last char")
        XCTAssertThrowsError(try Identifier16("TRjm85alm3_OKH87tozdH"), "length")
        XCTAssertEqual(Identifier16.random().text.count, 22)
        XCTAssertNotEqual(Identifier16.random(), Identifier16.random())
    }

    func testCanonicalDecimal() throws {
        XCTAssertEqual(try CanonicalDecimal.parse("0"), 0)
        XCTAssertEqual(try CanonicalDecimal.parse("18446744073709551615"), .max)
        for bad in ["", "01", "+1", "-1", " 1", "1.0", "18446744073709551616", "1e3"] {
            XCTAssertThrowsError(try CanonicalDecimal.parse(bad), bad)
        }
    }

    func testMessageID() throws {
        let id = try MessageID("m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
        XCTAssertEqual(id.issuedAt, 1_796_040_000)
        XCTAssertEqual(id.text, "m1.1796040000.AAAAAAAAAAAAAAAAAAAAAA")
        for bad in ["m2.1.AAAAAAAAAAAAAAAAAAAAAA", "m1.01.AAAAAAAAAAAAAAAAAAAAAA", "m1.1000000000000.AAAAAAAAAAAAAAAAAAAAAA", "m1.1.AAAAAAAAAAAAAAAAAAAAAB"] {
            XCTAssertThrowsError(try MessageID(bad), bad)
        }
    }

    func testCanonicalTargetGrammar() throws {
        XCTAssertEqual(try CanonicalTarget(path: "/v1/circles/abc_-1/messages", query: "after=0&limit=5").originForm,
                       "/v1/circles/abc_-1/messages?after=0&limit=5")
        for bad in ["v1/x", "/", "/v1//x", "/v1/x/", "/v1/./x", "/v1/%41", "/v1/x y", "/v1/ä", "/v1\\x"] {
            XCTAssertThrowsError(try CanonicalTarget(path: bad), bad)
        }
        XCTAssertThrowsError(try CanonicalTarget(path: "/v1/x", query: ""))
        XCTAssertThrowsError(try CanonicalTarget(path: "/v1/x", query: "a=b?c"))
        XCTAssertThrowsError(try CanonicalTarget(path: "/v1/x", query: "a=%20"))
    }

    func testProviderOrigin() throws {
        XCTAssertNoThrow(try DeliveryOrigin("https://delivery.example"))
        XCTAssertNoThrow(try DeliveryOrigin("https://delivery.example:8443"))
        for bad in ["http://delivery.example", "https://Delivery.example", "https://delivery.example/", "https://delivery.example:443", "https://delivery.example:08443", "https://user@delivery.example", "https://"] {
            XCTAssertThrowsError(try DeliveryOrigin(bad), bad)
        }
    }
}

final class JSONTests: XCTestCase {
    func testJCSFixtureIsFixedPoint() throws {
        var bytes = try fixture("circle-provision.jcs.json")
        if bytes.last == 0x0A { bytes.removeLast() }
        XCTAssertEqual(try JCS.canonicalize(bytes), bytes)
    }

    func testJCSOrderingAndEscaping() throws {
        // RFC 8785 §3.2.3 sorting is by UTF-16 code units.
        let input = Data(#"{"\u20ac":1,"\r":2,"\ud83d\ude00":3,"1":4,"a":"\u000f\"\\/é"}"#.utf8)
        let expected = "{\"\\r\":2,\"1\":4,\"a\":\"\\u000f\\\"\\\\/é\",\"€\":1,\"😀\":3}"
        XCTAssertEqual(String(decoding: try JCS.canonicalize(input), as: UTF8.self), expected)
    }

    func testStrictParserRejections() {
        let bad = [
            #"{"a":1,"a":2}"#, #"{"a":1.0}"#, #"{"a":-1}"#, #"{"a":01}"#, #"{"a":9007199254740992}"#,
            #"{"a":"\ud800"}"#, "\u{FEFF}{}", #"{"a":1} x"#, #"{"a":"x"#,
            String(repeating: "[", count: 17) + String(repeating: "]", count: 17),
        ]
        for text in bad {
            XCTAssertThrowsError(try StrictJSON.parse(Data(text.utf8)), text)
        }
        XCTAssertNoThrow(try StrictJSON.parse(Data((String(repeating: "[", count: 16) + String(repeating: "]", count: 16)).utf8)))
    }
}

final class UTF8Tests: XCTestCase {
    func testUTF8WellFormednessMatchesRFC3629() {
        let valid: [[UInt8]] = [[], [0x7F], [0xC2, 0x80], [0xE0, 0xA0, 0x80], [0xED, 0x9F, 0xBF], [0xEE, 0x80, 0x80],
                                [0xF0, 0x90, 0x80, 0x80], [0xF4, 0x8F, 0xBF, 0xBF], Array("é€😀".utf8)]
        let invalid: [[UInt8]] = [[0x80], [0xC0, 0x80], [0xC1, 0xBF], [0xE0, 0x80, 0x80], [0xED, 0xA0, 0x80],
                                  [0xF0, 0x80, 0x80, 0x80], [0xF4, 0x90, 0x80, 0x80], [0xF5, 0x80, 0x80, 0x80],
                                  [0xFF], [0xC2], [0xE1, 0x80], [0xF1, 0x80, 0x80], [0xE1, 0x80, 0x41], [0xC2, 0xC2]]
        for b in valid { XCTAssertTrue(isWellFormedUTF8(b), "\(b)") }
        for b in invalid { XCTAssertFalse(isWellFormedUTF8(b), "\(b)") }
        // Agreement with the standard library over a grid of 1- to 4-byte
        // sequences around every lead byte from 0x70.
        if #available(macOS 15, iOS 18, *) {
            var seq: [[UInt8]] = []
            for a in UInt8(0x70)...0xFF {
                seq.append([a])
                for b in stride(from: 0x70, through: 0xFF, by: 0x07).map(UInt8.init) {
                    seq.append([a, b])
                    for c in [0x41, 0x80, 0x9F, 0xA0, 0xBF, 0xC0] as [UInt8] {
                        seq.append([a, b, c])
                        seq.append([a, b, c, 0x80])
                    }
                }
            }
            for b in seq {
                XCTAssertEqual(isWellFormedUTF8(b), String(validating: b, as: UTF8.self) != nil, "\(b)")
            }
        }
    }
}
