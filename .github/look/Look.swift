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
    @MainActor func inside(_ words: String, within seconds: Double = 30) -> XCUIElement? {
        let found = safari.webViews.descendants(matching: .any).matching(NSPredicate(format: "label == %@", words))
        guard found.firstMatch.waitForExistence(timeout: seconds) else { return nil }
        return (0..<min(found.count, 5)).map { found.element(boundBy: $0) }.max { size($0) < size($1) }
    }

    /// Where it is now. A page that comes anew takes its things away between a look and a touch.
    @MainActor func spot(_ thing: XCUIElement) -> CGRect? {
        guard thing.exists, let seen = try? thing.snapshot() else { return nil }
        return seen.frame
    }

    /// A place on the screen, from its corner.
    @MainActor func at(_ x: CGFloat, _ y: CGFloat) -> XCUICoordinate {
        safari.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0)).withOffset(CGVector(dx: x, dy: y))
    }

    @MainActor func size(_ thing: XCUIElement) -> CGFloat {
        guard let box = spot(thing) else { return 0 }
        return box.width * box.height
    }

    @MainActor @discardableResult
    func tap(_ words: String, within seconds: Double = 40, must: Bool = true, exact: Bool = false, holds: Double = 0) -> Bool {
        let until = Date().addingTimeInterval(seconds)
        repeat {
            let found = exact ? inside(words) ?? one(words) : one(words)
            if found.waitForExistence(timeout: max(1, until.timeIntervalSinceNow)), let box = spot(found) {
                let place = at(box.midX, box.midY)
                if holds > 0 { place.press(forDuration: holds) } else { place.tap() }
                say("pressed \(words) at \(box)")
                return true
            }
        } while Date() < until
        if must { say("NOT THERE: \(words)"); shot("missing-\(UUID().uuidString.prefix(4))") }
        return false
    }

    /// What Safari asks of somebody who comes to a computer whose certificate nobody signed. The first time it may take
    /// minutes until it asks.
    @MainActor func accept(within seconds: Double) {
        guard one("Show Details").waitForExistence(timeout: seconds) else { return say("no warning") }
        for _ in 0..<5 {
            if !one("visit this website").exists { tap("Show Details", within: 20, must: false) }
            sleep(1)
            if tap("visit this website", within: 20, must: false) { break }
        }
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
        say("open the door")
        XCUIDevice.shared.system.open(URL(string: "\(given["PROBE"]!)studio")!)
        _ = safari.wait(for: .runningForeground, timeout: 90)
        accept(within: 330)
        tap("Keep the light", within: 90, must: false)
        sleep(12)
        tap("Open the studio", within: 90)
        accept(within: 60)
        _ = inside("השיר", within: 90)
        shot("01-first")

        tap("קלידים", exact: true)
        sleep(3)
        // The keys have no name that an iPad would tell. They lie under their heading, over the whole width.
        if let word = inside("מקלדת"), let box = spot(word) {
            let low = box.maxY + 200
            at(500, low).press(forDuration: 2)
            say("one key was held, \(low) from the top")
            at(150, low).press(forDuration: 0.1, thenDragTo: at(900, low))
            say("a finger went over the keys")
        }
        shot("02-keys-after")

        tap("השיר", exact: true, holds: 1.5)
        sleep(3)
        shot("03-song-after-a-long-press")
        tap("דיבור אל הזמר, כל עוד מחזיקים", exact: true, holds: 2.5)
        shot("04-talk")
        tap("נגינה", exact: true)
        sleep(3)
        shot("05-plays")
        tap("עצירה", exact: true)

        tap("מיקסר", exact: true)
        sleep(2)
        let sliders = safari.webViews.sliders
        say("sliders \(sliders.count)")
        if let fader = (0..<min(sliders.count, 8)).map({ sliders.element(boundBy: $0) }).first(where: { $0.frame.height > $0.frame.width * 1.5 }) {
            say("a fader at \(fader.frame)")
            drag(fader, CGVector(dx: 0.5, dy: 0.2), CGVector(dx: 0.5, dy: 0.75))
        }
        shot("06-mixer")

        tap("ספרייה", exact: true)
        sleep(3)
        tap("האזנה אל")
        sleep(2)
        shot("07-library")

        // A finger writes into a rhythm, moves a note and saves it as a new one.
        tap("עריכת התווים של", within: 20)
        sleep(4)
        shot("07b-notes")
        let picture = one("התווים של הערוץ")
        if picture.waitForExistence(timeout: 10), let box = spot(picture) {
            say("the notes are at \(box)")
            let wide = box.width - 132, line = box.minY + 22 + 2.5 * 30
            at(box.minX + wide * 0.27, line).tap()
            sleep(2)
            shot("07c-a-note-more")
            at(box.minX + wide * 0.53, line).press(forDuration: 0.1, thenDragTo: at(box.minX + wide * 0.78, line))
            sleep(2)
            shot("07d-a-note-moved")
        } else {
            say("NOT THERE: the notes")
        }
        tap("האזנה לחלק", exact: true)
        sleep(2)
        shot("07e-heard")
        tap("עצירה", exact: true)
        tap("שמירה כמקצב חדש", exact: true)
        sleep(3)
        shot("07f-saved")

        XCUIDevice.shared.orientation = .portrait
        sleep(3)
        for (index, page) in ["השיר", "קלידים", "קורג", "הגדרות"].enumerated() {
            tap(page, exact: true)
            sleep(3)
            shot("\(["08", "09", "10", "11"][index])-upright")
        }
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(3)

        tap("פרויקטים", exact: true)
        sleep(2)
        tap("פרויקט חדש", exact: true)
        sleep(2)
        tap("שם השיר", exact: true)
        sleep(2)
        safari.typeText("Layla")
        sleep(3)
        shot("12-writes")
        at(590, 350).press(forDuration: 0.1, thenDragTo: at(590, 190))
        sleep(2)
        shot("13-further-down")
        for field in ["שם השיר", "אלבום", "יצירת הפרויקט"] {
            if let thing = inside(field, within: 5), let box = spot(thing) { say("\(field) is at \(box)") }
        }
        safari.typeText("\n")
        sleep(5)
        shot("14-made")
        say("no connection is shown: \(one("אין קשר").exists)")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
    }
}
