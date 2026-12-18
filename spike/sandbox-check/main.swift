// Issue #2: what can a sandboxed app do? Throwaway. run.sh builds and runs it twice:
// without the sandbox (control) and with it.
// Arguments: <tailscale path> <tailnet name> <ssh name> <broadcast ip> <tcp host:port>
import Foundation

setvbuf(stdout, nil, _IONBF, 0)
let args = Array(CommandLine.arguments.dropFirst())
guard args.count == 5 else {
    print("wrong arguments: see run.sh")
    exit(64)
}

func report(_ name: String, _ ok: Bool, _ detail: String) {
    let text = detail.replacingOccurrences(of: "\n", with: " | ").prefix(300)
    print("\(ok ? "OK  " : "FAIL") \(name): \(text)")
}

func run(_ name: String, _ path: String, _ arguments: [String], showOutput: Bool = true) {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: path)
    p.arguments = arguments
    p.environment = ProcessInfo.processInfo.environment
        .merging(["TAILSCALE_BE_CLI": "1"]) { $1 }
    let pipe = Pipe()
    p.standardOutput = pipe
    p.standardError = pipe
    p.standardInput = FileHandle.nullDevice
    do { try p.run() } catch {
        return report(name, false, "cannot start: \(error.localizedDescription)")
    }
    var hung = false
    DispatchQueue.global().asyncAfter(deadline: .now() + 20) {
        if p.isRunning {
            hung = true
            kill(p.processIdentifier, SIGKILL)
        }
    }
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    let ok = p.terminationStatus == 0 && p.terminationReason == .exit
    let text = String(decoding: data, as: UTF8.self)
        .trimmingCharacters(in: .whitespacesAndNewlines)
    let shown = ok && !showOutput ? "(\(data.count) bytes of output)" : text
    report(name, ok, "\(hung ? "hung, killed" : "exit \(p.terminationStatus)") \(shown)")
}

func errnoText() -> String { String(cString: strerror(errno)) }

func broadcast(_ ip: String) {
    let name = "UDP broadcast"
    let fd = socket(AF_INET, SOCK_DGRAM, 0)
    guard fd >= 0 else { return report(name, false, "socket: \(errnoText())") }
    defer { close(fd) }
    var on: Int32 = 1
    setsockopt(fd, SOL_SOCKET, SO_BROADCAST, &on, socklen_t(MemoryLayout<Int32>.size))
    var addr = sockaddr_in()
    addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
    addr.sin_family = sa_family_t(AF_INET)
    addr.sin_port = in_port_t(9).bigEndian
    addr.sin_addr.s_addr = inet_addr(ip)
    // A wake packet for a made-up MAC address, so it wakes nothing.
    let mac: [UInt8] = [2, 0, 0, 0, 0, 1]
    let packet = [UInt8](repeating: 0xFF, count: 6) + (0..<16).flatMap { _ in mac }
    let sent = withUnsafePointer(to: &addr) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
            sendto(fd, packet, packet.count, 0, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
        }
    }
    report(name, sent == packet.count,
           sent < 0 ? "sendto: \(errnoText())" : "\(sent) bytes accepted; check arrival on the host")
}

func tcp(_ address: String) {
    let name = "TCP connection"
    guard let colon = address.lastIndex(of: ":") else {
        return report(name, false, "expected host:port")
    }
    var hints = addrinfo()
    hints.ai_socktype = SOCK_STREAM
    var list: UnsafeMutablePointer<addrinfo>?
    let code = getaddrinfo(String(address[..<colon]),
                           String(address[address.index(after: colon)...]), &hints, &list)
    guard code == 0, let a = list?.pointee else {
        return report(name, false, "lookup: \(String(cString: gai_strerror(code)))")
    }
    let fd = socket(a.ai_family, SOCK_STREAM, 0)
    defer { close(fd) }
    _ = fcntl(fd, F_SETFL, O_NONBLOCK)
    if connect(fd, a.ai_addr, a.ai_addrlen) != 0 {
        guard errno == EINPROGRESS else { return report(name, false, errnoText()) }
        var p = pollfd(fd: fd, events: Int16(POLLOUT), revents: 0)
        guard poll(&p, 1, 5000) == 1 else { return report(name, false, "no answer in 5 s") }
        var e: Int32 = 0
        var size = socklen_t(MemoryLayout<Int32>.size)
        getsockopt(fd, SOL_SOCKET, SO_ERROR, &e, &size)
        guard e == 0 else { return report(name, false, String(cString: strerror(e))) }
    }
    report(name, true, "connected")
}

func readProduct() {
    let path = "/Applications/Visual Studio Code.app/Contents/Resources/app/product.json"
    do {
        let data = try Data(contentsOf: URL(fileURLWithPath: path))
        report("read VS Code product.json", true, "\(data.count) bytes")
    } catch { report("read VS Code product.json", false, error.localizedDescription) }
}

let sandboxed = ProcessInfo.processInfo.environment["APP_SANDBOX_CONTAINER_ID"] != nil
print("sandboxed: \(sandboxed ? "yes" : "no")")
// Output not shown: it lists every device on the tailnet.
run("tailscale status", args[0], ["status"], showOutput: false)
run("tailscale ping", args[0], ["ping", "-c", "3", "--timeout", "2s", "--until-direct=false", args[1]])
run("ssh", "/usr/bin/ssh", ["-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "--", args[2], "true"])
run("route lookup", "/sbin/route", ["-n", "get", "1.1.1.1"], showOutput: false)
broadcast(args[3])
tcp(args[4])
readProduct()
print("done")
