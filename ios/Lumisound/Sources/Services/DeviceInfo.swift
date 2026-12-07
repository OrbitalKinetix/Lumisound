import Foundation
import UIKit

/// Static device/app identifiers attached to logs and bug reports so issues can
/// be correlated to a specific hardware model and OS/app version — e.g. "only
/// reproduces on iPhone12,1 / iOS 16.x". `UIDevice.current.model` always returns
/// the generic "iPhone"/"iPad", so the hardware identifier (e.g. "iPhone15,2")
/// is read from `utsname` instead.
enum DeviceInfo {
    /// Hardware identifier such as "iPhone15,2" or "iPad13,4". Falls back to
    /// `UIDevice.current.model` if `utsname` can't be read (e.g. simulator quirks).
    static let modelIdentifier: String = {
        var systemInfo = utsname()
        uname(&systemInfo)
        let machine = withUnsafePointer(to: &systemInfo.machine) {
            $0.withMemoryRebound(to: CChar.self, capacity: 1) { ptr in
                String(cString: ptr)
            }
        }
        return machine.isEmpty ? UIDevice.current.model : machine
    }()

    /// e.g. "16.4.1"
    static let osVersion: String = UIDevice.current.systemVersion

    /// e.g. "1.3.46" — `CFBundleShortVersionString`.
    static let appVersion: String =
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "unknown"

    /// e.g. "iPhone15,2, iOS 16.4.1" — used for logs and other short
    /// human-readable summaries. Bug reports use `report()`.
    static let summary: String = "\(modelIdentifier), iOS \(osVersion)"

    /// `CFBundleVersion`.
    static let build: String = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? ""

    /// Everything a bug report says about the device; the wording and
    /// structure come from the core (`bugreport.rs`), this only reads iOS.
    @MainActor
    static func report() -> DeviceReport {
        SoundLabService.shared.refreshOutputDevice()
        let device = UIDevice.current
        let wasMonitoring = device.isBatteryMonitoringEnabled
        device.isBatteryMonitoringEnabled = true
        defer { device.isBatteryMonitoringEnabled = wasMonitoring }
        let battery: String = switch device.batteryState {
        case .charging: "charging"
        case .full: "full"
        case .unplugged: "unplugged"
        default: "unknown"
        }
        let thermal: String = switch ProcessInfo.processInfo.thermalState {
        case .nominal: "nominal"
        case .fair: "fair"
        case .serious: "serious"
        case .critical: "critical"
        @unknown default: "unknown"
        }
        let values = try? URL(fileURLWithPath: NSHomeDirectory())
            .resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey, .volumeTotalCapacityKey])
        let network = NetworkPathMonitor.shared.description
        let songs = LibraryManager.shared?.allSongs ?? []
        let player = AudioPlayerManager.shared
        return bugReportDevice(facts: DeviceFacts(
            modelIdentifier: modelIdentifier, osName: device.systemName, osVersion: osVersion,
            appVersion: appVersion, build: build,
            locale: Locale.current.identifier, timeZone: TimeZone.current.identifier,
            lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled, thermal: thermal,
            batteryLevel: device.batteryLevel, batteryState: battery,
            storageFreeBytes: UInt64(max(0, values?.volumeAvailableCapacityForImportantUsage ?? 0)),
            storageTotalBytes: UInt64(max(0, values?.volumeTotalCapacity ?? 0)),
            network: network.kind, networkConstrained: network.constrained,
            engine: player.map { $0.isUsingRustEngine ? "Lumisound engine" : "AVPlayer" } ?? "not started",
            signedIn: AccountService.shared?.isLoggedIn ?? false,
            librarySongs: UInt32(songs.count),
            downloadedSongs: UInt32(songs.lazy.filter { $0.url?.isFileURL == true }.count),
            sessionSecs: processUptime(), memoryMb: residentMemoryMB()))
    }

    /// Seconds since this process started (kernel start time).
    private static func processUptime() -> Double {
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
        guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return 0 }
        let start = info.kp_proc.p_starttime
        let started = Double(start.tv_sec) + Double(start.tv_usec) / 1_000_000
        return max(0, Date().timeIntervalSince1970 - started)
    }

    /// Memory the app is charged for (what Jetsam counts), in MB.
    private static func residentMemoryMB() -> Double {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        let kr = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        return kr == KERN_SUCCESS ? Double(info.phys_footprint) / 1_048_576 : 0
    }
}
