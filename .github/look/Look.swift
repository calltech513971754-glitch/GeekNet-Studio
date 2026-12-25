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
    @MainActor func inside(_ words: String, within seconds: Double = 30, highest: Bool = false) -> XCUIElement? {
        let found = safari.webViews.descendants(matching: .any).matching(NSPredicate(format: "label == %@", words))
        guard found.firstMatch.waitForExistence(timeout: seconds) else { return nil }
        let all = (0..<min(found.count, 5)).map { found.element(boundBy: $0) }
        return highest ? all.filter { size($0) > 1200 }.min { (spot($0)?.minY ?? 9999) < (spot($1)?.minY ?? 9999) } ?? all.first : all.max { size($0) < size($1) }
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
    func tap(_ words: String, within seconds: Double = 40, must: Bool = true, exact: Bool = false, holds: Double = 0, highest: Bool = false) -> Bool {
        let until = Date().addingTimeInterval(seconds)
        repeat {
            let found = exact ? inside(words, highest: highest) ?? one(words) : one(words)
            if found.waitForExistence(timeout: max(1, until.timeIntervalSinceNow)), var box = spot(found) {
                // What the bar at the lower edge covers comes up with the page.
                for _ in 0..<3 where box.midY > 740 {
                    at(500, 640).press(forDuration: 0.1, thenDragTo: at(500, 420))
                    sleep(2)
                    box = spot(found) ?? box
                }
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

        // A finger writes into a rhythm, moves a note, hears it and saves it as a new one.
        tap("ספרייה", exact: true)
        sleep(3)
        tap("עריכת התווים של", within: 20)
        sleep(4)
        let picture = one("התווים של הערוץ")
        if picture.waitForExistence(timeout: 10), let box = spot(picture) {
            say("the notes are at \(box)")
            let wide = box.width - 132, line = box.minY + 22 + 2.5 * 30
            at(box.minX + wide * 0.27, line).tap()
            sleep(2)
            at(box.minX + wide * 0.53, line).press(forDuration: 0.1, thenDragTo: at(box.minX + wide * 0.78, line))
            sleep(2)
            shot("02-notes-of-a-rhythm")
        } else {
            say("NOT THERE: the notes")
        }
        tap("האזנה לחלק", exact: true)
        sleep(3)
        for index in 1...3 { shot("03-heard-\(index)") }
        tap("עצירה", exact: true)
        tap("שמירה כמקצב חדש", exact: true, highest: true)
        sleep(3)
        shot("04-saved")

        // The notes of what was played on the keys: the second track, from its recording in the song.
        tap("השיר", exact: true)
        sleep(4)
        at(130, 328).tap()
        sleep(3)
        shot("05-the-clip")
        tap("עריכת התווים", exact: true, highest: true)
        sleep(5)
        shot("06-notes-of-a-recording")
        if picture.waitForExistence(timeout: 10), let box = spot(picture) {
            say("the notes are at \(box)")
            at(box.minX + (box.width - 60) * 0.6, box.minY + box.height * 0.4).tap()
            sleep(2)
            shot("07-a-note-more")
        } else {
            say("NOT THERE: the notes of the recording")
        }
        tap("האזנה לתיבות שרואים", exact: true)
        sleep(3)
        for index in 1...2 { shot("08-heard-\(index)") }
        tap("עצירה", exact: true, highest: true)
        tap("הכנסה לשיר", exact: true, highest: true)
        sleep(6)
        shot("09-in-the-song")
        tap("חזרה לשיר", exact: true)
        sleep(4)
        shot("10-the-song")
        say("no connection is shown: \(one("אין קשר").exists)")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
    }
}
