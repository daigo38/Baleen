import AppKit
import Foundation

// URL requests may only navigate to already-known objects. There are no URL actions for mutations.
public enum AppRequest: Equatable {
    case review([String])
    case item(String)
    case plan(PlanMetric)
    case process(Int32, UInt64)

    public static func validID(_ value: String) -> Bool {
        value.utf8.count == 20 && value.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
    }
    public var url: URL? {
        let route: String
        switch self {
        case .plan(let metric): route = "plan/" + metric.rawValue
        case .item(let id): route = "item/" + id
        case .review(let ids): route = "review/" + ids.joined(separator: ",")
        case .process(let pid, let start): route = "process/\(pid)/\(start)"
        }
        guard let url = URL(string: "strata-local://" + route), AppRequest(url) == self else { return nil }
        return url
    }
    public init?(_ url: URL) {
        guard url.scheme == "strata-local", url.user == nil, url.password == nil, url.port == nil,
            url.query == nil, url.fragment == nil
        else { return nil }
        let path = url.path(percentEncoded: true)
        guard path.hasPrefix("/") else { return nil }
        let rest = String(path.dropFirst())
        switch url.host {
        case "plan":
            guard let metric = PlanMetric(rawValue: rest) else { return nil }
            self = .plan(metric)
        case "review":
            let ids = rest.components(separatedBy: ",")
            guard !ids.isEmpty, ids.allSatisfy(Self.validID), Set(ids).count == ids.count else { return nil }
            self = .review(ids)
        case "item":
            guard Self.validID(rest) else { return nil }
            self = .item(rest)
        case "process":
            let pair = rest.components(separatedBy: "/")
            guard pair.count == 2, let pid = Int32(pair[0]), pid > 1, let start = UInt64(pair[1]), start > 0 else {
                return nil
            }
            self = .process(pid, start)
        default: return nil
        }
    }
}

extension LiveSample {
    public mutating func identifyApps(limits: [Limit]) {
        let apps = NSWorkspace.shared.runningApplications.filter {
            guard let url = $0.bundleURL, $0.activationPolicy == .regular, !$0.isTerminated,
                $0.processIdentifier != getpid(), $0.bundleIdentifier != "local.strata.Strata"
            else { return false }
            return url.path.hasPrefix("/Applications/") || url.path.hasPrefix(home + "/Applications/")
        }
        let paths = Dictionary(
            apps.compactMap { app in app.bundleURL.map { (app.processIdentifier, $0.path) } },
            uniquingKeysWith: { a, _ in a })
        for index in rows.indices {
            let pid = rows[index].pid
            if let bundle = paths[pid] {
                rows[index].appPath = bundle
                rows[index].terminable = true
            }
            rows[index].limited = limits.contains { $0.pid == pid && $0.start == rows[index].start }
        }
    }
}
