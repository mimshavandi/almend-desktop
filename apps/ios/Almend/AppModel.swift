import Foundation
import Observation
import UIKit

/// The words the core gives for an error (the same as on the desktop).
func message(_ error: Error) -> String {
    if let e = error as? MobileError { return errorMessage(error: e) }
    return error.localizedDescription
}

/// What the Waiting list shows.
enum Waiting {
    case loading
    case ready([HeldCall])
    /// The Node didn't answer. `last` is the list from the last time it did, if any.
    case failed(String, unreachable: Bool, last: [HeldCall]?, asOf: Date?)
}

/// The app's state over the Rust core. Everything runs on the main actor; the core's calls
/// are async and do their network work off it.
@MainActor
@Observable
final class AppModel {
    /// `nil` when the core couldn't open (the Keychain or the store failed).
    private(set) var phone: (any PhoneProtocol)?
    private(set) var openError: String?
    private(set) var paired: PairedNode?
    private(set) var node: NodeInfo?
    private(set) var online = false
    private(set) var waiting: Waiting = .loading
    private var lastList: (calls: [HeldCall], at: Date)?
    /// Set when this phone unpaired but the Node didn't answer, so it still lists it.
    var nodeStillListsPhone = false

    /// This phone's name on the Node's device list, as sent when pairing.
    var phoneName: String {
        get { UserDefaults.standard.string(forKey: "phoneName") ?? UIDevice.current.name }
        set { UserDefaults.standard.set(newValue, forKey: "phoneName") }
    }

    init(phone: (any PhoneProtocol)? = nil) {
        if let phone {
            self.phone = phone
        } else {
            open()
        }
        reloadPaired()
    }

    func open() {
        do {
            phone = try Phone.open(store: Keychain(), dbPath: try Self.storePath())
            openError = nil
        } catch {
            phone = nil
            openError = message(error)
        }
    }

    /// Application Support/almend-phone.db, readable only while the phone is unlocked. A
    /// database the earlier build named `demios-phone.db` is renamed first (its side files
    /// first, the database itself last, so an interrupted rename is finished next start).
    private static func storePath() throws -> String {
        let fm = FileManager.default
        let dir = try fm.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        try fm.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: dir.path)
        try renameEarlierStore(in: dir, fm)
        return dir.appendingPathComponent("almend-phone.db").path
    }

    /// Moves the earlier build's database to its new name. A move is finished when it was
    /// interrupted (side files first, the database last: a side file already at the new name
    /// is skipped). When the same file exists under both names, or a new side file has no
    /// database to go with, nothing is moved: SQLite could pair a database with the wrong
    /// log, so it is said and left as it is.
    private static func renameEarlierStore(in dir: URL, _ fm: FileManager) throws {
        func name(_ prefix: String, _ suffix: String) -> String { prefix + "-phone.db" + suffix }
        func has(_ prefix: String, _ suffix: String) -> Bool {
            fm.fileExists(atPath: dir.appendingPathComponent(name(prefix, suffix)).path)
        }
        let sides = ["-wal", "-shm"]
        if has("demios", "") {
            if has("almend", "") { throw StoreRenameError.twoDatabases }
            for side in sides where has("demios", side) && has("almend", side) {
                throw StoreRenameError.leftover(name("almend", side), also: name("demios", side))
            }
            for suffix in sides + [""] where has("demios", suffix) {
                try fm.moveItem(
                    at: dir.appendingPathComponent(name("demios", suffix)),
                    to: dir.appendingPathComponent(name("almend", suffix)))
            }
        } else if !has("almend", "") {
            for side in sides where has("almend", side) {
                throw StoreRenameError.leftover(name("almend", side), also: nil)
            }
        }
    }

    func reloadPaired() {
        guard let phone else { return }
        do {
            paired = try phone.pairedNode()
        } catch {
            openError = message(error)
        }
    }

    /// Asks the Node for its status and what's waiting. When it doesn't answer, the last
    /// list stays, marked with its time.
    func refresh() async {
        guard let phone, paired != nil else { return }
        if case .failed = waiting {} else if lastList == nil { waiting = .loading }
        do {
            async let info = phone.status()
            async let calls = phone.waiting()
            let (i, c) = try await (info, calls)
            node = i
            online = true
            lastList = (c, Date())
            waiting = .ready(c)
        } catch {
            online = false
            let unreachable: Bool
            if case MobileError.Unreachable = error { unreachable = true } else { unreachable = false }
            waiting = .failed(message(error), unreachable: unreachable, last: lastList?.calls, asOf: lastList?.at)
        }
        reloadPaired()
    }

    func paired(with node: PairedNode) {
        paired = node
        waiting = .loading
        lastList = nil
    }

    /// Unpairs. When the Node doesn't confirm, `nodeStillListsPhone` says so.
    func unpair() async throws {
        guard let phone else { return }
        let confirmed = try await phone.unpair()
        nodeStillListsPhone = !confirmed
        paired = nil
        node = nil
        online = false
        lastList = nil
        waiting = .loading
    }
}

/// Why the earlier database can't be renamed. Nothing is changed in any of these cases.
enum StoreRenameError: LocalizedError {
    case twoDatabases
    case leftover(String, also: String?)

    var errorDescription: String? {
        switch self {
        case .twoDatabases:
            return "Almend found two databases on this phone, demios-phone.db and almend-phone.db, and didn't choose between them. Nothing was changed: both files were left as they are."
        case let .leftover(file, also?):
            return "Almend found \(file) and \(also) on this phone and didn't choose between them. Nothing was changed: both files were left as they are."
        case let .leftover(file, nil):
            return "Almend found \(file) on this phone with no database to go with it. Nothing was changed: the file was left as it is."
        }
    }
}
