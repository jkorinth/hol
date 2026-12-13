// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import SwiftUI

/// The list while shopping: tap puts an entry into the cart, tap again takes
/// it out. The search field adds items.
struct ShoppingView: View {
    @Environment(AppModel.self) private var model
    @State private var query = ""

    var body: some View {
        NavigationStack {
            List {
                if let s = model.shopping {
                    if s.open.isEmpty && s.done.isEmpty {
                        Text("The list is empty. Add items with the search field.")
                            .foregroundStyle(.secondary)
                    }
                    ForEach(s.open, id: \.category) { aisle in
                        Section(aisle.category ?? String(localized: "Other")) {
                            ForEach(aisle.rows, id: \.id) { row in
                                EntryRow(row: row, done: false)
                            }
                        }
                    }
                    if !s.done.isEmpty {
                        Section("In the cart") {
                            ForEach(s.done, id: \.id) { row in
                                EntryRow(row: row, done: true)
                            }
                        }
                    }
                } else if model.lists.isEmpty && model.status == .online {
                    Text("No lists yet. Create one in the web app.")
                        .foregroundStyle(.secondary)
                }
            }
            .listStyle(.insetGrouped)
            .animation(.default, value: model.shopping)
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always),
                        prompt: Text("Add item"))
            .searchSuggestions {
                ForEach(model.suggestions(query), id: \.item) { s in
                    Button {
                        model.add(s)
                        query = ""
                    } label: {
                        HStack {
                            Text(s.name)
                            Spacer()
                            if s.onList {
                                Image(systemName: "checkmark").foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
            .onSubmit(of: .search) {
                model.add(name: query)
                query = ""
            }
            .navigationTitle(model.lists.first { $0.id == model.list }?.name ?? "hol")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { toolbar }
            .alert("Error", isPresented: Binding(
                get: { model.error != nil },
                set: { if !$0 { model.error = nil } }
            )) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(model.error ?? "")
            }
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) {
            StatusDot(status: model.status, pending: model.pending)
        }
        ToolbarItem(placement: .topBarTrailing) {
            Menu {
                @Bindable var model = model
                Picker("List", selection: $model.list) {
                    ForEach(model.lists, id: \.id) { l in
                        Text(l.name).tag(Optional(l.id))
                    }
                }
                Picker("Store", selection: $model.store) {
                    Text("Any store").tag(String?.none)
                    ForEach(model.stores, id: \.id) { s in
                        Text(s.name).tag(Optional(s.id))
                    }
                }
                Divider()
                Button("Sign out", role: .destructive) { model.signOut() }
            } label: {
                Image(systemName: "ellipsis.circle")
            }
            .accessibilityLabel("Menu")
        }
    }
}

struct EntryRow: View {
    @Environment(AppModel.self) private var model
    let row: Row
    let done: Bool

    var body: some View {
        Button {
            model.toggle(row)
        } label: {
            HStack(spacing: 12) {
                Thumbnail(image: row.image, name: row.name)
                VStack(alignment: .leading, spacing: 2) {
                    Text(row.name)
                        .strikethrough(done)
                        .foregroundStyle(done ? .secondary : .primary)
                    let sub = subtitle
                    if !sub.isEmpty {
                        Text(sub).font(.footnote).foregroundStyle(.secondary)
                    }
                }
                Spacer()
                if let q = row.quantity {
                    Text(format(q)).foregroundStyle(.secondary).monospacedDigit()
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .swipeActions {
            Button("Remove", role: .destructive) { model.remove(row) }
        }
    }

    private var subtitle: String {
        [row.details, row.note].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

func format(_ q: Quantity) -> String {
    let amount = q.amount.formatted(.number.precision(.fractionLength(0 ... 2)))
    let unit: String
    switch q.unit {
    case "piece": unit = String(localized: "pcs")
    case "pack": unit = String(localized: "pack")
    case "gram": unit = "g"
    case "kilogram": unit = "kg"
    case "milliliter": unit = "ml"
    case "liter": unit = "l"
    default: unit = q.unit
    }
    return "\(amount) \(unit)"
}

struct StatusDot: View {
    let status: Status
    let pending: UInt32

    var body: some View {
        HStack(spacing: 4) {
            Circle().fill(color).frame(width: 8, height: 8)
            if pending > 0 {
                Text("\(pending)").font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
    }

    private var color: Color {
        switch status {
        case .online: return .green
        case .connecting: return .yellow
        case .offline: return .red
        }
    }

    private var label: Text {
        switch status {
        case .online: return Text("Online")
        case .connecting: return Text("Connecting")
        case .offline: return Text("Offline")
        }
    }
}
