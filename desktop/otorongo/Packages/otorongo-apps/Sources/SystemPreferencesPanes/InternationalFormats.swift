// SPDX-License-Identifier: BSD-2-Clause
//
// What International's Formats tabs decide (PHASE6 S2): how a date, a time and
// a number are written. These are values with no views, so that the pane and
// its tests share them. English names are built in; the language lists and the
// region presets are Otorongo's own small tables.

import Foundation

/// A day to show a format with: Friday, January 2, 2004 (the reference's).
public struct SampleDate: Equatable, Sendable {
    public var year = 2004, month = 1, day = 2
    /// 0 is Sunday.
    public var weekday = 5
    public init() {}
}

public enum DateElement: Int, CaseIterable, Sendable {
    case weekday, month, day, year, none
    public static let titles = ["Weekday", "Month", "Day", "Year", "(none)"]
}

public enum ShortDateOrder: Int, CaseIterable, Sendable {
    case monthDayYear, dayMonthYear, yearMonthDay
    public static let titles = ["Month/Day/Year", "Day/Month/Year", "Year/Month/Day"]
}

public struct DateFormat: Equatable, Sendable {
    static let weekdays = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]
    static let months = DateTimeModel.monthNames

    /// Long date: a prefix, then four elements each followed by its text.
    public var prefix = ""
    public var elements: [DateElement] = [.weekday, .month, .day, .year]
    public var separators = [", ", " ", ", ", ""]
    public var longLeadingZeroDay = false
    public var shortOrder = ShortDateOrder.monthDayYear
    public var shortSeparator = "/"
    public var shortLeadingZeroDay = false
    public var shortLeadingZeroMonth = false
    public var shortCentury = false

    public init() {}

    func part(_ e: DateElement, _ d: SampleDate, abbreviated: Bool) -> String {
        switch e {
        case .weekday: let w = Self.weekdays[d.weekday]; return abbreviated ? String(w.prefix(3)) : w
        case .month: let m = Self.months[d.month - 1]; return abbreviated ? String(m.prefix(3)) : m
        case .day: return longLeadingZeroDay && d.day < 10 ? "0\(d.day)" : String(d.day)
        case .year: return String(d.year)
        case .none: return ""
        }
    }

    /// `Friday, January 2, 2004`, or abbreviated `Fri, Jan 2, 2004`.
    public func long(_ d: SampleDate = SampleDate(), abbreviated: Bool = false) -> String {
        var s = prefix
        for (e, sep) in zip(elements, separators) where e != .none { s += part(e, d, abbreviated: abbreviated) + sep }
        return s
    }

    /// `1/2/04`.
    public func short(_ d: SampleDate = SampleDate()) -> String {
        func two(_ n: Int, _ zero: Bool) -> String { zero && n < 10 ? "0\(n)" : String(n) }
        let m = two(d.month, shortLeadingZeroMonth), day = two(d.day, shortLeadingZeroDay)
        let y = shortCentury ? String(d.year) : String(format: "%02d", d.year % 100)
        let parts: [String]
        switch shortOrder {
        case .monthDayYear: parts = [m, day, y]
        case .dayMonthYear: parts = [day, m, y]
        case .yearMonthDay: parts = [y, m, day]
        }
        return parts.joined(separator: shortSeparator)
    }

    /// The same as the `strftime`-style strings Jaguar kept in `NSDateFormatString` and `NSShortDateFormatString`.
    public var longFormatString: String {
        var s = prefix
        for (e, sep) in zip(elements, separators) where e != .none {
            switch e {
            case .weekday: s += "%A"
            case .month: s += "%B"
            case .day: s += longLeadingZeroDay ? "%d" : "%e"
            case .year: s += "%Y"
            case .none: break
            }
            s += sep
        }
        return s
    }

    public var shortFormatString: String {
        let m = shortLeadingZeroMonth ? "%m" : "%1m", d = shortLeadingZeroDay ? "%d" : "%1d", y = shortCentury ? "%Y" : "%y"
        let parts: [String]
        switch shortOrder {
        case .monthDayYear: parts = [m, d, y]
        case .dayMonthYear: parts = [d, m, y]
        case .yearMonthDay: parts = [y, m, d]
        }
        return parts.joined(separator: shortSeparator)
    }
}

public struct TimeFormat: Equatable, Sendable {
    public var hour24 = false
    /// In a 12-hour clock, whether noon and midnight read 12:00 (else 0:00).
    public var noonAsTwelve = true
    public var beforeNoon = "AM"
    public var afterNoon = "PM"
    public var separator = ":"
    public var leadingZeroHour = false

    public init() {}

    public func format(hour: Int, minute: Int) -> String {
        let h = hour24 ? hour : (hour % 12 == 0 ? (noonAsTwelve ? 12 : 0) : hour % 12)
        let hs = leadingZeroHour && h < 10 ? "0\(h)" : String(h)
        let t = hs + separator + String(format: "%02d", minute)
        return hour24 ? t : t + " " + (hour < 12 ? beforeNoon : afterNoon)
    }

    public var formatString: String { (hour24 ? (leadingZeroHour ? "%H" : "%k") : (leadingZeroHour ? "%I" : "%l")) + separator + "%M" + (hour24 ? "" : " %p") }
}

public struct NumberFormat: Equatable, Sendable {
    public var decimal = "."
    public var thousands = ","
    public var currency = "$"
    public var currencyAfter = false
    public var metric = false

    public init() {}

    /// `1234.56` as money: `$1,234.56`.
    public func money(_ value: Double) -> String {
        let cents = Int((value * 100).rounded())
        let whole = abs(cents) / 100, frac = abs(cents) % 100
        var digits = Array(String(whole))
        var out = ""
        while digits.count > 3 { out = thousands + String(digits.suffix(3)) + out; digits.removeLast(3) }
        out = String(digits) + out + decimal + String(format: "%02d", frac)
        let signed = cents < 0 ? "-" + out : out
        return currencyAfter ? signed + " " + currency : currency + signed
    }
}

public struct Region: Equatable, Sendable {
    public let id: String       // the locale, `en_US`
    public let name: String
    public let date: DateFormat
    public let time: TimeFormat
    public let numbers: NumberFormat

    public static let all: [Region] = [
        Region(id: "en_US", name: "U.S.", date: DateFormat(), time: TimeFormat(), numbers: NumberFormat()),
        Region(id: "en_GB", name: "U.K.", date: {
            var d = DateFormat(); d.elements = [.weekday, .day, .month, .year]; d.separators = [", ", " ", " ", ""]
            d.shortOrder = .dayMonthYear; d.shortLeadingZeroDay = true; d.shortLeadingZeroMonth = true; return d
        }(), time: { var t = TimeFormat(); t.hour24 = true; t.leadingZeroHour = true; return t }(), numbers: {
            var n = NumberFormat(); n.currency = "\u{00A3}"; n.metric = true; return n
        }()),
        Region(id: "en_AU", name: "Australia", date: {
            var d = DateFormat(); d.elements = [.weekday, .day, .month, .year]; d.separators = [", ", " ", " ", ""]
            d.shortOrder = .dayMonthYear; return d
        }(), time: TimeFormat(), numbers: { var n = NumberFormat(); n.metric = true; return n }()),
        Region(id: "de_DE", name: "Germany", date: {
            var d = DateFormat(); d.elements = [.weekday, .day, .month, .year]; d.separators = [", ", ". ", " ", ""]
            d.shortOrder = .dayMonthYear; d.shortSeparator = "."; d.shortLeadingZeroDay = true; d.shortLeadingZeroMonth = true; return d
        }(), time: { var t = TimeFormat(); t.hour24 = true; t.leadingZeroHour = true; return t }(), numbers: {
            var n = NumberFormat(); n.decimal = ","; n.thousands = "."; n.currency = "\u{20AC}"; n.currencyAfter = true; n.metric = true; return n
        }()),
        Region(id: "fr_FR", name: "France", date: {
            var d = DateFormat(); d.elements = [.weekday, .day, .month, .year]; d.separators = [" ", " ", " ", ""]
            d.shortOrder = .dayMonthYear; d.shortLeadingZeroDay = true; d.shortLeadingZeroMonth = true; return d
        }(), time: { var t = TimeFormat(); t.hour24 = true; t.leadingZeroHour = true; return t }(), numbers: {
            var n = NumberFormat(); n.decimal = ","; n.thousands = "\u{00A0}"; n.currency = "\u{20AC}"; n.currencyAfter = true; n.metric = true; return n
        }()),
    ]

    public static func named(_ id: String) -> Region { all.first { $0.id == id } ?? all[0] }
}

public struct Language: Equatable, Sendable {
    public let code: String
    public let name: String

    /// Every language the pane knows, each in its own name, in Jaguar's default order.
    public static let all: [Language] = [
        Language(code: "en", name: "English"), Language(code: "de", name: "Deutsch"),
        Language(code: "fr", name: "Fran\u{00E7}ais"), Language(code: "nl", name: "Nederlands"),
        Language(code: "it", name: "Italiano"), Language(code: "ja", name: "\u{65E5}\u{672C}\u{8A9E}"),
        Language(code: "es", name: "Espa\u{00F1}ol"), Language(code: "sv", name: "Svenska"),
        Language(code: "da", name: "Dansk"), Language(code: "fi", name: "Suomi"),
        Language(code: "no", name: "Norsk"), Language(code: "pt", name: "Portugu\u{00EA}s"),
        Language(code: "ko", name: "\u{D55C}\u{AD6D}\u{C5B4}"),
        Language(code: "pt_BR", name: "Portugu\u{00EA}s (Brasil)"),
        Language(code: "zh_CN", name: "\u{7B80}\u{4F53}\u{4E2D}\u{6587}"),
        Language(code: "zh_TW", name: "\u{7E41}\u{9AD4}\u{4E2D}\u{6587}"),
    ]

    public static func name(_ code: String) -> String { all.first { $0.code == code }?.name ?? code }
}

/// A keyboard layout or input method in the Input Menu's list.
public struct InputSource: Equatable, Sendable {
    public let name: String
    public let type: String
    public static let all: [InputSource] = [
        InputSource(name: "U.S.", type: "Roman"), InputSource(name: "Character Palette", type: "Palette"),
        InputSource(name: "Czech", type: "Central European"), InputSource(name: "Hungarian", type: "Central European"),
        InputSource(name: "Polish", type: "Central European"), InputSource(name: "Slovak", type: "Central European"),
        InputSource(name: "Australian", type: "Roman"), InputSource(name: "Austrian", type: "Roman"),
        InputSource(name: "Belgian", type: "Roman"), InputSource(name: "Brazilian", type: "Roman"),
        InputSource(name: "British", type: "Roman"), InputSource(name: "Canadian \u{2013} CSA", type: "Roman"),
        InputSource(name: "Danish", type: "Roman"), InputSource(name: "Dutch", type: "Roman"),
        InputSource(name: "Finnish", type: "Roman"), InputSource(name: "French", type: "Roman"),
        InputSource(name: "German", type: "Roman"), InputSource(name: "Italian", type: "Roman"),
        InputSource(name: "Norwegian", type: "Roman"), InputSource(name: "Spanish", type: "Roman"),
        InputSource(name: "Swedish", type: "Roman"), InputSource(name: "Swiss German", type: "Roman"),
        InputSource(name: "Canadian \u{2013} ISO", type: "Roman"),
        InputSource(name: "Croatian", type: "Central European"),
        InputSource(name: "Estonian", type: "Roman"),
        InputSource(name: "Faroese", type: "Roman"),
        InputSource(name: "French \u{2013} numerical", type: "Roman"),
        InputSource(name: "Greek", type: "Greek"),
        InputSource(name: "Hebrew", type: "Hebrew"),
        InputSource(name: "Icelandic", type: "Roman"),
        InputSource(name: "Irish", type: "Roman"),
        InputSource(name: "Latvian", type: "Roman"),
        InputSource(name: "Lithuanian", type: "Roman"),
        InputSource(name: "Maltese", type: "Roman"),
        InputSource(name: "Portuguese", type: "Roman"),
        InputSource(name: "Romanian", type: "Roman"),
        InputSource(name: "Russian", type: "Cyrillic"),
        InputSource(name: "Slovenian", type: "Central European"),
        InputSource(name: "Spanish \u{2013} ISO", type: "Roman"),
        InputSource(name: "Swiss French", type: "Roman"),
        InputSource(name: "Turkish", type: "Roman"),
        InputSource(name: "Ukrainian", type: "Cyrillic"),
        InputSource(name: "Belgian \u{2013} Dutch", type: "Roman"),
        InputSource(name: "Bulgarian", type: "Cyrillic"),
        InputSource(name: "Dutch \u{2013} Belgium", type: "Roman"),
        InputSource(name: "Dvorak", type: "Roman"),
        InputSource(name: "Faroese \u{2013} alt", type: "Roman"),
        InputSource(name: "Finnish \u{2013} Sami", type: "Roman"),
        InputSource(name: "German \u{2013} Austria", type: "Roman"),
        InputSource(name: "Hungarian \u{2013} QWERTY", type: "Roman"),
        InputSource(name: "Irish \u{2013} Extended", type: "Roman"),
        InputSource(name: "Italian \u{2013} Pro", type: "Roman"),
        InputSource(name: "Norwegian \u{2013} Extended", type: "Roman"),
        InputSource(name: "Polish \u{2013} Pro", type: "Roman"),
        InputSource(name: "Portuguese \u{2013} Brazil ABNT", type: "Roman"),
        InputSource(name: "Serbian", type: "Cyrillic"),
        InputSource(name: "Slovak \u{2013} QWERTY", type: "Roman"),
        InputSource(name: "Spanish \u{2013} Latin America", type: "Roman"),
        InputSource(name: "Swedish \u{2013} Pro", type: "Roman"),
        InputSource(name: "Swiss French \u{2013} Alt", type: "Roman"),
        InputSource(name: "Turkish \u{2013} Q", type: "Roman"),
        InputSource(name: "Ukrainian \u{2013} Alt", type: "Cyrillic"),
        InputSource(name: "U.S. Extended", type: "Roman"),
        InputSource(name: "U.S. International", type: "Roman"),
        InputSource(name: "Vietnamese", type: "Roman"),
        InputSource(name: "Welsh", type: "Roman"),
        InputSource(name: "Colemak", type: "Roman"),
    ]
}
