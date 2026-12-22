import CircleChatKit
import CirclePost
import SwiftUI

@MainActor
final class ChatModel: ObservableObject {
    @Published private(set) var messages: [ChatMessage] = []
    @Published private(set) var state: ChatState?
    @Published var error: String?
    private var chat: CircleChat?

    func attach(_ chat: CircleChat) async {
        self.chat = chat
        messages = (try? await chat.messages()) ?? messages
    }

    func refresh() async {
        guard let chat else { return }
        do { state = try await chat.refresh() } catch { self.error = String(describing: error) }
        messages = (try? await chat.messages()) ?? messages
    }

    func send(_ text: String) async {
        guard let chat else { return }
        do { try await chat.send(text) } catch { self.error = Self.describe(error) }
        messages = (try? await chat.messages()) ?? messages
        state = try? await chat.state()
    }

    func leave() async -> Bool {
        guard let chat else { return false }
        do {
            switch try await chat.leave() {
            case .left: await refresh(); return true
            case .pending: self.error = "Austritt noch nicht bestätigt – bitte erneut versuchen."
            }
        } catch { self.error = Self.describe(error) }
        return false
    }

    static func describe(_ error: Error) -> String {
        switch error {
        case CircleSessionError.closed: "Der Circle ist geschlossen."
        case CircleSessionError.leaving: "Austritt läuft."
        case let CircleSessionError.blocked(reason): "Blockiert: \(reason)"
        case ChatPayload.Error.tooLong: "Die Nachricht ist zu lang."
        default: String(describing: error)
        }
    }
}

struct ChatView: View {
    let record: CircleRecord
    @EnvironmentObject private var app: AppModel
    @StateObject private var model = ChatModel()
    @State private var draft = ""
    @State private var confirmLeave = false

    private var sorted: [ChatMessage] {
        model.messages.sorted { ($0.sequence ?? .max) < ($1.sequence ?? .max) }
    }
    private var closed: Bool { model.state?.closed == true || record.closed }

    var body: some View {
        VStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(sorted) { message in
                            Bubble(message: message, sender: message.sender.flatMap { record.labels[$0] } ?? "?")
                                .id(message.id)
                        }
                    }
                    .padding()
                }
                .onChange(of: model.messages.count) {
                    if let last = sorted.last { withAnimation { proxy.scrollTo(last.id, anchor: .bottom) } }
                }
            }
            // Also when the Circle is closed or blocked: it says why messages are missing.
            if model.state?.historyIncomplete == true {
                Label("Der Verlauf ist unvollständig. Fehlende Nachrichten lassen sich nicht mehr abrufen.", systemImage: "exclamationmark.triangle")
                    .font(.footnote).foregroundStyle(.orange).padding(8).frame(maxWidth: .infinity).background(.thinMaterial)
                    .accessibilityIdentifier("history-incomplete")
            }
            if closed {
                Label("Dieser Circle ist geschlossen. Der Verlauf bleibt auf diesem Gerät.", systemImage: "lock")
                    .font(.footnote).padding(8).frame(maxWidth: .infinity).background(.thinMaterial)
            } else if let blocked = model.state?.blocked {
                Label("Blockiert: \(blocked)", systemImage: "exclamationmark.triangle")
                    .font(.footnote).padding(8).frame(maxWidth: .infinity).background(.thinMaterial)
            } else {
                HStack {
                    TextField("Nachricht", text: $draft, axis: .vertical)
                        .accessibilityIdentifier("draft")
                        .textFieldStyle(.roundedBorder).lineLimit(1...4)
                    Button {
                        let text = draft
                        draft = ""
                        Task { await model.send(text) }
                    } label: { Image(systemName: "arrow.up.circle.fill").font(.title2) }
                        .accessibilityIdentifier("send")
                        .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .padding(8)
                .background(.bar)
            }
        }
        .navigationTitle(record.title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if !closed {
                Menu {
                    Button("Circle verlassen", role: .destructive) { confirmLeave = true }
                } label: { Image(systemName: "ellipsis.circle") }
            }
        }
        .confirmationDialog("Circle verlassen?", isPresented: $confirmLeave) {
            Button("Verlassen und schließen", role: .destructive) {
                Task { if await model.leave() { await app.markClosed(record) } }
            }
        } message: { Text("Wer einen Circle verlässt, schließt ihn für alle. Danach kann niemand mehr schreiben.") }
        .alert("Fehler", isPresented: Binding(get: { model.error != nil }, set: { if !$0 { model.error = nil } })) {
            Button("OK") { model.error = nil }
        } message: { Text(model.error ?? "") }
        .task {
            if let chat = await app.chat(record) { await model.attach(chat) }
            while !Task.isCancelled {
                await model.refresh()
                if model.state?.closed == true, !record.closed { await app.markClosed(record) }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }
}

private struct Bubble: View {
    let message: ChatMessage
    let sender: String

    var body: some View {
        HStack {
            if message.own { Spacer(minLength: 40) }
            VStack(alignment: message.own ? .trailing : .leading, spacing: 2) {
                if !message.own { Text(sender).font(.caption).foregroundStyle(.secondary) }
                Text(message.kind == .text ? message.text : "Nicht unterstützte Nachricht")
                    .italic(message.kind != .text)
                    .padding(.horizontal, 12).padding(.vertical, 8)
                    .background(message.own ? Color.accentColor : Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 16))
                    .foregroundStyle(message.own ? .white : .primary)
                if message.own {
                    Text(delivery).font(.caption2).foregroundStyle(message.delivery == .failed ? .red : .secondary)
                }
            }
            if !message.own { Spacer(minLength: 40) }
        }
    }

    private var delivery: String {
        switch message.delivery {
        case .notSent: "noch nicht gesendet"
        case .sending: "wird gesendet …"
        case .stored: "gespeichert"
        case .failed: "nicht angenommen"
        }
    }
}
