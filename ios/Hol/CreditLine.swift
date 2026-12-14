// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import SwiftUI

/// Attribution of an imported image, as its license requires.
struct CreditLine: View {
    let source: ImageSource

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 4) {
                if let url = source.url.flatMap(URL.init(string:)) {
                    Link(source.source, destination: url)
                } else {
                    Text(source.source)
                }
                if let author = source.author, !author.isEmpty {
                    Text("· \(author)").lineLimit(1)
                }
                if let license = source.license {
                    if let url = source.licenseUrl.flatMap(URL.init(string:)) {
                        Link(license, destination: url)
                    } else {
                        Text(license)
                    }
                }
            }
            if !(source.restrictions ?? []).isEmpty {
                Text("May show trademarks or protected designs.")
            }
        }
        .font(.caption)
        .foregroundStyle(.secondary)
    }
}

/// Credits for all imported images in use.
struct CreditsView: View {
    @Environment(AppModel.self) private var model
    @State private var credits: [Credit]?

    var body: some View {
        List {
            if let credits {
                if credits.isEmpty {
                    Text("No imported images in use.").foregroundStyle(.secondary)
                }
                ForEach(credits) { c in
                    HStack(spacing: 12) {
                        RemoteImage(path: "/api/v1/images/\(c.image)")
                            .frame(width: 44, height: 44)
                            .clipShape(RoundedRectangle(cornerRadius: 6))
                        VStack(alignment: .leading, spacing: 2) {
                            Text(c.item)
                            CreditLine(source: c.source)
                        }
                    }
                }
            } else {
                ProgressView()
            }
        }
        .navigationTitle("Image credits")
        .task {
            guard let session = model.session else { return }
            credits = (try? await Server(session: session).credits()) ?? []
        }
    }
}
