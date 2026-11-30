// SPDX-License-Identifier: BSD-2-Clause
//
// The clock menu extra: SystemUIServer starts it (PHASE4 S2.6).

import MenuExtras

var clock = ClockExtra()
runHelper("oto-menuextra-clock", &clock)
