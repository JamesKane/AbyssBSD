// SPDX-License-Identifier: BSD-2-Clause
//
// The controller: reads the rate and the amount, writes the result. Written
// for Otorongo in the style of a Jaguar-era Cocoa sample (PHASE3 P3.9); not
// derived from any Apple sample code.

import AppKit
#if canImport(OtorongoActions)
import OtorongoActions
#endif

@Responder
final class Converter: NSObject {
    // Outlets, wired in code by the app delegate (there is no nib).
    var rateField: NSTextField!
    var dollarsField: NSTextField!
    var amountField: NSTextField!

    /// Amount = dollars × rate, shown with two decimals. The result is also
    /// written to standard output, which is how the integration tests read
    /// it (a Mac sends it to the console, where it does no harm).
    @IBAction func convert(_ sender: Any?) {
        let amount = dollarsField.doubleValue * rateField.doubleValue
        amountField.stringValue = String(format: "%.2f", amount)
        FileHandle.standardOutput.write(Data("converted \(amountField.stringValue)\n".utf8))
        // Back to the rate field, ready for the next conversion.
        rateField.selectText(nil)
    }
}
