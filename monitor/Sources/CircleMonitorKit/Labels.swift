import Foundation

/// German display texts for the monitor. Raw protocol values stay visible
/// where they are the precise name (problem codes).
public enum Labels {
    public static func operation(_ raw: String?) -> String {
        switch raw {
        case "discovery": "Discovery"
        case "provision": "Provision"
        case "activate": "Aktivierung"
        case "abort": "Formation abbrechen"
        case "head": "Head lesen"
        case "fetch": "Pull"
        case "append": "Append"
        case "leave": "Leave"
        case "rotation-register": "Schlüsselrotation"
        case "rotation-confirm": "Rotation bestätigen"
        case "push-register", "push-unregister": "Push (nicht angeboten)"
        case nil: "—"
        case let other?: other
        }
    }

    public static func circleState(_ raw: String) -> String {
        switch raw {
        case "pending": "In Bildung"
        case "active": "Aktiv"
        case "closed": "Geschlossen"
        default: raw
        }
    }

    public static func formationOutcome(_ raw: String) -> String {
        switch raw {
        case "pending": "offen"
        case "activated": "aktiviert"
        case "aborted": "abgebrochen"
        case "expired": "abgelaufen"
        default: raw
        }
    }

    public static func memberState(_ raw: String) -> String {
        switch raw {
        case "pending": "Ausstehend"
        case "active": "Aktiv"
        case "departed": "Ausgetreten"
        default: raw
        }
    }

    /// The problem code without its `cda.` prefix.
    public static func problem(_ code: String?) -> String {
        guard let code else { return "" }
        return code.hasPrefix("cda.") ? String(code.dropFirst(4)) : code
    }

    /// The first characters of a 22-character CDA identifier.
    public static func shortID(_ id: String?, length: Int = 8) -> String {
        guard let id else { return "—" }
        return id.count > length ? String(id.prefix(length)) + "…" : id
    }

    public static func bytes(_ n: Int64) -> String {
        switch n {
        case ..<1024: "\(n) B"
        case ..<(1024 * 1024): String(format: "%.1f KiB", Double(n) / 1024)
        default: String(format: "%.1f MiB", Double(n) / 1_048_576)
        }
    }

    /// A UTC second as local wall time, with the date when it is not today.
    public static func time(_ seconds: Int64, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let date = Date(timeIntervalSince1970: TimeInterval(seconds))
        let c = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
        let clock = String(format: "%02d:%02d:%02d", c.hour ?? 0, c.minute ?? 0, c.second ?? 0)
        if calendar.isDate(date, inSameDayAs: now) { return clock }
        return String(format: "%02d.%02d.%04d ", c.day ?? 0, c.month ?? 0, c.year ?? 0) + clock
    }

    /// A clock offset such as "+1 h 30 min".
    public static func offset(_ seconds: Int64) -> String {
        guard seconds > 0 else { return "keiner" }
        var rest = seconds
        var parts: [String] = []
        for (unit, size) in [("d", Int64(86400)), ("h", 3600), ("min", 60), ("s", 1)] where rest >= size {
            parts.append("\(rest / size) \(unit)")
            rest %= size
        }
        return "+" + parts.joined(separator: " ")
    }
}
