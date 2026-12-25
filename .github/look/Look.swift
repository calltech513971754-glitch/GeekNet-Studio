import XCTest

/// A person with an iPad, in Safari: accepts the warning about the certificate, plays with a finger, mixes and listens.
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

    /// In the page itself, and exactly this: "Keys" may be in a sentence and on the tab as well.
    @MainActor func inside(_ words: String) -> XCUIElement? {
        let found = safari.webViews.descendants(matching: .any).matching(NSPredicate(format: "label == %@", words))
        guard found.firstMatch.waitForExistence(timeout: 30) else { return nil }
        return (0..<min(found.count, 5)).map { found.element(boundBy: $0) }.max { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
    }

    @MainActor @discardableResult
    func tap(_ words: String, within seconds: Double = 40, must: Bool = true, exact: Bool = false) -> Bool {
        let found = exact ? inside(words) ?? one(words) : one(words)
        guard found.waitForExistence(timeout: seconds) else {
            if must { say("NOT THERE: \(words)"); shot("missing-\(UUID().uuidString.prefix(4))") }
            return false
        }
        found.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        say("pressed \(words) at \(found.frame)")
        return true
    }

    @MainActor func open(_ address: String) {
        say("open \(address)")
        XCUIDevice.shared.system.open(URL(string: address)!)
        _ = safari.wait(for: .runningForeground, timeout: 90)
        sleep(4)
    }

    /// What Safari asks of somebody who comes to a computer whose certificate nobody signed.
    @MainActor func accept() {
        guard one("Show Details").waitForExistence(timeout: 30) else { return say("no warning") }
        tap("Show Details")
        sleep(1)
        tap("visit this website")
        sleep(1)
        tap("Visit Website", within: 10, must: false)
        sleep(4)
    }

    @MainActor func drag(_ thing: XCUIElement, _ from: CGVector, _ to: CGVector) {
        thing.coordinate(withNormalizedOffset: from).press(forDuration: 0.1, thenDragTo: thing.coordinate(withNormalizedOffset: to))
        sleep(1)
    }

    @MainActor func testStudio() {
        XCUIDevice.shared.orientation = .landscapeLeft
        open("\(given["PROBE"]!)studio")
        accept()
        tap("Open the studio")
        accept()
        sleep(6)
        shot("1-first")
        tap("השיר", exact: true)
        sleep(3)
        shot("2-song")
        tap("מיקסר", exact: true)
        sleep(2)
        shot("3-mixer")
        let sliders = safari.webViews.sliders
        say("sliders \(sliders.count)")
        for index in 0..<min(sliders.count, 6) { say("slider \(index) \(sliders.element(boundBy: index).label) \(sliders.element(boundBy: index).frame)") }
        if let fader = (0..<min(sliders.count, 8)).map({ sliders.element(boundBy: $0) }).first(where: { $0.frame.height > $0.frame.width * 1.5 }) {
            say("a fader at \(fader.frame)")
            drag(fader, CGVector(dx: 0.5, dy: 0.2), CGVector(dx: 0.5, dy: 0.75))
            shot("4-fader")
        }
        tap("קלידים", exact: true)
        sleep(3)
        shot("5-keys")
        if let keys = inside("מקלדת") {
            say("the keyboard \(keys.frame)")
            for part in [0.12, 0.31, 0.52] { keys.coordinate(withNormalizedOffset: CGVector(dx: part, dy: 0.85)).press(forDuration: 1.2) }
            drag(keys, CGVector(dx: 0.2, dy: 0.85), CGVector(dx: 0.8, dy: 0.85))
        }
        shot("6-keys-after")
        tap("ספרייה", exact: true)
        sleep(3)
        tap("האזנה אל")
        sleep(2)
        shot("7-library")
        for (index, page) in ["קורג", "הגדרות", "פרויקטים"].enumerated() {
            tap(page, exact: true)
            sleep(3)
            shot("\(8 + index)-page")
        }
        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        shot("upright-projects")
        for page in ["השיר", "קלידים", "ספרייה"] {
            tap(page, exact: true)
            sleep(3)
            shot("upright-\(["השיר": "song", "קלידים": "keys", "ספרייה": "library"][page]!)")
        }
        say("no connection is shown: \(one("אין קשר").exists)")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
    }
}
