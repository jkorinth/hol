// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import SwiftUI
import VisionKit

/// Scans a product barcode and adds the product to the list: a known item
/// directly, otherwise after looking it up in the product database and
/// confirming the name. The number can also be typed.
struct ScannerView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let list: String

    @State private var phase: Phase = .scanning
    @State private var typed = ""
    @State private var name = ""

    enum Phase: Equatable {
        case scanning
        case lookingUp(String)
        case found(String, Product?)

        static func == (a: Phase, b: Phase) -> Bool {
            switch (a, b) {
            case (.scanning, .scanning): return true
            case let (.lookingUp(x), .lookingUp(y)): return x == y
            case let (.found(x, _), .found(y, _)): return x == y
            default: return false
            }
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                switch phase {
                case .scanning:
                    if DataScannerViewController.isSupported && DataScannerViewController.isAvailable {
                        Section {
                            BarcodeScanner { code in found(code) }
                                .frame(height: 280)
                                .listRowInsets(EdgeInsets())
                        } footer: {
                            Text("Point the camera at the barcode.")
                        }
                    } else {
                        Section {
                            Text("The camera cannot scan here. Allow camera access in the Settings app, or type the number.")
                                .foregroundStyle(.secondary)
                        }
                    }
                    Section {
                        TextField("Barcode", text: $typed)
                            .keyboardType(.numberPad)
                        Button("Look up") { found(typed) }
                            .disabled(typed.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                case let .lookingUp(code):
                    Section {
                        HStack {
                            ProgressView()
                            Text("Looking up \(code)…")
                        }
                    }
                case let .found(code, product):
                    Section {
                        TextField("Name", text: $name)
                        if let p = product, !p.details.isEmpty {
                            LabeledContent("Details", value: p.details)
                        }
                        LabeledContent("Barcode", value: code)
                    } footer: {
                        if product == nil {
                            Text("The product database does not know this barcode. Name the item to remember it.")
                        }
                    }
                    Section {
                        Button("Add to list") { create(code, product) }
                            .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
            }
            .navigationTitle("Scan barcode")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
    }

    private func found(_ raw: String) {
        let code = raw.filter(\.isNumber)
        guard !code.isEmpty, phase == .scanning else { return }
        if let item = model.core.itemByBarcode(barcode: code) {
            model.change { _ = try model.core.add(list: list, item: item) }
            dismiss()
            return
        }
        guard let session = model.session else { return }
        phase = .lookingUp(code)
        Task {
            var product: Product?
            do {
                product = try await Server(session: session).lookup(code)
            } catch let e as APIError {
                model.error = e.message
            } catch {}
            name = product?.name ?? ""
            phase = .found(code, product)
        }
    }

    private func create(_ code: String, _ product: Product?) {
        var item: String?
        model.change {
            let entry = try model.core.create(list: list, name: name)
            let id = try model.core.entry(entry: entry).item.id
            try model.core.setBarcode(item: id, barcode: code)
            if let details = product?.details, !details.isEmpty {
                try model.core.setDetails(item: id, details: details)
            }
            item = id
        }
        if let item, product?.image == true, let session = model.session {
            let model = model
            Task {
                if let image = try? await Server(session: session).importProductImage(code) {
                    model.change { try model.core.setImage(item: item, image: image) }
                }
            }
        }
        dismiss()
    }
}

/// VisionKit's live scanner, for retail barcodes.
struct BarcodeScanner: UIViewControllerRepresentable {
    let found: (String) -> Void

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.ean13, .ean8, .upce])],
            qualityLevel: .balanced,
            isHighlightingEnabled: true
        )
        scanner.delegate = context.coordinator
        try? scanner.startScanning()
        return scanner
    }

    func updateUIViewController(_: DataScannerViewController, context _: Context) {}

    static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator _: Coordinator) {
        scanner.stopScanning()
    }

    func makeCoordinator() -> Coordinator { Coordinator(found: found) }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let found: (String) -> Void
        init(found: @escaping (String) -> Void) { self.found = found }

        func dataScanner(
            _: DataScannerViewController,
            didAdd items: [RecognizedItem],
            allItems _: [RecognizedItem]
        ) {
            for case let .barcode(code) in items {
                if let value = code.payloadStringValue {
                    found(value)
                    return
                }
            }
        }
    }
}
