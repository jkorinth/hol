// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import SwiftUI
import UIKit

/// An item image, loaded with the session's token, or the item's initial.
struct Thumbnail: View {
    @Environment(AppModel.self) private var model
    let image: String?
    let name: String
    @State private var loaded: UIImage?

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 8).fill(Color(.secondarySystemFill))
            if let loaded {
                Image(uiImage: loaded).resizable().scaledToFill()
            } else {
                Text(String(name.prefix(1)).uppercased())
                    .font(.headline)
                    .foregroundStyle(.secondary)
            }
        }
        .frame(width: 40, height: 40)
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .task(id: image) { await load() }
    }

    private func load() async {
        loaded = nil
        guard let image, let session = model.session else { return }
        if let cached = ImageCache.shared.object(forKey: image as NSString) {
            loaded = cached
            return
        }
        guard let data = try? await Server(session: session).get("/api/v1/images/\(image)"),
              let ui = UIImage(data: data)
        else { return }
        ImageCache.shared.setObject(ui, forKey: image as NSString)
        loaded = ui
    }
}

enum ImageCache {
    static let shared = NSCache<NSString, UIImage>()
}
