// The CirclePost product: one import reaches the core over the FFI, the
// session, formation and the CirclePost client (SDK-D21 §3.6).
import CirclePost
import Foundation
import XCTest

final class CirclePostTests: XCTestCase {
    func testOneImportReachesTheWholeSurface() throws {
        let engine = try CircleMls.openInMemory()
        let key = CircleSDK.AuthorizationKey.generate()
        let origin = try DeliveryOrigin("https://delivery.example")
        let client = CirclePostClient(origin: origin, transport: URLSessionTransport())
        let circle = try CircleID("AAECAwQFBgcICQoLDA0ODw")
        let credential = MemberCredential(memberID: try MemberID("AQEBAQEBAQEBAQEBAQEBAQ"), key: key)
        let session = CircleSession(engine: engine, client: client, credential: credential, circleID: circle)
        XCTAssertEqual(session.circleID, circle)
        let driver = try CoreSessionDriver(
            engine: engine, origin: origin, circleID: circle, memberID: credential.memberID, transport: client.transport)
        XCTAssertFalse(driver.session.inProgress())
        XCTAssertEqual(AuthorizationKeySigner(key).keyId(), key.keyID.text)
        _ = FormationDeliveryDriver(engine: engine, client: client, credential: credential)
        XCTAssertTrue(circlepostEdition().hasPrefix("0.1.0"))
    }
}
