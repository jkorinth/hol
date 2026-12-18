// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import Foundation
import UIKit

enum APIError: Error, Equatable {
    /// The server no longer accepts the session.
    case unauthorized
    case notFound
    case network
    case server(String)
    /// The server speaks another protocol major; `newer` if it is ahead.
    case incompatible(newer: Bool)

    var message: String {
        switch self {
        case .unauthorized: return String(localized: "Please sign in again.")
        case .notFound: return String(localized: "Not found.")
        case .network: return String(localized: "The server is not reachable.")
        case let .server(m): return m
        case .incompatible(newer: true): return String(localized: "Please update the hol app.")
        case .incompatible(newer: false):
            return String(localized: "The server runs an older hol. Syncing is paused.")
        }
    }
}

/// The hol HTTP API. Bodies stay JSON strings: `Core` parses them.
struct Server {
    let session: Session

    static let urlSession: URLSession = {
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 20
        config.httpCookieStorage = nil
        config.urlCache = nil
        return URLSession(configuration: config)
    }()

    func url(_ path: String) -> URL {
        URL(string: path, relativeTo: session.server)!.absoluteURL
    }

    func request(_ path: String) -> URLRequest {
        var r = URLRequest(url: url(path))
        r.setValue("Bearer \(session.token)", forHTTPHeaderField: "Authorization")
        return r
    }

    func get(_ path: String) async throws -> Data {
        try await send(request(path))
    }

    func getString(_ path: String) async throws -> String {
        String(decoding: try await get(path), as: UTF8.self)
    }

    func post(_ path: String, json: String) async throws -> String {
        var r = request(path)
        r.httpMethod = "POST"
        r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        r.httpBody = Data(json.utf8)
        return String(decoding: try await send(r), as: UTF8.self)
    }

    /// The WebSocket for the op stream.
    func socket() -> URLSessionWebSocketTask {
        var components = URLComponents(url: url("/api/v1/ws"), resolvingAgainstBaseURL: false)!
        components.scheme = components.scheme == "https" ? "wss" : "ws"
        var r = URLRequest(url: components.url!)
        r.setValue("Bearer \(session.token)", forHTTPHeaderField: "Authorization")
        return Self.urlSession.webSocketTask(with: r)
    }

    func send(_ request: URLRequest) async throws -> Data {
        let (data, response): (Data, URLResponse)
        do {
            (data, response) = try await Self.urlSession.data(for: request)
        } catch {
            throw APIError.network
        }
        let http = response as? HTTPURLResponse
        if case let .incompatible(newer) = protocolCompat(
            header: http?.value(forHTTPHeaderField: protocolHeader())
        ) {
            throw APIError.incompatible(newer: newer)
        }
        let status = http?.statusCode ?? 0
        switch status {
        case 200 ..< 300:
            return data
        case 401:
            throw APIError.unauthorized
        case 404:
            throw APIError.notFound
        default:
            struct Body: Decodable { let error: String }
            let message = (try? JSONDecoder().decode(Body.self, from: data))?.error
            throw APIError.server(message ?? "HTTP \(status)")
        }
    }

    /// Signs in and returns a session with a new device token.
    static func login(server: URL, username: String, password: String) async throws -> Session {
        struct Request: Encodable {
            let username: String
            let password: String
            let device: String
        }
        struct Response: Decodable { let token: String }
        var r = URLRequest(url: URL(string: "/api/v1/login", relativeTo: server)!.absoluteURL)
        r.httpMethod = "POST"
        r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let device = await MainActor.run { "hol iOS (\(UIDevice.current.model))" }
        r.httpBody = try JSONEncoder().encode(
            Request(username: username, password: password, device: device)
        )
        let anonymous = Server(session: Session(server: server, token: ""))
        do {
            let data = try await anonymous.send(r)
            let token = try JSONDecoder().decode(Response.self, from: data).token
            return Session(server: server, token: token)
        } catch APIError.unauthorized {
            throw APIError.server(String(localized: "Wrong user name or password."))
        }
    }
}
