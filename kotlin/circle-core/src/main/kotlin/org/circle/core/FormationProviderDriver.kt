// CP-FP-001 §6: carries the provider requests that the circlepost-mls core
// schedules (provision, own activation confirmation, provider abort) over the
// typed CirclePost client, and hands every answer back to the core unchanged in
// meaning. All decisions — which request, when, how often, what an answer
// means, CircleID pinning, local activation — stay in the core; this driver
// only transports.
//
// CirclePost 0.1.0-draft.23 (E04): requests go to /v1/formations/{formationID}; the
// Provider assigns the CircleID and returns it in every CircleStatus. The core
// pins it from the first validated status and halts on a different later
// value; read it from FormationStatus.circleId (null until then).
package org.circle.core

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import org.circle.mls.CircleMls
import org.circle.mls.FormationStatus
import org.circle.mls.ProviderCircleStatus
import org.circle.mls.ProviderOperation
import org.circle.mls.ProviderOutcome
import org.circle.mls.ProviderRequest
import org.circle.mls.ProviderStep
import org.circle.sdk.Base64Url
import org.circle.sdk.CirclePostClient
import org.circle.sdk.CirclePostException
import org.circle.sdk.CircleId
import org.circle.sdk.CircleStatusResult
import org.circle.sdk.FormationId
import org.circle.sdk.MemberCredential
import org.circle.sdk.Octets
import kotlin.coroutines.coroutineContext
import org.circle.sdk.CircleStatus as WireCircleStatus

/** How a driver run ended. */
public sealed class FormationProviderRun {
    /**
     * The core has nothing to send: activated, terminal, paused, budget used
     * up, waiting for G03, stopped, or the deadline passed. [reason] is the
     * core's own explanation.
     */
    public data class Idle(val reason: String, val status: FormationStatus) : FormationProviderRun()

    /**
     * The next attempt is due at [notBefore] (UTC Unix seconds), later than
     * the run may wait. Schedule a later run; it never sends early.
     */
    public data class Deferred(val notBefore: ULong, val status: FormationStatus) : FormationProviderRun()
}

/** A request the driver refuses to send. */
public sealed class FormationProviderException(message: String) : Exception(message) {
    /**
     * The core asks for a request signed by a member or key other than the
     * driver's credential (the one bound in this member's acceptance).
     */
    public class CredentialMismatch : FormationProviderException("credential mismatch")

    /** The core's request names a FormationID the client cannot address. */
    public class InvalidFormationId(value: String) : FormationProviderException("invalid FormationID $value")
}

/**
 * Drives one formation's provider interaction (CP-FP-001 §6.1–6.3).
 *
 * The core persists each request's exposure flag and attempt count before it
 * returns the request, so a crash between `formationProviderStep` and the
 * network never loses an exposure. A request whose outcome is not known
 * (transport failure, untrusted or inconsistent response) is reported as
 * [ProviderOutcome.Unknown]; the core then counts it as exposed and possibly
 * applied.
 *
 * @param maxWait longest single wait the run performs before returning [FormationProviderRun.Deferred].
 * @param admission CP-CA-001 tokens for provision (and activation, if required); `null` without client admission.
 */
public class FormationProviderDriver(
    public val engine: CircleMls,
    public val client: CirclePostClient,
    public val credential: MemberCredential,
    public val maxWait: ULong = 60uL,
    public val admission: AdmissionWallet? = null,
    private val clock: () -> ULong = { (System.currentTimeMillis() / 1000).toULong() },
    private val sleep: suspend (ULong) -> Unit = { seconds -> delay(seconds.toLong() * 1000) },
) {
    /**
     * Sends due requests until the core is idle or the next attempt lies more
     * than [maxWait] seconds ahead. Cancellation stops between steps; an
     * interrupted request is retried only as the core schedules it.
     */
    public suspend fun run(formationId: String): FormationProviderRun {
        while (true) {
            coroutineContext.ensureActive()
            when (val step = engine.formationProviderStep(formationId, clock())) {
                is ProviderStep.Idle -> return FormationProviderRun.Idle(step.reason, engine.formationStatus(formationId))
                is ProviderStep.Wait -> {
                    val now = clock()
                    if (step.notBefore > now) {
                        if (step.notBefore - now > maxWait) {
                            return FormationProviderRun.Deferred(step.notBefore, engine.formationStatus(formationId))
                        }
                        sleep(step.notBefore - now)
                    }
                }
                is ProviderStep.Send -> {
                    val outcome = send(step.request)
                    engine.formationProviderOutcome(formationId, step.request.dispatch, outcome, clock())
                }
            }
        }
    }

    /**
     * The Provider-assigned CircleID the core has pinned for [formationId], or
     * `null` before the first validated provider status. Ordinary operations
     * ([CircleSession]) address the Circle by this value, never by the
     * FormationID.
     */
    public fun pinnedCircleId(formationId: String): CircleId? = engine.formationStatus(formationId).circleId?.let(CircleId::parse)

    /**
     * One request over the CirclePost client, mapped to the core's outcome type.
     * Throws, without sending, when the request cannot be signed as asked;
     * the core then still counts it as possibly exposed (conservative).
     */
    internal suspend fun send(request: ProviderRequest): ProviderOutcome {
        val formationId = try {
            FormationId.parse(request.formationId)
        } catch (_: Exception) {
            throw FormationProviderException.InvalidFormationId(request.formationId)
        }
        if (request.memberId != credential.memberId.text || request.keyId != credential.key.keyId.text) {
            throw FormationProviderException.CredentialMismatch()
        }
        val wallet = admission
        val binding: AdmissionBinding? = when {
            wallet == null -> null
            request.operation == ProviderOperation.PROVISION -> AdmissionBinding.Provision(request.formationId)
            request.operation == ProviderOperation.ACTIVATE && wallet.requiredForActivation ->
                AdmissionBinding.Activation(request.formationId, request.memberId)
            else -> null
        }
        // CSDK-CA-001 CA-6/7: the token stays bound to this request across
        // retries. Without one the request is not sent (the core already
        // counts it as possibly exposed); the exception reaches the app.
        var token = if (binding != null) wallet!!.token(binding) else null
        var retried = false
        while (true) {
            val outcome = exchange(request, formationId, token)
            if (binding == null || wallet == null) return outcome
            if (outcome is ProviderOutcome.Status && outcome.httpStatus.toInt() in 200..299) {
                if (token != null) wallet.release(binding)
            } else if (outcome is ProviderOutcome.Problem && outcome.httpStatus.toInt() == 403 &&
                outcome.code == "circlepost.admission_required" && token != null
            ) {
                // CA-8: a definite refusal, so nothing was reserved: discard
                // the token and try once with a fresh one. The second 403
                // goes to the core, which pauses (admissionRejected).
                wallet.discard(binding)
                if (!retried) {
                    retried = true
                    token = wallet.token(binding)
                    continue
                }
            }
            // Otherwise not reserved (definite problem) or unknown: the same
            // token goes with every retry of this request.
            return outcome
        }
    }

    private suspend fun exchange(request: ProviderRequest, formationId: FormationId, token: String?): ProviderOutcome {
        val body = Octets(request.body)
        return try {
            val result: CircleStatusResult = when (request.operation) {
                ProviderOperation.PROVISION -> client.provisionCircle(formationId, body, credential, token)
                ProviderOperation.ACTIVATE -> client.confirmActivation(formationId, body, credential, token)
                ProviderOperation.ABORT -> client.abortFormation(formationId, body, credential)
            }
            ProviderOutcome.Status(result.httpStatus.toUShort(), status(result.status))
        } catch (e: CirclePostException.ProblemResponse) {
            ProviderOutcome.Problem(e.problem.status.toUShort(), e.problem.code, e.retryAfterSeconds)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            ProviderOutcome.Unknown(e.toString())
        }
    }

    internal companion object {
        fun status(s: WireCircleStatus): ProviderCircleStatus = ProviderCircleStatus(
            circleId = s.circleId.text,
            formationId = s.formationId.text,
            rosterCommitment = Base64Url.encode(s.rosterCommitment),
            rosterSize = s.rosterSize.toULong(),
            confirmationsReceived = s.confirmationsReceived.toULong(),
            expiresAt = s.expiresAt.toULong(),
            state = s.state.rawValue,
            formationOutcome = s.formationOutcome.rawValue,
        )
    }
}
