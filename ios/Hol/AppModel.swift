// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import Foundation
import Observation

enum Status {
    case connecting, online, offline
}

/// Everything the views show. All data operations go through `Core`.
@MainActor
@Observable
final class AppModel {
    let core = Core()
    private(set) var session: Session?
    private(set) var lists: [Named] = []
    private(set) var stores: [Named] = []
    private(set) var categories: [Named] = []
    private(set) var shopping: Shopping?
    var status: Status = .connecting
    var error: String?
    /// Unconfirmed changes.
    private(set) var pending: UInt32 = 0

    var list: String? {
        didSet { UserDefaults.standard.set(list, forKey: "hol.list"); refresh() }
    }
    var store: String? {
        didSet { UserDefaults.standard.set(store, forKey: "hol.store"); refresh() }
    }
    /// Hide items whose preferred store is another one.
    var onlyStore = false {
        didSet { UserDefaults.standard.set(onlyStore, forKey: "hol.onlyStore"); refresh() }
    }

    @ObservationIgnored private var sync: Sync?

    init() {
        list = UserDefaults.standard.string(forKey: "hol.list")
        store = UserDefaults.standard.string(forKey: "hol.store")
        onlyStore = UserDefaults.standard.bool(forKey: "hol.onlyStore")
        #if DEBUG
            if CommandLine.arguments.contains("-demo") {
                loadDemo()
                return
            }
        #endif
        if let s = Session.restore() {
            start(s)
        }
    }

    func signIn(_ s: Session) {
        s.save()
        start(s)
    }

    func signOut() {
        sync?.stop()
        if let s = session {
            // Revoke the token on the server; fine if that fails.
            Task.detached {
                var r = Server(session: s).request("/api/v1/logout")
                r.httpMethod = "POST"
                _ = try? await Server(session: s).send(r)
            }
        }
        Session.clear()
        session = nil
        sync = nil
    }

    private func start(_ s: Session) {
        session = s
        let sync = Sync(model: self, server: Server(session: s))
        self.sync = sync
        sync.start()
    }

    /// Rebuilds the views from the core.
    func refresh() {
        lists = core.lists()
        stores = core.stores()
        categories = core.categories()
        pending = core.pending()
        if list == nil || !lists.contains(where: { $0.id == list }) {
            if let first = lists.first?.id {
                list = first // refreshes again
                return
            }
        }
        if let s = store, !stores.contains(where: { $0.id == s }) {
            store = nil
            return
        }
        shopping = list.flatMap { try? core.shopping(list: $0, store: store, onlyStore: onlyStore) }
    }

    /// Runs a change, shows it at once and sends it.
    func change(_ action: () throws -> Void) {
        do {
            try action()
        } catch {
            self.error = error.localizedDescription
        }
        refresh()
        sync?.flush()
    }

    /// Runs a change that returns a value, e.g. a new ID.
    func create(_ action: () throws -> String) -> String? {
        var id: String?
        change { id = try action() }
        return id
    }

    func toggle(_ row: Row) {
        change { try core.toggle(entry: row.id) }
    }

    func remove(_ row: Row) {
        remove(entry: row.id)
    }

    func remove(entry: String) {
        change { try core.remove(entry: entry) }
    }

    func suggestions(_ query: String) -> [Suggestion] {
        guard let list, !query.trimmingCharacters(in: .whitespaces).isEmpty else { return [] }
        return (try? core.suggest(list: list, query: query)) ?? []
    }

    func add(_ suggestion: Suggestion) {
        guard let list else { return }
        change { _ = try core.add(list: list, item: suggestion.item) }
    }

    /// Adds the best match for `name`, or a new item.
    func add(name: String) {
        guard let list else { return }
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        if let best = suggestions(name).first(where: {
            $0.name.compare(name, options: [.caseInsensitive, .diacriticInsensitive]) == .orderedSame
        }) {
            add(best)
        } else {
            change { _ = try core.create(list: list, name: name) }
        }
    }

    #if DEBUG
        /// Sample data without a server, for screenshots.
        private func loadDemo() {
            guard let url = Bundle.main.url(forResource: "demo", withExtension: "json"),
                  let json = try? String(contentsOf: url, encoding: .utf8)
            else { return }
            try? core.load(snapshot: json)
            session = Session(server: URL(string: "http://localhost")!, token: "")
            status = .online
            store = core.stores().first?.id
            list = core.lists().first { $0.name == "Wochenliste" }?.id
            refresh()
        }
    #endif
}
