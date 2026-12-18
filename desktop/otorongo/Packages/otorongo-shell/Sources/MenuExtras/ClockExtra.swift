// SPDX-License-Identifier: BSD-2-Clause
//
// The clock: the day and time in words, as `empty` shows it ("Wed 4:10 PM").
// Its menu's items are from memory, unverified (no gallery shot shows the
// menu); only the date is real, and nothing in it can be chosen yet (D13).

@_spi(Otorongo) import OtoIPC
#if canImport(Glibc)
import Glibc
#endif

package struct ClockExtra: ExtraSource {
    /// Furthest right.
    package static let order = 1000
    /// The time now, in seconds since 1970.
    private let now: () -> Double

    package init(now: @escaping () -> Double = ClockExtra.systemTime) { self.now = now }

    package static func systemTime() -> Double {
        var t = timespec()
        _ = unsafe clock_gettime(CLOCK_REALTIME, &t)
        return Double(t.tv_sec) + Double(t.tv_nsec) / 1e9
    }

    private static let days = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]
    private static let months = ["January", "February", "March", "April", "May", "June", "July", "August",
                                 "September", "October", "November", "December"]

    /// "Wed 4:10 PM".
    package static func title(weekday: Int, hour: Int, minute: Int) -> String {
        let twelve = hour % 12 == 0 ? 12 : hour % 12
        let minutes = minute < 10 ? "0\(minute)" : "\(minute)"
        return "\(days[weekday].prefix(3)) \(twelve):\(minutes) \(hour < 12 ? "AM" : "PM")"
    }

    /// "Wednesday, November 30, 2026".
    package static func date(weekday: Int, month: Int, day: Int, year: Int) -> String {
        "\(days[weekday]), \(months[month]) \(day), \(year)"
    }

    package mutating func item() -> MenuExtraItem {
        var seconds = time_t(now())
        var t = unsafe tm()
        _ = unsafe localtime_r(&seconds, &t)
        let today = unsafe Self.date(weekday: Int(t.tm_wday), month: Int(t.tm_mon), day: Int(t.tm_mday),
                              year: Int(t.tm_year) + 1900)
        let later = "not built yet"
        let menu = Menu("Clock", [
            .command(Command("clock.date", today, summary: "Today's date")),
            .separator,
            .command(Command("clock.analog", "View as Analog", summary: "A clock face in the bar")),
            .command(Command("clock.digital", "View as Digital", summary: "The time in words", state: .on)),
            .separator,
            .command(Command("clock.preferences", "Open Date & Time\u{2026}", summary: "The clock's settings")),
        ])
        return unsafe MenuExtraItem(order: Self.order,
                             title: Self.title(weekday: Int(t.tm_wday), hour: Int(t.tm_hour), minute: Int(t.tm_min)),
                             menu: menu,
                             enablement: Dictionary(uniqueKeysWithValues: menu.commands.map {
                                 ($0.verb, .disabled($0.verb == "clock.date" ? "the date" : later))
                             }))
    }

    package mutating func choose(_ verb: String) {}

    /// Until the next minute begins. A clock set while waiting shows late, by
    /// a minute at most.
    package func secondsUntilChange() -> Double {
        let t = now()
        return 60 - (t - (t / 60).rounded(.down) * 60) + 0.01
    }
}
