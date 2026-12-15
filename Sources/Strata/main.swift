import AppKit
import StrataCore
import UserNotifications
import WebKit

let app = NSApplication.shared
let delegate = StrataApp()
app.delegate = delegate
app.setActivationPolicy(delegate.testing ? .accessory : .regular)
app.run()
