// Which nearby devices a carrier connects for a formation: the same tags as
// in Sources/CircleChatKit/Rendezvous.swift, so that devices of both
// platforms find each other. A tag is announced in the open; it carries no
// label, key or Circle content.
package org.circlepost.chat

import java.security.MessageDigest
import org.circlepost.Base64Url

public object Rendezvous {
    /** Characters of a tag. */
    public const val TAG_LENGTH: Int = 12

    /** The tag of one formation attempt. */
    public fun tagOfFormation(formationId: String): String = tag("circle-chat/rendezvous/1", formationId)

    /**
     * The tag of a code (CP-PC-001): before the code run the invitee knows
     * only the code's nameplate. The password part never goes into a tag.
     */
    public fun tagOfNameplate(nameplate: String): String = tag("circle-chat/rendezvous/code/1", nameplate)

    private fun tag(domain: String, value: String): String =
        Base64Url.encode(sha256((domain + "\u0000" + value).encodeToByteArray())).take(TAG_LENGTH)

    /** The discovery value for a set of tags (sorted, comma separated). */
    public fun announce(tags: Set<String>): String = tags.sorted().joinToString(",")

    /** Whether an announced value shares a tag with [tags]. */
    public fun matches(announced: String, tags: Set<String>): Boolean = announced.split(',').any { it in tags }
}

/**
 * Bounded memory of envelopes a carrier has already forwarded, so a mesh
 * never loops. It only decides forwarding: every arriving envelope still goes
 * to the core. Not thread-safe.
 */
public class EnvelopeMemory(public val capacity: Int = 512) {
    private val seen = LinkedHashSet<String>()

    /** Records the envelope; false when it was already recorded. */
    public fun insert(envelope: ByteArray): Boolean {
        if (!seen.add(Base64Url.encode(sha256(envelope)))) return false
        if (seen.size > capacity) seen.remove(seen.first())
        return true
    }
}

private fun sha256(bytes: ByteArray): ByteArray = MessageDigest.getInstance("SHA-256").digest(bytes)
