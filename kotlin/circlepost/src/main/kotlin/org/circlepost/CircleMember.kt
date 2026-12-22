// One Member of one Circle as an app sees it: the engine, the CirclePost client
// and the authorization keys in an AuthorizationKeyStore, tied together so that
// the key lifecycle cannot be gotten wrong:
// - the session always signs with the stored active key;
// - a rotation's new key is stored in the pending slot before Phase 1, and
//   promoted to active only once confirmed (CP-KL-001);
// - after a crash, `recover()` finishes a rotation from the pending slot;
// - an expired rotation drops its spent key;
// - erasing the Circle also deletes its keys.
//
// The keys are stored under the membership's FormationID, chosen before
// formation, while every provider operation addresses the Circle by the
// CircleID the Provider assigned and the core pinned. A CircleMember exists
// only for a pinned membership. Port of the Swift CircleMember.
package org.circlepost

import org.circlepost.mls.CircleMls

/** No active authorization key is stored for this Circle. */
public class NoAuthorizationKeyException(formationId: FormationId) : Exception("no active authorization key for formation $formationId")

/** The engine calls block on SQLite and MLS work: call these functions from a background dispatcher. */
public class CircleMember(
    public val engine: CircleMls,
    public val client: CirclePostClient,
    public val memberId: MemberId,
    /** The client-chosen formation scope; the key store's key. */
    public val formationId: FormationId,
    /** The Provider-assigned CircleID the core pinned for this membership. */
    public val circleId: CircleId,
    public val keys: AuthorizationKeyStore,
    private val clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
) {
    /**
     * Stores the authorization key chosen at formation as the active key.
     * Usually done before the CircleID is known, directly on the key store
     * under the FormationID; this is the same step for a pinned membership.
     */
    public fun adopt(formationKey: AuthorizationKey) {
        keys.save(formationKey, formationId, AuthorizationKeySlot.ACTIVE)
    }

    /** The credential of the stored active key. */
    public fun credential(): MemberCredential = MemberCredential(
        memberId, keys.load(formationId, AuthorizationKeySlot.ACTIVE) ?: throw NoAuthorizationKeyException(formationId),
    )

    /** A Core/Pull session signing with the stored active key. */
    public fun session(): CircleSession = CircleSession(engine, client, credential(), circleId, clock)

    /**
     * Finishes an interrupted rotation, if the pending slot holds a key. Call
     * once at startup before using [session]. Returns whether a rotation was
     * pending.
     */
    public suspend fun recover(): Boolean {
        val pending = keys.load(formationId, AuthorizationKeySlot.PENDING) ?: return false
        if (keys.load(formationId, AuthorizationKeySlot.ACTIVE)?.keyId == pending.keyId) {
            // Crashed after promotion, before the pending slot was cleared.
            keys.delete(formationId, AuthorizationKeySlot.PENDING)
            return true
        }
        rotate(pending)
        return true
    }

    /** Rotates to a fresh key (or finishes a pending rotation) and returns the session that signs with the new active key. */
    public suspend fun rotateKey(): CircleSession =
        rotate(keys.load(formationId, AuthorizationKeySlot.PENDING) ?: AuthorizationKey.generate())

    private suspend fun rotate(next: AuthorizationKey): CircleSession {
        val current = session()
        val credential = try {
            current.rotateAuthorizationKey(next) { keys.save(it, formationId, AuthorizationKeySlot.PENDING) }
        } catch (e: CircleSessionException.RotationExpired) {
            // The old key is still active; the expired key is spent.
            keys.delete(formationId, AuthorizationKeySlot.PENDING)
            throw e
        }
        // Confirmed: the new key becomes active, then the pending slot is
        // cleared. A crash between the two leaves both slots holding the new
        // key, which recover() settles.
        keys.save(credential.key, formationId, AuthorizationKeySlot.ACTIVE)
        keys.delete(formationId, AuthorizationKeySlot.PENDING)
        return current.with(credential)
    }

    /** Leaves the Circle (CP-CL-001); see [CircleSession.leave]. */
    public suspend fun leave(): LeaveOutcome = session().leave()

    /**
     * Erases the engine state (drained, or with [abandon]) and then deletes
     * this Circle's authorization keys. A departed Member keeps no key: the
     * receipt replay window is over once the app erases.
     */
    public fun erase(abandon: Boolean = false) {
        engine.erase(circleId.text, abandon)
        for (slot in AuthorizationKeySlot.entries) keys.delete(formationId, slot)
    }
}
