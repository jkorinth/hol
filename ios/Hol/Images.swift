// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import Foundation
import UIKit

/// Language for external sources (product names, Wikipedia).
var sourceLanguage: String {
    let code = Locale.current.language.languageCode?.identifier ?? "en"
    return code.count == 2 ? code : "en"
}

/// Where an imported image comes from, for the credit line.
struct ImageSource: Decodable, Equatable {
    let source: String
    let author: String?
    let license: String?
    let licenseUrl: String?
    let url: String?
    let restrictions: [String]?

    enum CodingKeys: String, CodingKey {
        case source, author, license, url, restrictions
        case licenseUrl = "license_url"
    }
}

struct Credit: Decodable, Identifiable {
    let image: String
    let item: String
    let source: ImageSource

    var id: String { image }

    init(from decoder: Decoder) throws {
        enum Keys: String, CodingKey { case image, item }
        let c = try decoder.container(keyedBy: Keys.self)
        image = try c.decode(String.self, forKey: .image)
        item = try c.decode(String.self, forKey: .item)
        source = try ImageSource(from: decoder)
    }
}

struct Product: Decodable {
    let barcode: String
    let name: String?
    let brand: String?
    let quantity: String?
    let image: Bool

    var details: String {
        [brand, quantity].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

struct Imported: Decodable {
    let id: String
    let barcode: String?
    let details: String?
}

extension Server {
    private func decode<T: Decodable>(_ type: T.Type, _ data: Data) throws -> T {
        do {
            return try JSONDecoder().decode(type, from: data)
        } catch {
            throw APIError.server(String(localized: "Unexpected answer from the server."))
        }
    }

    /// Uploads a photo; the server re-encodes it. Returns the image ID.
    func upload(_ image: UIImage) async throws -> String {
        let scaled = image.scaled(toMax: 2048)
        guard let jpeg = scaled.jpegData(compressionQuality: 0.85) else {
            throw APIError.server(String(localized: "The photo could not be read."))
        }
        var r = request("/api/v1/images")
        r.httpMethod = "POST"
        r.setValue("image/jpeg", forHTTPHeaderField: "Content-Type")
        r.httpBody = jpeg
        return try decode(Imported.self, try await send(r)).id
    }

    func imageSource(_ id: String) async throws -> ImageSource? {
        try decode(ImageSource?.self, try await get("/api/v1/images/\(id)/source"))
    }

    func credits() async throws -> [Credit] {
        try decode([Credit].self, try await get("/api/v1/image-credits"))
    }

    /// The product with this barcode, or nil if the database does not know it.
    func lookup(_ barcode: String) async throws -> Product? {
        let code = barcode.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? ""
        do {
            return try decode(Product.self, try await get("/api/v1/lookup/\(code)?lang=\(sourceLanguage)"))
        } catch APIError.notFound {
            return nil
        }
    }

    /// Stores the product database's image for `barcode`.
    func importProductImage(_ barcode: String) async throws -> String {
        let code = barcode.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? ""
        var r = request("/api/v1/lookup/\(code)/image?lang=\(sourceLanguage)")
        r.httpMethod = "POST"
        return try decode(Imported.self, try await send(r)).id
    }
}

extension UIImage {
    func scaled(toMax side: CGFloat) -> UIImage {
        let longest = max(size.width, size.height)
        guard longest > side else { return self }
        let factor = side / longest
        let target = CGSize(width: size.width * factor, height: size.height * factor)
        let format = UIGraphicsImageRendererFormat.default()
        format.scale = 1
        return UIGraphicsImageRenderer(size: target, format: format).image { _ in
            draw(in: CGRect(origin: .zero, size: target))
        }
    }
}

/// Loads images that need the session's token, with a small memory cache.
enum ImageLoader {
    static let cache = NSCache<NSString, UIImage>()

    @MainActor
    static func load(_ path: String, session: Session?) async -> UIImage? {
        if let cached = cache.object(forKey: path as NSString) { return cached }
        guard let session,
              let data = try? await Server(session: session).get(path),
              let image = UIImage(data: data)
        else { return nil }
        cache.setObject(image, forKey: path as NSString)
        return image
    }
}
