/// Strict Ed25519 public key validation, as `strictlyValidPublicKey` of the
/// Node provider (noble-curves): the 32 bytes must be the canonical encoding
/// of a curve point (y < p, no negative zero), the point must not be the
/// identity and must lie in the prime-order subgroup ([L]P = O). CryptoKit and
/// BoringSSL accept any 32 bytes as a key and offer no subgroup check, so this
/// file carries the small amount of field and point arithmetic needed for it.
/// It runs on public data only; it is not constant-time and does not sign.
enum Ed25519Strict {
    static func isValidPublicKey(_ bytes: [UInt8]) -> Bool {
        guard bytes.count == 32, let point = Point.decode(bytes) else { return false }
        if point.isIdentity { return false }
        guard point.multiplied(byScalarLE: groupOrderLE).isIdentity else { return false }
        return point.encoded() == bytes
    }

    /// L = 2^252 + 27742317777372353535851937790883648493, little-endian.
    static let groupOrderLE: [UInt8] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ]

    // MARK: Field GF(2^255 - 19), five 51-bit limbs

    struct FieldElement: Equatable {
        var l0: UInt64, l1: UInt64, l2: UInt64, l3: UInt64, l4: UInt64

        static let mask: UInt64 = (1 << 51) - 1
        static let zero = FieldElement(l0: 0, l1: 0, l2: 0, l3: 0, l4: 0)
        static let one = FieldElement(l0: 1, l1: 0, l2: 0, l3: 0, l4: 0)

        init(l0: UInt64, l1: UInt64, l2: UInt64, l3: UInt64, l4: UInt64) {
            self.l0 = l0; self.l1 = l1; self.l2 = l2; self.l3 = l3; self.l4 = l4
        }

        init(_ small: UInt64) { self.init(l0: small, l1: 0, l2: 0, l3: 0, l4: 0) }

        /// The low 255 bits of 32 little-endian bytes.
        init(bytes b: [UInt8]) {
            func word(_ i: Int) -> UInt64 {
                var w: UInt64 = 0
                for k in 0..<8 { w |= UInt64(b[i * 8 + k]) << (8 * k) }
                return w
            }
            let w0 = word(0), w1 = word(1), w2 = word(2), w3 = word(3)
            let m = FieldElement.mask
            self.init(l0: w0 & m,
                      l1: ((w0 >> 51) | (w1 << 13)) & m,
                      l2: ((w1 >> 38) | (w2 << 26)) & m,
                      l3: ((w2 >> 25) | (w3 << 39)) & m,
                      l4: (w3 >> 12) & m)
        }

        /// Propagates carries so that every limb is below 2^52.
        func carried() -> FieldElement {
            let m = FieldElement.mask
            var r = self
            var c = r.l0 >> 51; r.l0 &= m; r.l1 += c
            c = r.l1 >> 51; r.l1 &= m; r.l2 += c
            c = r.l2 >> 51; r.l2 &= m; r.l3 += c
            c = r.l3 >> 51; r.l3 &= m; r.l4 += c
            c = r.l4 >> 51; r.l4 &= m; r.l0 += c * 19
            return r
        }

        static func + (a: FieldElement, b: FieldElement) -> FieldElement {
            FieldElement(l0: a.l0 + b.l0, l1: a.l1 + b.l1, l2: a.l2 + b.l2, l3: a.l3 + b.l3, l4: a.l4 + b.l4).carried()
        }

        /// a - b + 4p; both inputs are carried (limbs below 2^52).
        static func - (a: FieldElement, b: FieldElement) -> FieldElement {
            let p0: UInt64 = 4 * ((1 << 51) - 19), pi: UInt64 = 4 * ((1 << 51) - 1)
            return FieldElement(l0: a.l0 + p0 - b.l0, l1: a.l1 + pi - b.l1, l2: a.l2 + pi - b.l2,
                                l3: a.l3 + pi - b.l3, l4: a.l4 + pi - b.l4).carried()
        }

        static func * (a: FieldElement, b: FieldElement) -> FieldElement {
            let a0 = UInt128(a.l0), a1 = UInt128(a.l1), a2 = UInt128(a.l2), a3 = UInt128(a.l3), a4 = UInt128(a.l4)
            let b0 = UInt128(b.l0), b1 = UInt128(b.l1), b2 = UInt128(b.l2), b3 = UInt128(b.l3), b4 = UInt128(b.l4)
            let b1x = b1 * 19, b2x = b2 * 19, b3x = b3 * 19, b4x = b4 * 19
            var r0 = a0 * b0 + a1 * b4x + a2 * b3x + a3 * b2x + a4 * b1x
            var r1 = a0 * b1 + a1 * b0 + a2 * b4x + a3 * b3x + a4 * b2x
            var r2 = a0 * b2 + a1 * b1 + a2 * b0 + a3 * b4x + a4 * b3x
            var r3 = a0 * b3 + a1 * b2 + a2 * b1 + a3 * b0 + a4 * b4x
            var r4 = a0 * b4 + a1 * b3 + a2 * b2 + a3 * b1 + a4 * b0
            let m = UInt128(FieldElement.mask)
            r1 += r0 >> 51; r0 &= m
            r2 += r1 >> 51; r1 &= m
            r3 += r2 >> 51; r2 &= m
            r4 += r3 >> 51; r3 &= m
            r0 += (r4 >> 51) * 19; r4 &= m
            return FieldElement(l0: UInt64(r0 & m), l1: UInt64(r1) + UInt64(r0 >> 51), l2: UInt64(r2),
                                l3: UInt64(r3), l4: UInt64(r4)).carried()
        }

        /// The canonical 32-byte little-endian encoding (fully reduced).
        func encoded() -> [UInt8] {
            let m = FieldElement.mask
            var h = carried().carried()
            // h is now below 2^255 + small; subtract p once if h >= p.
            var q = (h.l0 + 19) >> 51
            q = (h.l1 + q) >> 51
            q = (h.l2 + q) >> 51
            q = (h.l3 + q) >> 51
            q = (h.l4 + q) >> 51
            h.l0 += 19 * q
            var c = h.l0 >> 51; h.l0 &= m; h.l1 += c
            c = h.l1 >> 51; h.l1 &= m; h.l2 += c
            c = h.l2 >> 51; h.l2 &= m; h.l3 += c
            c = h.l3 >> 51; h.l3 &= m; h.l4 += c
            h.l4 &= m
            var out = [UInt8](repeating: 0, count: 32)
            var acc: UInt128 = 0
            var bits = 0
            var index = 0
            for limb in [h.l0, h.l1, h.l2, h.l3, h.l4] {
                acc |= UInt128(limb) << bits
                bits += 51
                while bits >= 8 && index < 32 {
                    out[index] = UInt8(truncatingIfNeeded: acc)
                    acc >>= 8; bits -= 8; index += 1
                }
            }
            if index < 32 { out[index] = UInt8(truncatingIfNeeded: acc) }
            return out
        }

        var isZero: Bool { encoded().allSatisfy { $0 == 0 } }
        var isNegative: Bool { encoded()[0] & 1 == 1 }

        static func == (a: FieldElement, b: FieldElement) -> Bool { a.encoded() == b.encoded() }

        /// self^e for an exponent given as little-endian bytes.
        func power(_ exponentLE: [UInt8]) -> FieldElement {
            var result = FieldElement.one
            for byte in exponentLE.reversed() {
                for bit in (0..<8).reversed() {
                    result = result * result
                    if (byte >> UInt8(bit)) & 1 == 1 { result = result * self }
                }
            }
            return result
        }

        /// 2^k - c as 32 little-endian bytes (c small, k <= 255).
        static func powerOfTwoMinus(_ k: Int, _ c: UInt64) -> [UInt8] {
            var bytes = [UInt8](repeating: 0, count: 32)
            for bit in 0..<k { bytes[bit / 8] |= 1 << UInt8(bit % 8) }   // 2^k - 1
            var borrow = c - 1
            for i in 0..<32 where borrow > 0 {
                let v = UInt64(bytes[i])
                let sub = borrow & 0xFF
                if v >= sub { bytes[i] = UInt8(v - sub); borrow >>= 8 } else {
                    bytes[i] = UInt8(v + 256 - sub); borrow = (borrow >> 8) + 1
                }
            }
            return bytes
        }

        var inverse: FieldElement { power(FieldElement.powerOfTwoMinus(255, 21)) }
    }

    typealias F = FieldElement

    /// d = -121665 / 121666 and sqrt(-1) = 2^((p-1)/4).
    static let d: F = (F.zero - F(121_665)) * F(121_666).inverse
    static let d2: F = d + d
    static let sqrtMinusOne: F = F(2).power(F.powerOfTwoMinus(253, 5))

    // MARK: Points, extended twisted Edwards coordinates (a = -1)

    struct Point {
        var x: F, y: F, z: F, t: F

        static let identity = Point(x: .zero, y: .one, z: .one, t: .zero)

        /// RFC 8032 section 5.1.3, rejecting y >= p and negative zero.
        static func decode(_ bytes: [UInt8]) -> Point? {
            let sign = bytes[31] >> 7
            var yBytes = bytes
            yBytes[31] &= 0x7F
            let y = F(bytes: yBytes)
            guard y.encoded() == yBytes else { return nil }  // y < p
            let yy = y * y
            let u = yy - .one
            let v = Ed25519Strict.d * yy + .one
            let v3 = v * v * v
            let v7 = v3 * v3 * v
            var x = u * v3 * (u * v7).power(F.powerOfTwoMinus(252, 3))
            let vxx = v * x * x
            if vxx == u {
            } else if vxx == F.zero - u {
                x = x * Ed25519Strict.sqrtMinusOne
            } else {
                return nil
            }
            if x.isZero && sign == 1 { return nil }
            if (x.isNegative ? 1 : 0) != sign { x = F.zero - x }
            return Point(x: x, y: y, z: .one, t: x * y)
        }

        /// add-2008-hwcd-3; complete for every pair of curve points.
        static func + (p: Point, q: Point) -> Point {
            let a = (p.y - p.x) * (q.y - q.x)
            let b = (p.y + p.x) * (q.y + q.x)
            let c = p.t * Ed25519Strict.d2 * q.t
            let dd = p.z * q.z
            let d = dd + dd
            let e = b - a, f = d - c, g = d + c, h = b + a
            return Point(x: e * f, y: g * h, z: f * g, t: e * h)
        }

        func multiplied(byScalarLE scalar: [UInt8]) -> Point {
            var result = Point.identity
            for byte in scalar.reversed() {
                for bit in (0..<8).reversed() {
                    result = result + result
                    if (byte >> UInt8(bit)) & 1 == 1 { result = result + self }
                }
            }
            return result
        }

        var isIdentity: Bool { x.isZero && y == z }

        func encoded() -> [UInt8] {
            let zi = z.inverse
            let ax = x * zi, ay = y * zi
            var out = ay.encoded()
            if ax.isNegative { out[31] |= 0x80 }
            return out
        }
    }
}
