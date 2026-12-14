// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import SwiftUI
import UIKit

/// Searches images in all sources the server offers, like the web app: one
/// request per source, results as they arrive, each source's state shown
/// next to its icon.
struct ImageSearchView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let item: ItemInfo

    @State private var query: String
    @State private var sources: [Source] = []
    @State private var states: [String: SourceState] = [:]
    @State private var candidates: [Candidate] = []
    @State private var generation = 0
    @State private var importing = false

    struct Source: Decodable, Hashable {
        let id: String
        let name: String
    }

    struct Candidate: Decodable, Hashable {
        let token: String
        let key: String
        let title: String
        let subtitle: String?
        let source: String
    }

    struct Status: Decodable {
        let status: String
    }

    struct Result: Decodable {
        let candidates: [Candidate]
        let sources: [Status]
    }

    enum SourceState: Equatable {
        case searching, found(Int), busy, failed
    }

    init(item: ItemInfo) {
        self.item = item
        _query = State(initialValue: item.name)
    }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    HStack(spacing: 16) {
                        ForEach(sources, id: \.id) { s in
                            SourceBadge(source: s, state: states[s.id] ?? .searching)
                        }
                    }
                    .padding(.vertical, 4)
                }
                if candidates.isEmpty, !states.isEmpty, !states.values.contains(.searching) {
                    Text("No images found.").foregroundStyle(.secondary)
                }
                Section {
                    ForEach(candidates, id: \.key) { c in
                        Button {
                            pick(c)
                        } label: {
                            HStack(spacing: 12) {
                                RemoteImage(path: "/api/v1/image-search/\(c.token)/thumb")
                                    .frame(width: 72, height: 72)
                                    .clipShape(RoundedRectangle(cornerRadius: 8))
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(c.title).lineLimit(2)
                                    if let sub = c.subtitle {
                                        Text(sub).font(.footnote).foregroundStyle(.secondary).lineLimit(2)
                                    }
                                    Text(c.source).font(.caption).foregroundStyle(.secondary)
                                }
                            }
                        }
                        .buttonStyle(.plain)
                        .disabled(importing)
                    }
                }
            }
            .overlay { if importing { ProgressView() } }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always))
            .onSubmit(of: .search) { Task { await search() } }
            .navigationTitle("Search image")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
            .task { await search() }
        }
    }

    private var server: Server? {
        model.session.map { Server(session: $0) }
    }

    private func search() async {
        guard let server, !query.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        generation += 1
        let current = generation
        if sources.isEmpty {
            guard let data = try? await server.get("/api/v1/image-sources"),
                  let list = try? JSONDecoder().decode([Source].self, from: data)
            else {
                model.error = APIError.network.message
                return
            }
            sources = list
        }
        candidates = []
        states = Dictionary(uniqueKeysWithValues: sources.map { ($0.id, .searching) })
        let q = query.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? ""
        for source in sources {
            // Each source on its own, so a slow one does not hold back the
            // others.
            Task {
                let path = "/api/v1/image-search?q=\(q)&lang=\(sourceLanguage)&source=\(source.id)"
                var result: Result?
                if let data = try? await server.get(path) {
                    result = try? JSONDecoder().decode(Result.self, from: data)
                }
                guard current == generation else { return }
                guard let result else {
                    states[source.id] = .failed
                    return
                }
                switch result.sources.first?.status {
                case "busy": states[source.id] = .busy
                case "failed": states[source.id] = .failed
                default: states[source.id] = .found(result.candidates.count)
                }
                merge(result.candidates)
            }
        }
    }

    /// Adds results, keeping the better ranked source for the same image.
    private func merge(_ found: [Candidate]) {
        let rank = { (c: Candidate) in sources.firstIndex { $0.name == c.source } ?? Int.max }
        for c in found {
            if let i = candidates.firstIndex(where: { $0.key == c.key }) {
                if rank(c) < rank(candidates[i]) { candidates[i] = c }
            } else {
                candidates.append(c)
            }
        }
        candidates.sort { rank($0) < rank($1) }
    }

    private func pick(_ c: Candidate) {
        guard let server else { return }
        importing = true
        Task {
            defer { importing = false }
            do {
                var r = server.request("/api/v1/image-search/\(c.token)?lang=\(sourceLanguage)")
                r.httpMethod = "POST"
                let data = try await server.send(r)
                let imported = try JSONDecoder().decode(Imported.self, from: data)
                model.change {
                    try model.core.setImage(item: item.id, image: imported.id)
                    // Product images also tell barcode and details.
                    if item.barcode == nil, let b = imported.barcode {
                        try model.core.setBarcode(item: item.id, barcode: b)
                    }
                    if item.details.isEmpty, let d = imported.details {
                        try model.core.setDetails(item: item.id, details: d)
                    }
                }
                dismiss()
            } catch let e as APIError {
                model.error = e.message
            } catch {
                model.error = error.localizedDescription
            }
        }
    }
}

struct SourceBadge: View {
    let source: ImageSearchView.Source
    let state: ImageSearchView.SourceState

    var body: some View {
        HStack(spacing: 4) {
            RemoteImage(path: "/api/v1/image-sources/\(source.id)/icon", placeholder: String(source.name.prefix(1)))
                .frame(width: 18, height: 18)
                .clipShape(RoundedRectangle(cornerRadius: 3))
                .opacity(state == .searching ? 0.5 : 1)
            switch state {
            case .searching: ProgressView().controlSize(.mini)
            case let .found(n): Text("\(n)").font(.caption)
            case .busy: Text("!").font(.caption).foregroundStyle(.red)
            case .failed: Text("×").font(.caption).foregroundStyle(.red)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: "\(source.name)"))
    }
}

/// An image from the server, loaded with the session's token.
struct RemoteImage: View {
    @Environment(AppModel.self) private var model
    let path: String
    var placeholder: String = ""
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            Rectangle().fill(Color(.secondarySystemFill))
            if let image {
                Image(uiImage: image).resizable().scaledToFill()
            } else if !placeholder.isEmpty {
                Text(placeholder).font(.caption2).foregroundStyle(.secondary)
            }
        }
        .task(id: path) {
            image = await ImageLoader.load(path, session: model.session)
        }
    }
}
