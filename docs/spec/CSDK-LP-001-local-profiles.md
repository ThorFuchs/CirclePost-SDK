# CSDK-LP-001 — Local profiles

**Status:** ACCEPTED for the SDK (owner decision 2026-12-11)
**Scope:** Circle SDK (Swift, Kotlin, Rust core) and applications built on it. This is a client-side contract. It does not change CirclePost, the provider, any wire format or any CP-FP-001 transcript.
**Related:** CP-0001 §1.2 (identity boundaries), CP-FP-001, CP-PT-001, CDA erratum E01 (in force 2026-12-11).

The key words MUST, MUST NOT, SHOULD, SHOULD NOT and MAY are to be interpreted as in RFC 2119 and RFC 8174.

## 1. Purpose

Circle has no global user identity. Every membership already has its own Circle-scoped MemberID, CirclePost authorization key and MLS credential (CP-0001 §1.2, §5). An application still needs a local answer to two questions: which memberships belong together on this device, and how several people or personas can share one operating-system account.

A **local profile** is that answer. It is a local container, not an identity.

## 2. Definition

A local profile is a set of local state, owned by exactly one operating-system account, consisting of:

1. a **ProfileID**: 16 octets from a CSPRNG, encoded as canonical unpadded base64url (22 characters);
2. a **profile directory**, which holds the engine state (formation, MLS, session) and the application's message store for every membership of the profile;
3. a **key namespace**, which holds every private key of every membership of the profile (CirclePost authorization keys and any other key the platform keeps outside the engine database);
4. **profile metadata**: a display name, which is the default label offered when the profile creates or joins a Circle, and a creation time.

A **membership** is one Circle membership as defined by CP-0001 and CP-FP-001, including a formation attempt that has not completed.

## 3. Requirements

### 3.1 Identifiers and the wire

- **LP-1:** A ProfileID MUST NOT appear in any CirclePost request, any CP-FP-001 record, envelope, QR text or code-pairing message, any MLS message, any Push registration, or any carrier announcement.
- **LP-2:** The profile display name is a local default only. It MUST NOT be sent anywhere except as the label the user confirms for one specific Circle. Labels remain Circle-scoped and unauthenticated as in CP-FP-001.
- **LP-3:** A profile MUST NOT introduce key material shared across memberships. Every membership keeps its own independently generated keys as CP-FP-001 §1 requires.

### 3.2 Ownership and isolation

- **LP-4:** Every membership belongs to exactly one profile for its whole local lifetime. Moving a membership between profiles is not defined by this document. It is a backup/restore question under CP-BR-001.
- **LP-5:** Profiles MUST NOT share secrets, engine state, message stores or key-namespace entries. One profile's code paths MUST NOT read another profile's directory or key namespace.
- **LP-6:** The key namespace MUST be derived from the ProfileID, not from the display name. Examples: Keychain service `org.circle.chat.<ProfileID>`, or a key file inside the profile directory.
- **LP-7:** Profile directories and key files MUST be readable only by the owning operating-system account (e.g. directory mode 0700 and file mode 0600 on POSIX).

### 3.3 Concurrency

- **LP-8:** A profile has exactly one writer. An implementation MUST hold an exclusive lock on the profile (for example an advisory `flock` on `<profile directory>/lock`) for as long as any process uses the profile's engine or store. A second attempt to open the same profile MUST fail with a distinct "profile in use" error. It MUST NOT wait silently and MUST NOT open read-write without the lock.
- **LP-9:** Different profiles of the same operating-system account MAY be open at the same time, in one process or in several.
- **LP-10:** The lock MUST be released by the operating system when the holding process ends, so that a crash never leaves a profile permanently locked. Stale lock files without a held lock MUST NOT block opening.

### 3.4 Lifecycle

- **LP-11:** Creating a profile generates a fresh ProfileID and creates its directory and key namespace. No membership exists yet.
- **LP-12:** Deleting a profile deletes its directory and every entry of its key namespace. Before deleting, an implementation MUST show the user which memberships are still active or forming. Deletion does not leave a Circle at the provider. An implementation SHOULD offer to leave active Circles first (CP-CL-001).
- **LP-13:** Renaming a profile changes only its display name. Labels already confirmed in existing Circles do not change.
- **LP-14:** A platform that allows only one profile (for example the first iOS version) uses one profile with a fixed local name. It MUST still store its state in a profile directory and key namespace, so that later versions can add profiles without migration of key names.

### 3.5 What a profile does not provide

- **LP-15:** A profile is not authentication of a human, not an account and not a protocol identity. The SDK MUST NOT present a profile as proof of who a person is.
- **LP-16:** Profiles do not provide unlinkability. Two profiles on one device can share a network address, a native Push token and an app installation. A provider or network observer that sees memberships of both can correlate them. CP-0001 §7.7 already states this for one installation. Applications MUST NOT claim that separate profiles are anonymous or unlinkable towards a provider.
- **LP-17:** Profile separation is protection against mistakes and for convenience (separate personas, test identities on one machine). It is not a security boundary against another process of the same operating-system account. Protection against that is the operating system's job.

## 4. Platform mapping (informative)

| Platform | Profile directory | Key namespace | Several profiles in parallel |
|---|---|---|---|
| iOS | app container, `Profiles/<ProfileID>/` with data protection | Keychain, service `org.circle.chat.<ProfileID>` | one profile at first (LP-14) |
| macOS | `~/Library/Application Support/CircleChat/Profiles/<ProfileID>/` | data-protection Keychain (needs a signed app), service per LP-6 | one process, one window per profile |
| Linux | `$XDG_DATA_HOME/circle-chat/profiles/<ProfileID>/` (default `~/.local/share/...`) | key file 0600 in the profile directory, optionally passphrase-encrypted | one process per profile (`--profile <name or ID>`) |
| Android | app files directory, `profiles/<ProfileID>/` | Android Keystore aliases prefixed with the ProfileID | one profile at first (LP-14) |

A profile registry (`profiles.json` next to the profile directories) lists ProfileID, display name and creation time. It holds no secrets and no membership data.

## 5. Conformance and evidence

This document is implemented by the SDK and checked by its tests: lock exclusivity (LP-8, LP-10), no ProfileID on the wire (LP-1, checked by inspecting every outbound request and envelope in the interop harness) and isolation (LP-5). These are SDK unit and interop tests. They are not CirclePost catalogue cases and they do not change any CirclePost catalogue status.
