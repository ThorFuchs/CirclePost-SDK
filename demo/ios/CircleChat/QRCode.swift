// Showing and reading the pairing QR codes (CDA-FP-001 §3.4). The trust root
// is the direct, mutual scan between the two people's devices. The
// simulator has no camera: there, and only in development builds, the QR
// text can be copied and pasted through the Mac's shared pasteboard. That is
// a development shortcut, not equivalent to direct scanning.
import CoreImage.CIFilterBuiltins
import SwiftUI
import UIKit
import VisionKit

struct QRCodeView: View {
    let text: String

    var body: some View {
        VStack(spacing: 12) {
            if let image = Self.image(text) {
                Image(uiImage: image)
                    .interpolation(.none)
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: 280, maxHeight: 280)
                    .accessibilityLabel("Paarungs-QR-Code")
                    #if DEBUG
                    .accessibilityIdentifier("qr")
                    .accessibilityValue(text)
                    #endif
            }
            #if DEBUG
            Button {
                UIPasteboard.general.string = text
            } label: {
                Label("QR-Text kopieren (Entwicklung)", systemImage: "doc.on.doc")
            }
            .font(.footnote)
            #endif
        }
    }

    static func image(_ text: String) -> UIImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)),
              let cg = CIContext().createCGImage(output, from: output.extent) else { return nil }
        return UIImage(cgImage: cg)
    }
}

/// Reads one `CIR1:` QR code with the camera; in development builds without
/// a camera scanner, offers to paste the text instead.
struct QRScanner: View {
    let onText: (String) -> Void
    @State private var pasted = ""

    var body: some View {
        VStack(spacing: 16) {
            if DataScannerViewController.isSupported && DataScannerViewController.isAvailable {
                CameraScanner(onText: onText)
                    .frame(height: 320)
                    .clipShape(RoundedRectangle(cornerRadius: 16))
                Text("Richte die Kamera auf den QR-Code auf dem anderen Gerät.")
                    .font(.footnote).foregroundStyle(.secondary)
            } else {
                #if DEBUG
                Text("Keine Kamera verfügbar. Nur zur Entwicklung: QR-Text des anderen Geräts einfügen. Das ersetzt nicht das direkte Scannen.")
                    .font(.footnote).foregroundStyle(.orange)
                TextField("CIR1:…", text: $pasted, axis: .vertical)
                    .accessibilityIdentifier("qr-text")
                    .textFieldStyle(.roundedBorder)
                    .font(.system(.footnote, design: .monospaced))
                    .lineLimit(3...6)
                HStack {
                    Button("Einfügen") { pasted = UIPasteboard.general.string ?? "" }
                    Spacer()
                    Button("Übernehmen") { onText(pasted.trimmingCharacters(in: .whitespacesAndNewlines)) }
                        .accessibilityIdentifier("qr-apply")
                        .buttonStyle(.borderedProminent)
                        .disabled(!pasted.hasPrefix("CIR1:"))
                }
                #else
                Text("Dieses Gerät kann keine QR-Codes scannen.").foregroundStyle(.secondary)
                #endif
            }
        }
    }
}

private struct CameraScanner: UIViewControllerRepresentable {
    let onText: (String) -> Void

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])], qualityLevel: .balanced,
            recognizesMultipleItems: false, isHighFrameRateTrackingEnabled: false, isHighlightingEnabled: true)
        scanner.delegate = context.coordinator
        try? scanner.startScanning()
        return scanner
    }

    func updateUIViewController(_ controller: DataScannerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(onText: onText) }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let onText: (String) -> Void
        private var done = false
        init(onText: @escaping (String) -> Void) { self.onText = onText }

        func dataScanner(_ scanner: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
            for case let .barcode(code) in items {
                guard !done, let text = code.payloadStringValue, text.hasPrefix("CIR1:") else { continue }
                done = true
                scanner.stopScanning()
                onText(text)
            }
        }
    }
}
