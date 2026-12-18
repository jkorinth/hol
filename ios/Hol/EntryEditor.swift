// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import PhotosUI
import SwiftUI
import UIKit

/// Edits an entry and its item. Changes are applied when closing with
/// "Done"; only changed fields become ops.
struct EntryEditor: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let original: EntryInfo

    @State private var name: String
    @State private var details: String
    @State private var category: String?
    @State private var store: String?
    @State private var barcode: String
    @State private var amount: String
    @State private var unit: String
    @State private var note: String
    @State private var confirmDelete = false
    @State private var image: String?
    @State private var credit: ImageSource?
    @State private var photo: PhotosPickerItem?
    @State private var camera = false
    @State private var searching = false
    @State private var uploading = false

    static let units = ["piece", "pack", "gram", "kilogram", "milliliter", "liter"]

    init(entry: EntryInfo) {
        original = entry
        _name = State(initialValue: entry.item.name)
        _details = State(initialValue: entry.item.details)
        _category = State(initialValue: entry.item.category)
        _store = State(initialValue: entry.item.store)
        _barcode = State(initialValue: entry.item.barcode ?? "")
        _amount = State(initialValue: entry.quantity.map {
            $0.amount.formatted(.number.precision(.fractionLength(0 ... 3)).grouping(.never))
        } ?? "")
        _unit = State(initialValue: entry.quantity?.unit ?? "piece")
        _note = State(initialValue: entry.note)
        _image = State(initialValue: entry.item.image)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Item") {
                    TextField("Name", text: $name)
                    TextField("Details", text: $details, prompt: Text("e.g. brand, variety"))
                    Picker("Category", selection: $category) {
                        Text("None").tag(String?.none)
                        ForEach(model.categories, id: \.id) { c in
                            Text(c.name).tag(Optional(c.id))
                        }
                    }
                    Picker("Usual store", selection: $store) {
                        Text("Any store").tag(String?.none)
                        ForEach(model.stores, id: \.id) { s in
                            Text(s.name).tag(Optional(s.id))
                        }
                    }
                    TextField("Barcode", text: $barcode)
                        .keyboardType(.numberPad)
                }
                imageSection
                Section("On this list") {
                    HStack {
                        TextField("Quantity", text: $amount)
                            .keyboardType(.decimalPad)
                        Picker("Unit", selection: $unit) {
                            ForEach(Self.units, id: \.self) { u in
                                Text(unitLabel(u)).tag(u)
                            }
                        }
                        .labelsHidden()
                        .fixedSize()
                    }
                    TextField("Note", text: $note)
                }
                Section {
                    Button("Remove from list", role: .destructive) {
                        model.remove(entry: original.id)
                        dismiss()
                    }
                    Button("Delete item everywhere", role: .destructive) {
                        confirmDelete = true
                    }
                }
            }
            .navigationTitle(original.item.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        save()
                        dismiss()
                    }
                    .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            }
            .sheet(isPresented: $searching, onDismiss: reloadImage) {
                ImageSearchView(item: currentItem)
            }
            .fullScreenCover(isPresented: $camera) {
                CameraPicker { taken in
                    camera = false
                    if let taken { upload(taken) }
                }
                .ignoresSafeArea()
            }
            .onChange(of: photo) { _, picked in
                guard let picked else { return }
                photo = nil
                Task {
                    if let data = try? await picked.loadTransferable(type: Data.self),
                       let ui = UIImage(data: data)
                    {
                        upload(ui)
                    }
                }
            }
            .task(id: image) { await loadCredit() }
            .confirmationDialog(
                "Delete \(original.item.name) from all lists?",
                isPresented: $confirmDelete,
                titleVisibility: .visible
            ) {
                Button("Delete", role: .destructive) {
                    model.change { try model.core.deleteItem(item: original.item.id) }
                    dismiss()
                }
            }
        }
    }

    private var imageSection: some View {
        Section {
            if let image {
                RemoteImage(path: "/api/v1/images/\(image)")
                    .aspectRatio(1, contentMode: .fit)
                    .frame(maxWidth: .infinity)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .listRowInsets(EdgeInsets())
                if let credit {
                    CreditLine(source: credit)
                }
            }
            if uploading {
                ProgressView()
            }
            Button {
                searching = true
            } label: {
                Label("Search image", systemImage: "magnifyingglass")
            }
            PhotosPicker(selection: $photo, matching: .images) {
                Label("Choose photo", systemImage: "photo")
            }
            if UIImagePickerController.isSourceTypeAvailable(.camera) {
                Button {
                    camera = true
                } label: {
                    Label("Take photo", systemImage: "camera")
                }
            }
            if image != nil {
                Button("Remove image", role: .destructive) {
                    model.change { try model.core.setImage(item: original.item.id, image: nil) }
                    image = nil
                }
            }
        } header: {
            Text("Image")
        }
        .disabled(uploading)
    }

    /// The item as stored now, e.g. for the image search.
    private var currentItem: ItemInfo {
        (try? model.core.item(item: original.item.id)) ?? original.item
    }

    private func reloadImage() {
        image = currentItem.image
    }

    private func loadCredit() async {
        credit = nil
        guard let image, let session = model.session else { return }
        credit = try? await Server(session: session).imageSource(image)
    }

    private func upload(_ photo: UIImage) {
        guard let session = model.session else { return }
        uploading = true
        Task {
            defer { uploading = false }
            do {
                let id = try await Server(session: session).upload(photo)
                model.change { try model.core.setImage(item: original.item.id, image: id) }
                image = id
            } catch let e as APIError {
                model.error = e.message
            } catch {
                model.error = error.localizedDescription
            }
        }
    }

    private var quantity: Quantity? {
        let text = amount.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else { return nil }
        let value = Double(text.replacingOccurrences(of: ",", with: "."))
            ?? (try? Double(text, format: .number))
        return value.map { Quantity(amount: $0, unit: unit) }
    }

    private func save() {
        let item = original.item
        let id = item.id
        let core = model.core
        model.change {
            if name.trimmingCharacters(in: .whitespaces) != item.name {
                try core.setName(item: id, name: name)
            }
            if details.trimmingCharacters(in: .whitespaces) != item.details {
                try core.setDetails(item: id, details: details)
            }
            if category != item.category {
                try core.setCategory(item: id, category: category)
            }
            if store != item.store {
                try core.setPreferredStore(item: id, store: store)
            }
            let code = barcode.trimmingCharacters(in: .whitespaces)
            if code != (item.barcode ?? "") {
                try core.setBarcode(item: id, barcode: code.isEmpty ? nil : code)
            }
            if quantity != original.quantity {
                try core.setQuantity(entry: original.id, quantity: quantity)
            }
            if note.trimmingCharacters(in: .whitespaces) != original.note {
                try core.setNote(entry: original.id, note: note)
            }
        }
    }
}

func unitLabel(_ unit: String) -> String {
    switch unit {
    case "piece": return String(localized: "pcs")
    case "pack": return String(localized: "pack")
    case "gram": return "g"
    case "kilogram": return "kg"
    case "milliliter": return "ml"
    case "liter": return "l"
    default: return unit
    }
}
