import AuthenticationServices
import Foundation
import UIKit

// MARK: - AccountService+PasskeyLogin
//
// Passkey sign-in (2026-11-30). Sideloaded builds can't carry the Associated
// Domains entitlement in-app passkeys need, so the bridge's /app-auth page
// runs in Apple's sign-in sheet, where Safari's passkeys (iCloud Keychain)
// work: sign in with a passkey -- the way back in after a forgotten password --
// or (`createPasskey`) sign in once and save one. State, PKCE and the code
// exchange are in the Rust core (`appSigninStart` / `appSigninFinish`); the
// session is then loaded exactly like the Discord flow does.
extension AccountService {

    func loginWithPasskey(createPasskey: Bool, presentationContext: ASWebAuthenticationPresentationContextProviding) async {
        errorMessage = nil
        pendingTOTPToken = nil
        appLog("Passkey sign-in attempt (create=\(createPasskey))", category: "account")
        let start = appSigninStart(baseUrl: bridgeURL, createPasskey: createPasskey)
        guard let url = URL(string: start.url) else {
            errorMessage = "Couldn't start passkey sign-in."
            return
        }
        let callback: URL? = await withCheckedContinuation { continuation in
            let session = ASWebAuthenticationSession(url: url, callbackURLScheme: start.callbackScheme) { callbackURL, _ in
                self.discordAuthSession = nil
                continuation.resume(returning: callbackURL)
            }
            session.presentationContextProvider = presentationContext
            // Safari's own passkeys and cookies are what make this one tap.
            session.prefersEphemeralWebBrowserSession = false
            self.discordAuthSession = session
            if !session.start() {
                self.discordAuthSession = nil
                continuation.resume(returning: nil)
            }
        }
        guard let callback else { return }  // cancelled
        do {
            let result = try await appSigninFinish(baseUrl: bridgeURL, callbackUrl: callback.absoluteString, deviceName: UIDevice.current.name)
            token = result.token
            let data = try await makeRequest("/auth/me")
            let user = try JSONDecoder().decode(AppUser.self, from: data)
            currentUser = user
            isLoggedIn = true
            hasDateOfBirth = user.dateOfBirth != nil
            saveUserLocally(user)
            appLog("Passkey sign-in success: \(user.username)", category: "account")
            await loadAvatar(forceRefresh: true)
            await refreshTOTPStatus()
        } catch {
            appError("Passkey sign-in failed: \(error.localizedDescription)", category: "account")
            errorMessage = "Passkey sign-in didn't complete: \(error.localizedDescription)"
        }
    }
}
