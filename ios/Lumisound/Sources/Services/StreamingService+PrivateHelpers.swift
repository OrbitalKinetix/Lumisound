import Foundation
import UIKit

extension StreamingService {

    // MARK: - Private helpers

    func makeRequest(_ path: String) -> URLRequest? {
        // Strip trailing slash from bridgeURL, ensure path starts with /
        let base = bridgeURL.trimmingCharacters(in: .init(charactersIn: "/"))
        let normalizedPath = path.hasPrefix("/") ? path : "/\(path)"
        guard let url = URL(string: base + normalizedPath) else { return nil }
        // Lets the core send a literal '+' in this bridge's queries as %2B
        // (the bridge decodes a raw '+' as a space).
        if registeredBridgeBase != base {
            clientRegisterBridge(baseUrl: base)
            registeredBridgeBase = base
        }

        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        if !apiKey.isEmpty {
            request.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")
        }
        // The bridge's shared-service routes (search, stream, download, lyrics,
        // trending, ...) need the signed-in session too: the app key ships
        // inside the IPA, so on its own it no longer authorizes anything.
        let accountToken = AccountService.shared?.token
        if let accountToken, !accountToken.isEmpty {
            request.setValue(accountToken, forHTTPHeaderField: "X-Account-Token")
        }
        syncCoreSession()
        return request
    }

    /// Hands the core the bridge session its own calls use (profile stats,
    /// guestbook, prefetch, retry queue, shared blend profiles). Also called
    /// at launch and whenever the sign-in changes: it used to happen only
    /// while building a streaming request, so right after signing in the
    /// core had no session and those calls failed until something streamed.
    func syncCoreSession() {
        let base = bridgeURL.trimmingCharacters(in: .init(charactersIn: "/"))
        let accountToken = AccountService.shared?.token
        let session = "\(base)|\(apiKey)|\(accountToken ?? "")"
        if Self.coreSession != session {
            Self.coreSession = session
            bridgeSessionSet(baseUrl: base, apiKey: apiKey, accountToken: accountToken)
        }
    }

    /// Last session handed to the core (`bridgeSessionSet`).
    nonisolated(unsafe) static var coreSession = ""
}
