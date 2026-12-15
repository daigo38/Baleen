import Darwin
import Foundation

// Run only from the local installer. A copied application always starts with its user's own state.
let fm = FileManager.default
func canonical(_ path: String) -> String {
    guard let resolved = realpath(path, nil) else { return path }
    defer { free(resolved) }
    return String(cString: resolved)
}
let checkout = URL(fileURLWithPath: canonical(fm.currentDirectoryPath), isDirectory: true)
let support = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
    .appendingPathComponent("Strata", isDirectory: true)
let source = checkout.appendingPathComponent("state", isDirectory: true)
let permission: [FileAttributeKey: Any] = [.posixPermissions: 0o700]

enum Problem: Error { case ownership, invalidSource, invalidData, conflict }
func exists(_ path: URL) -> Bool {
    var value = stat()
    return lstat(path.path, &value) == 0
}
func owned(_ path: URL, directory: Bool) throws {
    var value = stat()
    guard lstat(path.path, &value) == 0, value.st_uid == getuid(),
        (value.st_mode & S_IFMT) == (directory ? S_IFDIR : S_IFREG)
    else { throw Problem.ownership }
}
func writePrivate(_ data: Data, to url: URL) throws {
    try data.write(to: url, options: .atomic)
    try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
}
func setup(_ root: URL) throws {
    try owned(checkout, directory: true)
    try owned(checkout.appendingPathComponent("Sources/StrataCore/StorageScanner.swift"), directory: false)
    guard checkout.path != "/" else { throw Problem.invalidSource }
    if !exists(root) { try fm.createDirectory(at: root, withIntermediateDirectories: true, attributes: permission) }
    try owned(root, directory: true)
    let state = root.appendingPathComponent("state", isDirectory: true)
    let checkoutFile = root.appendingPathComponent("checkout.txt")
    var register = !exists(checkoutFile)
    if !register {
        try owned(checkoutFile, directory: false)
        let previous = try String(contentsOf: checkoutFile, encoding: .utf8)
        if previous != checkout.path {
            var info = stat()
            // A moved checkout may register its new location. Never take over a live checkout.
            guard previous.hasPrefix("/"), !previous.utf8.contains(0), lstat(previous, &info) != 0, errno == ENOENT
            else {
                throw Problem.conflict
            }
            register = true
        }
    }
    if exists(state) {
        try owned(state, directory: true)
        if exists(source) && !exists(checkoutFile) { throw Problem.conflict }
    } else if exists(source) {
        try owned(source, directory: true)
        let tmp = root.appendingPathComponent(".migrate-" + UUID().uuidString)
        try fm.createDirectory(at: tmp, withIntermediateDirectories: false, attributes: permission)
        defer { if exists(tmp) { try? fm.removeItem(at: tmp) } }
        var settings = [String: Any]()
        var roots = [String]()
        for key in ["settings", "scan", "usage", "history", "rules", "limits", "samples"] {
            let url = source.appendingPathComponent(key + ".json")
            guard exists(url) else { continue }
            try owned(url, directory: false)
            let data = try Data(contentsOf: url)
            let json = try JSONSerialization.jsonObject(with: data)
            if key == "settings" {
                guard let config = json as? [String: Any] else { throw Problem.invalidData }
                settings = config
            } else {
                if key == "scan", let scan = json as? [String: Any] {
                    roots = scan["roots"] as? [String] ?? []
                    roots += scan["unavailable"] as? [String] ?? []
                }
                try writePrivate(data, to: tmp.appendingPathComponent(url.lastPathComponent))
            }
        }
        let oldExternal = settings.removeValue(forKey: "externalDev") as? Bool ?? false
        var folders = settings["folders"] as? [String] ?? []
        if oldExternal {
            for path in roots where path.hasPrefix("/Volumes/") && !folders.contains(path) { folders.append(path) }
        }
        let home = canonical(fm.homeDirectoryForCurrentUser.path)
        let development = Set(
            roots.filter { path in
                let url = URL(fileURLWithPath: path)
                return url.deletingLastPathComponent().path == home && !url.lastPathComponent.hasPrefix(".")
                    && url.lastPathComponent != "Applications" && !folders.contains(path)
            }
        ).sorted()
        if settings["automaticSelection"] == nil && !development.isEmpty {
            settings["automaticSelection"] = development
        }
        if !settings.isEmpty {
            // A v1 installation might have a cache and no settings file. Keep the user's previously scanned roots.
            settings["folders"] = folders
            let defaults: [String: Any] = [
                "ignore": [String](), "guardHistory": true,
                "interval": 60, "age": 30, "notify": false, "menu": false,
            ]
            settings.merge(defaults) { existing, _ in existing }
            try writePrivate(
                try JSONSerialization.data(withJSONObject: settings), to: tmp.appendingPathComponent("settings.json"))
        }
        try fm.moveItem(at: tmp, to: state)
    }
    if register { try writePrivate(Data(checkout.path.utf8), to: checkoutFile) }
}
do {
    if CommandLine.arguments.count == 1 {
        try setup(support)
    } else if CommandLine.arguments.count == 3 && CommandLine.arguments[1] == "--fixture" {
        let dest = URL(fileURLWithPath: CommandLine.arguments[2]).standardizedFileURL
        guard dest.path.hasPrefix(checkout.path + "/.build/") else { throw Problem.invalidSource }
        try setup(dest)
    } else {
        throw Problem.invalidSource
    }
} catch {
    fputs("Strata could not initialize the local installation. Existing data was preserved (\(error)).\n", stderr)
    exit(1)
}
