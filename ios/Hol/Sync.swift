// SPDX-FileCopyrightText: The hol authors
// SPDX-License-Identifier: AGPL-3.0-or-later

import Foundation

/// Keeps the core in sync with the server, like the web UI: local changes go
/// out with `POST /ops`, one batch at a time; the server's ops come in over
/// a WebSocket; after (re)connecting, missed ops are fetched and unconfirmed
/// changes are sent again.
@MainActor
final class Sync {
    private weak var model: AppModel?
    private let server: Server
    private var socket: URLSessionWebSocketTask?
    private var flushing = false
    private var backoff: UInt64 = 1
    private var stopped = false
    private var toldSkipped = false

    init(model: AppModel, server: Server) {
        self.model = model
        self.server = server
    }

    func start() {
        Task {
            do {
                let snapshot = try await server.getString("/api/v1/state")
                try model?.core.load(snapshot: snapshot)
                model?.refresh()
            } catch {
                fail(error)
            }
            connect()
        }
    }

    func stop() {
        stopped = true
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
    }

    private func fail(_ error: Error) {
        guard let model else { return }
        switch error {
        case APIError.unauthorized:
            model.signOut()
            model.error = APIError.unauthorized.message
        case APIError.network:
            model.status = .offline
        case APIError.incompatible:
            stop()
            model.status = .offline
            model.error = (error as? APIError)?.message
        case let e as APIError:
            model.error = e.message
        default:
            model.error = error.localizedDescription
        }
    }

    private func connect() {
        guard !stopped, model != nil else { return }
        model?.status = .connecting
        let task = server.socket()
        socket = task
        task.resume()
        Task {
            // The first pong proves the connection is open.
            let open = await withCheckedContinuation { (done: CheckedContinuation<Bool, Never>) in
                task.sendPing { done.resume(returning: $0 == nil) }
            }
            guard open, socket === task else {
                closed(task)
                return
            }
            backoff = 1
            model?.status = .online
            await catchUp()
            model?.core.resendAll()
            flush()
            await receive(task)
        }
    }

    private func receive(_ task: URLSessionWebSocketTask) async {
        while socket === task {
            do {
                let message = try await task.receive()
                if case let .string(text) = message {
                    handle(text)
                }
            } catch {
                closed(task)
                return
            }
        }
    }

    private func handle(_ text: String) {
        guard let model else { return }
        switch try? model.core.receive(op: text) {
        case .applied:
            model.refresh()
        case .gap:
            Task { await catchUp() }
        case .skipped:
            tellSkipped()
        default:
            break
        }
    }

    private func closed(_ task: URLSessionWebSocketTask) {
        guard socket === task, !stopped else { return }
        socket = nil
        model?.status = .offline
        Task {
            // A refused handshake looks like a closed socket; ask why.
            do {
                _ = try await server.get("/api/v1/me")
            } catch APIError.unauthorized {
                fail(APIError.unauthorized)
                return
            } catch let e as APIError {
                if case .incompatible = e {
                    fail(e)
                    return
                }
            } catch {}
            let delay = backoff
            backoff = min(backoff * 2, 30)
            try? await Task.sleep(nanoseconds: delay * 1_000_000_000)
            connect()
        }
    }

    /// Fetches ops missed while not connected.
    private func catchUp() async {
        guard let model else { return }
        do {
            var more = true
            while more {
                let ops = try await server.getString("/api/v1/ops?since=\(model.core.seq())")
                more = try model.core.receivePage(ops: ops)
                model.refresh()
            }
            tellSkipped()
        } catch {
            fail(error)
        }
    }

    /// Says once that ops of a newer protocol minor were skipped.
    private func tellSkipped() {
        guard let model, !toldSkipped, model.core.skippedNewer() else { return }
        toldSkipped = true
        model.error = String(localized: "Some changes need a newer hol app.")
    }

    /// Sends unsent changes, in order, one batch at a time.
    func flush() {
        guard !flushing, !stopped else { return }
        flushing = true
        Task {
            defer { flushing = false }
            while let model, let batch = model.core.nextBatch() {
                do {
                    let answer = try await server.post("/api/v1/ops", json: batch)
                    let errors = try model.core.submitted(batch: batch, answer: answer)
                    if let e = errors.first {
                        model.error = e
                    }
                    model.refresh()
                } catch {
                    fail(error)
                    if case APIError.network = error {
                        Task {
                            try? await Task.sleep(nanoseconds: 3_000_000_000)
                            flush()
                        }
                    }
                    return
                }
            }
            // Without a live socket, fetch the confirmations ourselves.
            if model?.status != .online {
                await catchUp()
            }
        }
    }
}
