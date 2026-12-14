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
        let view = try core.shopping(list: list.id, store: core.stores().first?.id)
        XCTAssertEqual(view.open.first?.category, "Obst & Gemüse")
        XCTAssertEqual(view.done.count, 2)

        let row = try XCTUnwrap(view.open.first?.rows.first)
        try core.toggle(entry: row.id)
        XCTAssertEqual(try core.shopping(list: list.id, store: nil).done.first?.id, row.id)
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

    func testQuantityFormat() {
        XCTAssertTrue(format(Quantity(amount: 1.5, unit: "liter")).hasSuffix(" l"))
    }
}
