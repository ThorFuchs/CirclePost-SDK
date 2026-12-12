import Crypto
import Foundation
import XCTest
@testable import CircleSDK

func fixture(_ name: String) throws -> Data {
    let url = try XCTUnwrap(Bundle.module.url(forResource: "Fixtures/\(name)", withExtension: nil))
    return try Data(contentsOf: url)
}

func hexData(_ hex: String) -> Data {
    var data = Data()
    var i = hex.startIndex
    while i < hex.endIndex {
        let j = hex.index(i, offsetBy: 2)
        data.append(UInt8(hex[i..<j], radix: 16)!)
        i = j
    }
    return data
}

final class SigningTests: XCTestCase {
    /// CirclePost-Spec test-vectors/fixtures/http-signature-request.json (RFC 8032 test seed #1).
    func testReproducesSpecificationSignatureVector() throws {
        let vector = try JSONSerialization.jsonObject(with: fixture("http-signature-request.json")) as! [String: Any]
        let scope = vector["circleScope"] as! [String: String]
        let request = vector["request"] as! [String: Any]
        let headers = request["headers"] as! [String: String]

        let seed = hexData(vector["testPrivateSeedHex"] as! String)
        let key = AuthorizationKey(
            keyID: try KeyID(scope["keyID"]!),
            privateKey: try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
        )
        XCTAssertEqual(key.publicKeyBase64URL, vector["publicKeyRawBase64url"] as? String)

        let signed = try RequestSigner(label: "sig").sign(
            method: request["method"] as! String,
            targetURI: request["targetURI"] as! String,
            memberID: headers["CirclePost-Member-ID"]!,
            content: .octetStream(hexData(request["contentBytesHex"] as! String)),
            messageID: headers["CirclePost-Message-ID"]!,
            key: key,
            created: 1_796_040_000,
            expires: 1_796_040_300,
            nonce: try SignatureNonce("EBESExQVFhcYGRobHB0eHw")
        )

        XCTAssertEqual(signed.signatureBase, vector["signatureBase"] as? String)
        for name in ["CirclePost-Member-ID", "Content-Type", "Content-Digest", "CirclePost-Message-ID", "Signature-Input"] {
            XCTAssertEqual(signed.header(name), headers[name], name)
        }
        XCTAssertEqual(signed.header("Cache-Control"), "no-store, no-cache")
        XCTAssertNil(signed.header("Content-Encoding"))

        // The specification's signature verifies against our exact base.
        let expectedSignature = try XCTUnwrap(Data(base64Encoded: vector["signatureValueBase64"] as! String))
        XCTAssertTrue(key.privateKey.publicKey.isValidSignature(expectedSignature, for: Data(signed.signatureBase.utf8)))

        // Our signature verifies too. CryptoKit on Apple platforms randomizes
        // Ed25519 signatures; BoringSSL (Linux) is RFC 8032 deterministic.
        let ours = String(signed.header("Signature")!.dropFirst("sig=:".count).dropLast())
        let oursData = try XCTUnwrap(Data(base64Encoded: ours))
        XCTAssertEqual(oursData.count, 64)
        XCTAssertTrue(key.privateKey.publicKey.isValidSignature(oursData, for: Data(signed.signatureBase.utf8)))
        #if os(Linux)
        XCTAssertEqual(signed.header("Signature"), headers["Signature"])
        #endif
    }

    func testBodylessRequestCoversOnlyBaseComponents() throws {
        let circle = try CircleID("TRjm85alm3_OKH87tozdHg")
        let member = try MemberID("mHqOP0UDsBs9coPXk4yuyA")
        let signed = try RequestSigner().sign(
            .getCircleHead(circle), origin: try DeliveryOrigin("https://delivery.example"),
            memberID: member, key: .generate(), now: 1_796_040_000
        )
        XCTAssertEqual(signed.method, "GET")
        XCTAssertEqual(signed.targetURI, "https://delivery.example/v1/circles/TRjm85alm3_OKH87tozdHg/head")
        XCTAssertNil(signed.body)
        XCTAssertNil(signed.header("Content-Digest"))
        XCTAssertNil(signed.header("Content-Type"))
        XCTAssertTrue(signed.header("Signature-Input")!.hasPrefix("sig=(\"@method\" \"@target-uri\" \"circlepost-member-id\");created=1796040000;expires=1796040300;keyid=\""))
        XCTAssertTrue(signed.header("Signature-Input")!.hasSuffix(";tag=\"circlepost-v1\""))
        XCTAssertFalse(signed.header("Signature-Input")!.contains("alg="))
    }

    func testAppendCoversDigestTypeAndMessageID() throws {
        let circle = try CircleID("TRjm85alm3_OKH87tozdHg")
        let member = try MemberID("mHqOP0UDsBs9coPXk4yuyA")
        let id = try MessageID(issuedAt: 1_796_040_000)
        let key = AuthorizationKey.generate()
        let signed = try RequestSigner().sign(
            .appendMessage(circle, atHead: 41, messageID: id, payload: Data([1, 2, 3, 4])),
            origin: try DeliveryOrigin("https://delivery.example"), memberID: member, key: key, now: 1_796_040_000
        )
        XCTAssertEqual(signed.targetURI, "https://delivery.example/v1/circles/TRjm85alm3_OKH87tozdHg/messages?atHead=41")
        XCTAssertEqual(signed.header("Content-Digest"), "sha-256=:n2SnR+G5fxMfq7a0Rylsm28CAeefs8U1bmx36JtqgGo=:")
        XCTAssertEqual(signed.header("CirclePost-Message-ID"), id.text)
        XCTAssertTrue(signed.signatureBase.contains("\"circlepost-message-id\": \(id.text)\n\"@signature-params\": "))
        // No security field value may contain a comma (CDA-D14 duplicate detection).
        for (name, value) in signed.headers where name != "Cache-Control" {
            XCTAssertFalse(value.contains(","), name)
        }
    }

    func testRejectsLifetimeOutsideProfile() {
        let key = AuthorizationKey.generate()
        XCTAssertThrowsError(try RequestSigner().sign(
            method: "GET", targetURI: "https://p.example/v1/capabilities", memberID: "m", content: .none,
            messageID: nil, key: key, created: 100, expires: 401, nonce: .random()))
        XCTAssertThrowsError(try RequestSigner().sign(
            method: "GET", targetURI: "https://p.example/v1/capabilities", memberID: "m", content: .none,
            messageID: nil, key: key, created: 100, expires: 100, nonce: .random()))
    }
}
