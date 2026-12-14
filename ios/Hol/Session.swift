// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import Foundation
import Security

/// Server and device token. The token lives in the keychain, only on this
/// device; the server address in the user defaults.
struct Session: Equatable {
    let server: URL
    let token: String

    private static let serverKey = "hol.server"
    private static let account = "device-token"

    static func restore() -> Session? {
        guard let s = UserDefaults.standard.string(forKey: serverKey),
              let server = URL(string: s),
              let token = Keychain.read(account: account)
        else { return nil }
        return Session(server: server, token: token)
    }

    func save() {
        UserDefaults.standard.set(server.absoluteString, forKey: Self.serverKey)
        Keychain.write(token, account: Self.account)
    }

    static func clear() {
        Keychain.delete(account: account)
    }
}

enum Keychain {
    private static func query(_ account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "hol",
            kSecAttrAccount as String: account,
        ]
    }

    static func read(account: String) -> String? {
        var q = query(account)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess,
              let data = out as? Data
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    static func write(_ value: String, account: String) {
        delete(account: account)
        var q = query(account)
        q[kSecValueData as String] = Data(value.utf8)
        // Not in backups, not on other devices.
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        SecItemAdd(q as CFDictionary, nil)
    }

    static func delete(account: String) {
        SecItemDelete(query(account) as CFDictionary)
    }
}
