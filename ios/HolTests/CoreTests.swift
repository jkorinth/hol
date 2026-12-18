// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

@testable import Hol
import XCTest

/// Checks that the Rust core links and behaves as the app expects.
final class CoreTests: XCTestCase {
    private func demoCore() throws -> Core {
        let url = try XCTUnwrap(Bundle.main.url(forResource: "demo", withExtension: "json"))
        let core = Core()
        try core.load(snapshot: String(contentsOf: url, encoding: .utf8))
        return core
    }

    func testShopping() throws {
        let core = try demoCore()
        let list = try XCTUnwrap(core.lists().first { $0.name == "Wochenliste" })
        let view = try core.shopping(list: list.id, store: core.stores().first?.id, onlyStore: false)
        XCTAssertEqual(view.open.first?.category, "Obst & Gemüse")
        XCTAssertEqual(view.done.count, 2)

        let row = try XCTUnwrap(view.open.first?.rows.first)
        try core.toggle(entry: row.id)
        XCTAssertEqual(try core.shopping(list: list.id, store: nil, onlyStore: false).done.first?.id, row.id)
        XCTAssertNotNil(core.nextBatch())
        XCTAssertEqual(core.pending(), 1)
    }

    func testAddAndSuggest() throws {
        let core = try demoCore()
        let list = try XCTUnwrap(core.lists().first).id
        _ = try core.create(list: list, name: "Hafermilch")
        XCTAssertEqual(try core.suggest(list: list, query: "hafer").first?.name, "Hafermilch")
        XCTAssertThrowsError(try core.create(list: list, name: " "))
    }

    func testEditing() throws {
        let core = try demoCore()
        let list = try core.createList(name: "Party")
        let entry = try core.create(list: list, name: "Chips")
        let item = try core.entry(entry: entry).item.id
        try core.setQuantity(entry: entry, quantity: Quantity(amount: 3, unit: "pack"))
        try core.setDetails(item: item, details: "paprika")
        let info = try core.entry(entry: entry)
        XCTAssertEqual(info.quantity?.unit, "pack")
        XCTAssertEqual(info.item.details, "paprika")
        let store = try XCTUnwrap(core.stores().first).id
        let order = try core.storeOrder(store: store).map(\.id)
        try core.setStoreOrder(store: store, order: order.reversed())
        XCTAssertEqual(try core.storeOrder(store: store).map(\.id), order.reversed())
    }

    func testCreditDecoding() throws {
        let json = """
        [{"image": "0190a1b2-0000-7000-8000-000000000001", "item": "Pastinake",
          "source": "Wikimedia Commons", "author": "Jane Doe", "license": "CC BY-SA 4.0",
          "license_url": "https://creativecommons.org/licenses/by-sa/4.0", "url": null,
          "restrictions": ["trademarked"]}]
        """
        let credits = try JSONDecoder().decode([Credit].self, from: Data(json.utf8))
        XCTAssertEqual(credits.first?.source.author, "Jane Doe")
        XCTAssertEqual(credits.first?.source.licenseUrl, "https://creativecommons.org/licenses/by-sa/4.0")
        XCTAssertEqual(credits.first?.item, "Pastinake")
    }

    func testQuantityFormat() {
        XCTAssertTrue(format(Quantity(amount: 1.5, unit: "liter")).hasSuffix(" l"))
    }
}
