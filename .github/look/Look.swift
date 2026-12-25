import CryptoKit
import XCTest

/// A person with an iPad, in Safari: accepts the warning about the certificate, signs in, plays, listens and keeps a file.
final class Look: XCTestCase {
    let given = ProcessInfo.processInfo.environment
    @MainActor var safari: XCUIApplication { XCUIApplication(bundleIdentifier: "com.apple.mobilesafari") }

    override func setUp() {
        continueAfterFailure = true
    }

    func say(_ words: String) {
        print("LOOK \(Date()) \(words)")
    }

    @MainActor func shot(_ name: String) {
        guard let picture = XCUIScreen.main.screenshot().image.jpegData(compressionQuality: 0.55) else { return say("no picture \(name)") }
        do { try picture.write(to: URL(fileURLWithPath: "\(given["PICTURES"]!)/\(name).jpg")) } catch { say("\(name): \(error)") }
        say("picture \(name)")
    }

    @MainActor func one(_ words: String) -> XCUIElement {
        safari.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] %@", words)).firstMatch
    }

    @MainActor @discardableResult
    func tap(_ words: String, within seconds: Double = 40, must: Bool = true) -> Bool {
        let found = one(words)
        guard found.waitForExistence(timeout: seconds) else {
            if must {
                say("NOT THERE: \(words)")
                shot("missing-\(words.prefix(12).replacingOccurrences(of: " ", with: "-"))")
                print(safari.debugDescription.prefix(12000))
                XCTFail("not there: \(words)")
            }
            return false
        }
        if found.isHittable { found.tap() } else { found.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap() }
        say("pressed \(words)")
        return true
    }

    @MainActor func open(_ address: String) {
        say("open \(address)")
        XCUIDevice.shared.system.open(URL(string: address)!)
        _ = safari.wait(for: .runningForeground, timeout: 90)
        sleep(4)
    }

    /// What Safari asks of somebody who comes to a computer whose certificate nobody signed.
    @MainActor func accept(_ name: String) {
        guard one("Show Details").waitForExistence(timeout: 60) else { say("no warning"); return shot("\(name)-no-warning") }
        shot("\(name)-warning")
        tap("Show Details")
        sleep(1)
        shot("\(name)-details")
        tap("visit this website")
        sleep(1)
        shot("\(name)-sure")
        tap("Visit Website", within: 10, must: false)
        sleep(4)
    }

    func code() -> String {
        let letters = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567")
        var bits = 0, value = 0, key = Data()
        for letter in given["SECRET"]! {
            value = (value << 5 | letters.firstIndex(of: letter)!) & 0xFFFF
            bits += 5
            if bits >= 8 { key.append(UInt8(value >> (bits - 8) & 255)); bits -= 8 }
        }
        var count = UInt64(Date().timeIntervalSince1970 / 30).bigEndian
        let mac = Array(HMAC<Insecure.SHA1>.authenticationCode(for: Data(bytes: &count, count: 8), using: SymmetricKey(data: key)))
        let at = Int(mac[19] & 15)
        let number = (UInt32(mac[at] & 127) << 24 | UInt32(mac[at + 1]) << 16 | UInt32(mac[at + 2]) << 8 | UInt32(mac[at + 3])) % 1_000_000
        return String(format: "%06d", number)
    }

    @MainActor func test1Certificate() {
        XCUIDevice.shared.orientation = .landscapeLeft
        open(given["PROBE"]!)
        accept("probe")
        sleep(12)
        shot("probe-page")
        tap("Start the checks")
        sleep(12)
        shot("probe-found")
        tap("Keep the file")
        sleep(4)
        shot("probe-keep")
        tap("Download", within: 8, must: false)
        sleep(5)
        shot("probe-kept")
    }

    @MainActor func test2Studio() {
        XCUIDevice.shared.orientation = .landscapeLeft
        let place = given["STUDIO"]!
        open(place)
        accept("studio")
        shot("sign-in")
        let name = safari.webViews.textFields.firstMatch
        XCTAssertTrue(name.waitForExistence(timeout: 40))
        name.tap()
        sleep(1)
        shot("sign-in-typing")
        name.typeText(given["NAME"]!)
        let password = safari.webViews.secureTextFields.firstMatch
        password.tap()
        password.typeText(given["PASSWORD"]!)
        shot("sign-in-typed")
        tap("המשך")
        sleep(4)
        shot("code")
        let field = safari.webViews.textFields.firstMatch
        _ = field.waitForExistence(timeout: 20)
        field.tap()
        field.typeText(code())
        tap("כניסה לאולפן")
        sleep(3)
        tap("Not Now", within: 6, must: false)
        sleep(6)
        shot("song")
        say("no connection is shown: \(one("אין קשר").exists)")
        open("\(place)/#keys")
        sleep(5)
        shot("keys")
        let keys = one("מקלדת")
        say("keyboard \(keys.exists) \(keys.frame)")
        for part in [0.12, 0.31, 0.52] {
            keys.coordinate(withNormalizedOffset: CGVector(dx: part, dy: 0.85)).press(forDuration: 1.2)
            sleep(1)
        }
        shot("keys-after")
        say("no connection is shown: \(one("אין קשר").exists)")
        for page in ["library", "korg", "settings", "projects", "song", "mixer"] {
            open("\(place)/#\(page)")
            sleep(4)
            shot("page-\(page)")
        }
        open("\(place)/#library")
        sleep(4)
        tap("האזנה אל")
        sleep(3)
        shot("library-plays")
        tap("הורדה")
        sleep(4)
        shot("library-keep")
        tap("Download", within: 8, must: false)
        sleep(4)
        shot("library-kept")
        XCUIDevice.shared.orientation = .portrait
        sleep(4)
        shot("library-upright")
        open("\(place)/#keys")
        sleep(4)
        shot("keys-upright")
        print(safari.debugDescription.prefix(9000))
    }
}
