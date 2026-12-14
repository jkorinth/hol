// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import SwiftUI

struct LoginView: View {
    @Environment(AppModel.self) private var model
    @AppStorage("hol.server") private var server = ""
    @State private var username = ""
    @State private var password = ""
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Server", text: $server, prompt: Text(verbatim: "https://hol.example.org"))
                        .keyboardType(.URL)
                        .textContentType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    TextField("User name", text: $username)
                        .textContentType(.username)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    SecureField("Password", text: $password)
                        .textContentType(.password)
                        .onSubmit(signIn)
                }
                if let error = error ?? model.error {
                    Section {
                        Text(error).foregroundStyle(.red)
                    }
                }
                Section {
                    Button(action: signIn) {
                        if busy { ProgressView() } else { Text("Sign in") }
                    }
                    .disabled(busy || server.isEmpty || username.isEmpty || password.isEmpty)
                }
            }
            .navigationTitle("hol")
        }
    }

    private func signIn() {
        guard let url = URL(string: server.trimmingCharacters(in: .whitespaces)),
              let scheme = url.scheme, ["http", "https"].contains(scheme), url.host != nil
        else {
            error = String(localized: "Enter the server address, e.g. https://hol.example.org.")
            return
        }
        busy = true
        error = nil
        Task {
            defer { busy = false }
            do {
                let session = try await Server.login(server: url, username: username, password: password)
                password = ""
                model.error = nil
                model.signIn(session)
            } catch let e as APIError {
                error = e.message
            } catch {
                self.error = error.localizedDescription
            }
        }
    }
}
