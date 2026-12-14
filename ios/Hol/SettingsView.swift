// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import SwiftUI

/// Lists, categories and stores, as in the web app's settings.
struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                NamedSection(
                    title: "Lists",
                    items: model.lists,
                    create: { name in try model.core.createList(name: name) },
                    rename: { id, name in try model.core.renameList(list: id, name: name) },
                    delete: { id in try model.core.deleteList(list: id) },
                    deleteQuestion: "Delete the list and its entries?"
                )
                NamedSection(
                    title: "Categories",
                    items: model.categories,
                    create: { name in try model.core.createCategory(name: name) },
                    rename: { id, name in try model.core.renameCategory(category: id, name: name) },
                    delete: { id in try model.core.deleteCategory(category: id) },
                    deleteQuestion: "Delete the category? Its items keep existing."
                )
                NamedSection(
                    title: "Stores",
                    items: model.stores,
                    create: { name in try model.core.createStore(name: name) },
                    rename: { id, name in try model.core.renameStore(store: id, name: name) },
                    delete: { id in try model.core.deleteStore(store: id) },
                    deleteQuestion: "Delete the store?",
                    detail: { store in AnyView(StoreOrderView(store: store)) }
                )
                Section("Account") {
                    if let server = model.session?.server.absoluteString {
                        LabeledContent("Server", value: server)
                    }
                    Button("Sign out", role: .destructive) {
                        dismiss()
                        model.signOut()
                    }
                }
                Section {
                    NavigationLink("Image credits") { CreditsView() }
                    LabeledContent("Version", value: Bundle.main.version)
                    Link("Source code (AGPL-3.0)", destination: URL(string: "https://github.com/jkorinth/hol")!)
                }
            }
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }
}

extension Bundle {
    var version: String {
        let v = infoDictionary?["CFBundleShortVersionString"] as? String ?? "?"
        let b = infoDictionary?["CFBundleVersion"] as? String ?? "?"
        return "\(v) (\(b))"
    }
}

/// Named things with create, rename (tap) and delete (swipe).
struct NamedSection: View {
    @Environment(AppModel.self) private var model
    let title: LocalizedStringKey
    let items: [Named]
    let create: (String) throws -> String
    let rename: (String, String) throws -> Void
    let delete: (String) throws -> Void
    let deleteQuestion: LocalizedStringKey
    var detail: ((Named) -> AnyView)?

    @State private var editing: Named?
    @State private var adding = false
    @State private var name = ""
    @State private var deleting: Named?

    var body: some View {
        Section(title) {
            ForEach(items, id: \.id) { item in
                if let detail {
                    NavigationLink(item.name) { detail(item) }
                        .swipeActions { swipes(item) }
                } else {
                    Button(item.name) {
                        name = item.name
                        editing = item
                    }
                    .foregroundStyle(.primary)
                    .swipeActions { swipes(item) }
                }
            }
            Button {
                name = ""
                adding = true
            } label: {
                Label("Add", systemImage: "plus")
            }
        }
        .alert("Name", isPresented: $adding) {
            TextField("Name", text: $name)
            Button("Add") { _ = model.create { try create(name) } }
            Button("Cancel", role: .cancel) {}
        }
        .alert("Rename", isPresented: Binding(get: { editing != nil }, set: { if !$0 { editing = nil } })) {
            TextField("Name", text: $name)
            Button("Save") {
                if let item = editing { model.change { try rename(item.id, name) } }
            }
            Button("Cancel", role: .cancel) {}
        }
        .confirmationDialog(
            deleteQuestion,
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
            titleVisibility: .visible
        ) {
            Button("Delete", role: .destructive) {
                if let item = deleting { model.change { try delete(item.id) } }
            }
        }
    }

    @ViewBuilder
    private func swipes(_ item: Named) -> some View {
        Button("Delete", role: .destructive) { deleting = item }
        Button("Rename") {
            name = item.name
            editing = item
        }
    }
}

/// The order in which a store's categories are walked through.
struct StoreOrderView: View {
    @Environment(AppModel.self) private var model
    let store: Named
    @State private var renaming = false
    @State private var name = ""

    private var stops: [Stop] {
        // Read `categories` and `stores` so the view refreshes with them.
        _ = (model.categories, model.stores)
        return (try? model.core.storeOrder(store: store.id)) ?? []
    }

    var body: some View {
        List {
            Section {
                ForEach(stops, id: \.id) { stop in
                    Text(stop.name)
                        .foregroundStyle(stop.placed ? .primary : .secondary)
                }
                .onMove { from, to in
                    var ids = stops.map(\.id)
                    ids.move(fromOffsets: from, toOffset: to)
                    model.change { try model.core.setStoreOrder(store: store.id, order: ids) }
                }
            } footer: {
                Text("Drag the categories into the order you walk through the store.")
            }
        }
        .environment(\.editMode, .constant(.active))
        .navigationTitle(model.stores.first { $0.id == store.id }?.name ?? store.name)
        .toolbar {
            Button("Rename") {
                name = store.name
                renaming = true
            }
        }
        .alert("Rename", isPresented: $renaming) {
            TextField("Name", text: $name)
            Button("Save") { model.change { try model.core.renameStore(store: store.id, name: name) } }
            Button("Cancel", role: .cancel) {}
        }
    }
}
